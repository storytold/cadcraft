//! The command line, floating over the drawing or docked below it: history, the active prompt with
//! clickable keywords, typed input (keyboard focus stays on the drawing — typing anywhere goes
//! here) and AutoComplete.

use std::collections::HashSet;

use cadcraft_engine::Input;
use egui::text::CCursor;
use egui::{Key, Pos2, Rect, Sense, Stroke, pos2, vec2};

use crate::CadApp;
use crate::theme::Tokens;

#[derive(Default)]
pub struct CmdLine {
    pub buffer: String,
    /// The selection as of the last frame, to notice when it changes.
    seen_selection: Vec<cadcraft_doc::Handle>,
    /// Something was typed at the command line since the selection was made.
    typed_since_selection: bool,
    pub history: Vec<String>,
    pub history_pos: Option<usize>,
    /// Explicit keyboard choice and the command prefix it belongs to.
    suggestion: Option<(String, usize)>,
    /// Where Left, Right or Home put the caret (a byte index into the buffer) and the text it was
    /// put in: it holds while the command line holds that text. Whatever ends the entry or puts
    /// another in its place forgets it, so the same text coming back has its caret at the end.
    caret: Option<(String, usize)>,
    /// How far a long entry was shifted left in its field when it was last drawn, in points.
    shifted: f32,
    /// What was typed at command prompts (not command names), oldest first: the in-command
    /// shortcut menu's Recent Input.
    pub recent_input: Vec<String>,
    /// The expanded history window is open (F2, the chevron, or a click on the history lines).
    pub expanded: bool,
    /// Dragging the history's top edge: (pointer y, line count) when the drag started.
    resize_from: Option<(f32, usize)>,
    /// Dragging a side edge of the floating bar: which one (-1 the left, 1 the right) and how far
    /// outside it the pointer took hold.
    widen_from: Option<(f32, f32)>,
    /// The Dynamic Input options menu at the cursor (Down Arrow at a prompt with keywords).
    pub options: Option<crate::dyninput::OptionsMenu>,
    /// The text whose second Dynamic Input value Tab locked; the lock holds while it is unchanged.
    locked_second: Option<String>,
    /// The text at which Tab wrapped around to the first Dynamic Input box of a split entry
    /// (`40<90`); the first box stays active while the command line holds that text.
    first_active: Option<String>,
    /// Where the options menu's rows were drawn last frame (screen), for clicks on them.
    pub option_rows: Vec<(Rect, String)>,
    /// Where the Dynamic Input tooltip stays while the options menu is open.
    pub options_anchor: Option<Pos2>,
    /// The IME's composition (pre-edit) text: shown at the caret while composing, never saved.
    pub preedit: String,
    /// The command line's editing rectangle and caret (screen) from the last frame, for the IME's
    /// composition window (see `enable_ime`).
    pub ime_rect: Option<(Rect, Rect)>,
    /// The strip below the drawing the command line is docked in ([`dock`]); `None` while it floats.
    strip: Option<Rect>,
    /// The whole drawing area [`dock`] last laid the command line out in, all its viewports together.
    pub(crate) area: Option<Rect>,
    /// The command line's IME context generation: a new one each time it starts collecting text,
    /// as egui asks of an IME owner that (re)gains focus.
    ime_generation: u64,
    /// Whether the command line published an IME context last frame.
    ime_on: bool,
}

/// The most history lines the command line shows above its bar.
pub const MAX_LINES: usize = 12;
const LINE_H: f32 = 16.0;
/// The height of the bar the input is typed in.
const BAR_H: f32 = 24.0;
/// The room around the history lines of the docked strip.
const STRIP_GAP: f32 = 9.0;

/// The Dynamic Input frame for the prompt on screen, or `None` when the value boxes are not live
/// (Dynamic Input off, no point prompt, a prompt asking for a scale factor, which shows its own
/// box instead, or a pending selection window).
pub fn dyn_frame(app: &CadApp) -> Option<crate::dyninput::Frame> {
    entry_frame(app).filter(|_| !app.session.current_prompt().is_some_and(|p| p.factor))
}

/// The frame a typed point is read in at the prompt on screen with Dynamic Input on: as
/// [`dyn_frame`], and also at a scale factor prompt, where a point typed instead of a factor
/// (`40<90`, `3,4`) is still measured from the base point, holds the cursor and is used up by a
/// click, as with the pointer boxes.
pub fn entry_frame(app: &CadApp) -> Option<crate::dyninput::Frame> {
    let st = &app.session.settings;
    if !st.dynmode || app.session.pending_window.is_some() {
        return None;
    }
    let p = app.session.current_prompt().filter(cadcraft_engine::pointmod::accepts)?;
    let (ucs, _) = app.session.typing_ucs();
    Some(crate::dyninput::Frame { base: p.base, cartesian: st.dynpi_cartesian || p.xy, absolute: st.dynpi_absolute, ucs })
}

/// Whether the prompt on screen shows Dynamic Input's scale factor box
/// ([`cadcraft_engine::Prompt::factor`]): Dynamic Input on, no pending selection window.
pub fn factor_box(app: &CadApp) -> bool {
    app.session.settings.dynmode && app.session.pending_window.is_none() && app.session.current_prompt().is_some_and(|p| p.factor)
}

/// The factor typed in the scale factor box: the command line's `text` read as SCALE reads a
/// typed factor, when it is one SCALE applies ([`cadcraft_engine::cmd::applied_scale_factor`]).
pub fn typed_factor(text: &str) -> Option<f64> {
    cadcraft_engine::units::parse_distance(text.trim()).and_then(cadcraft_engine::cmd::applied_scale_factor)
}

/// Whether Tab on the command line has something to act on: a running command or LISP prompt, typed
/// text, the Dynamic Input or grip value boxes, or a snap marker under the cursor.
pub(crate) fn tab_has_work(app: &CadApp) -> bool {
    app.session.prompting() || !app.cmd.buffer.is_empty() || dyn_frame(app).is_some() || app.canvas.snap.is_some()
}

/// Tab on the command line: cycle the object snaps under the cursor, type the Dynamic Input
/// separator (`,` or `<`) after a value, cycle between the two Dynamic Input boxes, or complete a
/// command name.
fn tab(app: &mut CadApp) {
    if !tab_has_work(app) {
        return;
    }
    // Grip dimensional input: Tab locks the typed value and moves to the next field.
    if crate::grip_dyn::tab(app) {
        return;
    }
    // The scale factor box is the only box: Tab types no separator and completes no command name
    // (a factor such as 3 would become 3DPOLY); it still cycles the snaps under the cursor.
    if factor_box(app) && !(app.cmd.buffer.is_empty() && app.canvas.snap.is_some()) {
        return;
    }
    // Over a snap marker with nothing typed, Tab cycles the candidate snaps.
    if app.cmd.buffer.is_empty() && app.canvas.snap.is_some() {
        app.canvas.snap_tab = true;
    } else if let Some(f) = dyn_frame(app)
        && let Some(sep) = crate::dyninput::tab_separator(&app.cmd.buffer, &f)
    {
        app.cmd.buffer.push(sep);
    } else if let Some(f) = dyn_frame(app)
        && crate::dyninput::is_split(&app.cmd.buffer, &f)
    {
        if app.cmd.first_active() {
            // Back in the first box: Tab moves on to the second one again.
            app.cmd.first_active = None;
        } else {
            // Leaving the second box: a typed value locks as well (both values typed), and Tab
            // wraps around to the first box so its value can be changed.
            if crate::dyninput::can_lock_second(&app.cmd.buffer, &f) {
                app.cmd.locked_second = Some(app.cmd.buffer.clone());
            }
            app.cmd.first_active = Some(app.cmd.buffer.clone());
            // The caret goes to the first box with Tab: typing edits its value, not the text the
            // caret was left in.
            app.cmd.caret = None;
        }
    } else if let Some(s) = suggestions_in(&app.session, &app.cmd.buffer).get(app.cmd.suggestion_index().unwrap_or(0)) {
        app.cmd.buffer = s.id.clone();
        app.cmd.caret = None;
    }
}

/// An AutoComplete suggestion for the command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// Command identifier (uppercase, e.g. "RECTANG"), used for buffer completion and execution.
    pub id: String,
    /// Display text shown in the AutoComplete list (e.g. "REC (RECTANG)" or "RECOVER").
    pub display: String,
    /// Human-readable command label (e.g. "Rectangle").
    pub label: &'static str,
}

/// [`suggestions`] for what `session` can run: a Greek word that is a command of its own there (an
/// alias, a command the drawing's LISP defines) stays as typed.
fn suggestions_in(session: &cadcraft_engine::Session, prefix: &str) -> Vec<Suggestion> {
    suggestions(prefix, &|word| session.greek_word_is_a_command(word))
}

/// Matching command names/aliases for AutoComplete. `is_own_command` tells whether a Greek-layout
/// word is a command of its own rather than the Latin name its keys type.
fn suggestions(prefix: &str, is_own_command: &dyn Fn(&str) -> bool) -> Vec<Suggestion> {
    if prefix.is_empty() || prefix.contains(' ') {
        return Vec::new();
    }
    // Typed with the Greek keyboard layout (ΛΙΝ), it completes as the Latin name (LINE), unless the word
    // as typed already names a command, alias or LISP command: that is what Enter runs.
    let typed = prefix.to_ascii_lowercase();
    let p = if cadcraft_engine::cmd::find_command(&cadcraft_engine::cmd::resolve_alias(&typed)).is_some() {
        typed
    } else {
        cadcraft_engine::keyboard::latin_keys(prefix).filter(|_| !is_own_command(prefix)).unwrap_or(typed)
    };

    let mut out: Vec<Suggestion> = Vec::new();
    let mut seen_ids: HashSet<&'static str> = HashSet::new();

    // 1. Exact match: alias resolution or exact command name match.
    let resolved = cadcraft_engine::cmd::resolve_alias(&p);
    if let Some(spec) = cadcraft_engine::cmd::find_command(&resolved)
        && !spec.id.contains('.')
    {
        let display =
            if spec.id == p { spec.id.to_ascii_uppercase() } else { format!("{} ({})", p.to_ascii_uppercase(), spec.id.to_ascii_uppercase()) };
        out.push(Suggestion { id: spec.id.to_ascii_uppercase(), display, label: spec.label });
        seen_ids.insert(spec.id);
    }

    // 2. Command ID prefix matches (excluding already matched exact command).
    let mut id_matches: Vec<&'static cadcraft_engine::CommandSpec> =
        cadcraft_engine::command_specs().iter().filter(|c| !c.id.contains('.') && !seen_ids.contains(c.id) && c.id.starts_with(&p)).collect();
    id_matches.sort_by_key(|c| (c.id.len(), c.id));
    for c in id_matches {
        out.push(Suggestion { id: c.id.to_ascii_uppercase(), display: c.id.to_ascii_uppercase(), label: c.label });
        seen_ids.insert(c.id);
    }

    // 3. Alias prefix matches: every one of the user's aliases (ALIASEDIT, PGP import), and one
    //    built-in alias per command not yet added. A built-in alias the user gave to another
    //    command is not offered for its old command, since Enter would run the user's.
    //    A user alias is looked up as typed too: with the Greek-layout fallback `p` holds the Latin
    //    keys, and an alias the user named in Greek would be missed.
    // The flag marks a user alias.
    let mut alias_matches: Vec<(String, &'static cadcraft_engine::CommandSpec, bool)> = Vec::new();
    let as_typed = prefix.to_ascii_lowercase();
    let mut user_aliases = cadcraft_engine::cmd::file::user_aliases_starting_with(&p);
    if as_typed != p {
        user_aliases.extend(cadcraft_engine::cmd::file::user_aliases_starting_with(&as_typed));
    }
    for (alias, id) in user_aliases {
        if let Some(c) = cadcraft_engine::cmd::find_command(&id)
            && !c.id.contains('.')
            // The exact match above already shows `p`; a command's own name wins over an alias.
            && alias != p
            && cadcraft_engine::cmd::find_command(&alias).is_none()
        {
            alias_matches.push((alias, c, true));
        }
    }
    for c in cadcraft_engine::command_specs() {
        if c.id.contains('.') || seen_ids.contains(c.id) {
            continue;
        }
        let matching_alias =
            c.aliases.iter().copied().filter(|a| a.starts_with(&p) && cadcraft_engine::cmd::resolve_alias(a) == c.id).min_by_key(|a| (a.len(), *a));
        if let Some(alias) = matching_alias {
            alias_matches.push((alias.to_string(), c, false));
        }
    }
    alias_matches.sort_by(|(a, c, _), (b, d, _)| (a.chars().count(), a.as_str(), c.id).cmp(&(b.chars().count(), b.as_str(), d.id)));
    for (alias, c, user) in alias_matches {
        if seen_ids.insert(c.id) || user {
            out.push(Suggestion {
                id: c.id.to_ascii_uppercase(),
                display: format!("{} ({})", alias.to_uppercase(), c.id.to_ascii_uppercase()),
                label: c.label,
            });
        }
    }

    out.truncate(8);
    out
}

impl CmdLine {
    fn suggestion_index(&self) -> Option<usize> {
        self.suggestion.as_ref().filter(|(prefix, _)| prefix == &self.buffer).map(|(_, index)| *index)
    }

    /// Track the selection: a new selection starts with nothing typed since.
    pub fn watch_selection(&mut self, sel: &[cadcraft_doc::Handle]) {
        if self.seen_selection != sel {
            self.seen_selection = sel.to_vec();
            self.typed_since_selection = false;
        }
    }

    /// Note that the command line holds typed text.
    pub fn note_typing(&mut self) {
        if !self.buffer.is_empty() {
            self.typed_since_selection = true;
        }
    }

    /// Tab locked the second Dynamic Input value and nothing was typed since.
    pub fn second_locked(&self) -> bool {
        self.locked_second.as_deref() == Some(self.buffer.as_str())
    }

    /// Tab wrapped around to the first Dynamic Input box and it is still the active one.
    pub fn first_active(&self) -> bool {
        self.first_active.as_deref() == Some(self.buffer.as_str())
    }

    /// Forget the first-box record once the command line no longer holds its text (Escape, history
    /// recall, a picked option or a click cleared or replaced it), so typing the same text again later
    /// does not reactivate the first box without Tab. `dyn_live` is false while the Dynamic Input
    /// boxes are not on screen (F12 turned it off): the record goes too, and Backspace and typing
    /// edit the end of the command line again.
    fn forget_stale_first(&mut self, dyn_live: bool) {
        if !dyn_live || !self.first_active() {
            self.first_active = None;
        }
    }

    /// Forget the caret once the command line no longer holds the text it was put in, so the same
    /// text coming back later has its caret at the end.
    fn forget_stale_caret(&mut self) {
        if self.caret.as_ref().is_some_and(|(text, _)| *text != self.buffer) {
            self.caret = None;
        }
    }

    /// The caret's byte index in the buffer: at the end unless Left, Right or Home moved it.
    pub fn caret(&self) -> usize {
        self.caret.as_ref().filter(|(text, at)| *text == self.buffer && self.buffer.is_char_boundary(*at)).map_or(self.buffer.len(), |(_, at)| *at)
    }

    /// Put the caret at byte `at` of the buffer, a character boundary; the end needs no record.
    fn set_caret(&mut self, at: usize) {
        self.caret = (at < self.buffer.len()).then(|| (self.buffer.clone(), at));
    }

    /// Left and Right move the caret one character, Home and End to either end of the text. A caret
    /// key leaves the first Dynamic Input box: typing then edits the text at the caret.
    fn move_caret(&mut self, key: Key) {
        self.first_active = None;
        let at = self.caret();
        let to = match key {
            Key::ArrowLeft => self.buffer[..at].char_indices().next_back().map_or(0, |(i, _)| i),
            Key::ArrowRight => self.buffer[at..].chars().next().map_or(at, |c| at + c.len_utf8()),
            Key::Home => 0,
            _ => self.buffer.len(),
        };
        self.set_caret(to);
    }

    /// Delete: erase the character after the caret, if there is one.
    fn delete_forward(&mut self) {
        let at = self.caret();
        if let Some(c) = self.buffer[at..].chars().next() {
            self.buffer.replace_range(at..at + c.len_utf8(), "");
            self.set_caret(at);
        }
    }

    /// Type `text` at the command line: at the caret, or into the first Dynamic Input box when Tab
    /// wrapped around to it (the second value, and its lock, are kept). `frame` is the Dynamic
    /// Input frame on screen (`dyn_frame`), which decides whether a separator may switch formats.
    fn type_text(&mut self, text: &str, frame: Option<crate::dyninput::Frame>) {
        let at = self.caret();
        if at < self.buffer.len() {
            self.buffer.insert_str(at, text);
            self.set_caret(at + text.len());
            return;
        }
        if self.first_active()
            && let Some(f) = frame
            && let Some(edit) = crate::dyninput::type_in_first(&self.buffer, text, &f)
        {
            let keep_lock = self.second_locked() && !edit.done;
            self.buffer = edit.text;
            self.first_active = (!edit.done).then(|| self.buffer.clone());
            self.locked_second = keep_lock.then(|| self.buffer.clone());
            return;
        }
        self.buffer.push_str(text);
    }

    /// The typed entry is used up or thrown away (a click placed the point, or Escape): the text
    /// goes, and so do the caret, the first-box record and the second value's lock, so typing the
    /// same text again later has its caret at the end and locks nothing without Tab.
    pub fn clear_entry(&mut self) {
        self.buffer.clear();
        self.suggestion = None;
        self.caret = None;
        self.first_active = None;
        self.locked_second = None;
    }

    /// Backspace at the command line: erase the character before the caret, or the first Dynamic
    /// Input value's last character while its box is active (the separator and second value stay).
    fn backspace(&mut self) {
        let at = self.caret();
        if at < self.buffer.len() {
            if let Some((i, _)) = self.buffer[..at].char_indices().next_back() {
                self.buffer.replace_range(i..at, "");
                self.set_caret(i);
            }
            return;
        }
        if self.first_active()
            && let Some(text) = crate::dyninput::backspace_in_first(&self.buffer)
        {
            let keep_lock = self.second_locked();
            self.buffer = text;
            self.first_active = Some(self.buffer.clone());
            self.locked_second = keep_lock.then(|| self.buffer.clone());
            return;
        }
        self.buffer.pop();
    }

    /// The options menu row under `at` (screen), if the menu is open.
    pub fn option_at(&self, at: Pos2) -> Option<String> {
        self.options.as_ref()?;
        self.option_rows.iter().find(|(r, _)| r.contains(at)).map(|(_, k)| k.clone())
    }
}

/// Keep the options menu only while its prompt is on screen with Dynamic Input and DYNPROMPT on.
fn options_still_fit(app: &mut CadApp) {
    let st = &app.session.settings;
    let on = st.dynmode && st.dynprompt && app.canvas.hot_grips.is_empty();
    let kws = app.session.current_prompt().map(|p| p.keywords).unwrap_or_default();
    if app.cmd.options.as_ref().is_some_and(|m| !on || !m.fits(&kws)) {
        app.cmd.options = None;
    }
}

/// Down Arrow at a prompt with keywords (Dynamic Input on, DYNPROMPT on, not browsing the
/// history): open the options menu at the cursor, or move its highlight. `false` when the key is
/// left for the history.
fn options_key(app: &mut CadApp, step: isize) -> bool {
    if let Some(m) = app.cmd.options.as_mut() {
        m.step(step);
        return true;
    }
    let st = &app.session.settings;
    if step < 0 || !st.dynmode || !st.dynprompt || app.cmd.history_pos.is_some() || !app.canvas.hot_grips.is_empty() {
        return false;
    }
    let kws = app.session.current_prompt().map(|p| p.keywords).unwrap_or_default();
    app.cmd.options = crate::dyninput::OptionsMenu::open(&kws);
    app.cmd.options.is_some()
}

/// Send a keyword picked from the options menu, as a click on it at the command line does.
pub fn pick_option(app: &mut CadApp, keyword: String) {
    app.cmd.options = None;
    app.cmd.buffer.clear();
    if let Err(e) = app.session.input(Input::Keyword(keyword)) {
        app.session.echo(e.to_string());
    }
}

/// Whether Backspace should erase the selection instead of editing the command line. The key
/// labelled "delete" on a Mac sends Backspace, so on macOS it erases selected objects, but only
/// when it can't be meant for the command line: a fresh, plain press (never an auto-repeat, so
/// holding it to clear typing can't run on into the drawing, and not Option/Cmd+delete, which
/// delete a word or line of text on macOS), no command running, the command line empty, and
/// nothing typed there since the selection was made.
pub fn backspace_erases(mac: bool, press: KeyPress, buffer: &str, command_running: bool, has_selection: bool, typed_since_selection: bool) -> bool {
    mac && press.plain && !press.repeat && buffer.is_empty() && !command_running && has_selection && !typed_since_selection
}

/// How a key was pressed.
#[derive(Clone, Copy, Debug)]
pub struct KeyPress {
    /// The operating system's auto-repeat while the key is held.
    pub repeat: bool,
    /// No Option, Control or Command held (Shift doesn't matter).
    pub plain: bool,
}

/// Let the operating system's IME compose into the command line while a prompt asks for text.
/// Nothing owns keyboard focus there (typing goes to the command line from anywhere), so egui
/// never enables the IME by itself: publishing an IME output does it, with the command line's
/// rectangle and caret for the composition window. Without this a Windows IME (Pinyin, Japanese,
/// Korean...) cannot even switch on (#1761).
fn enable_ime(app: &mut CadApp, ctx: &egui::Context) {
    if !app.cmd.ime_on {
        app.cmd.ime_on = true;
        app.cmd.ime_generation = app.cmd.ime_generation.wrapping_add(1);
    }
    let (rect, cursor_rect) = app.cmd.ime_rect.unwrap_or_else(|| {
        let r = ctx.content_rect();
        (r, Rect::from_min_size(pos2(r.left() + 30.0, r.bottom() - 34.0), vec2(1.0, 18.0)))
    });
    ctx.output_mut(|o| {
        o.ime = Some(egui::output::IMEOutput::new(
            egui::Id::unique("cc_cmdline_ime"),
            app.cmd.ime_generation,
            egui::IMEPurpose::Normal,
            rect,
            cursor_rect,
        ));
    });
}

/// Whether the running prompt collects text (TEXT's "Enter text"), not a number or a point.
fn collects_text(app: &CadApp) -> bool {
    app.session.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point && !p.accept.number)
}

/// Whether the keypad's comma is a decimal point here: at a prompt that reads only numbers or
/// points, or with no prompt running. A prompt that takes any text keeps the comma, since there it
/// separates list entries (`-LAYER` names, `-ATTEDIT` colours as `255,128,0`).
fn keypad_types_point(app: &CadApp) -> bool {
    !app.session.current_prompt().is_some_and(|p| p.accept.text)
}

/// Format pasted clipboard text as editable single-line text: CR/LF/Tab become spaces (a CRLF
/// pair becomes one space), and no character acts as Enter/Space/Tab input.
fn paste_into_buffer(buffer: &mut String, text: &str) {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                buffer.push(' ');
            }
            '\n' | '\t' => buffer.push(' '),
            _ => buffer.push(c),
        }
    }
}

/// The most bytes a paste may leave in the command buffer: bounds clipboard-driven growth, checked before a
/// hostile text payload is cloned or normalised.
pub(crate) const MAX_PASTED_BUFFER_BYTES: usize = 64 * 1024;

/// Handle keyboard input destined for the command line (with nothing or the drawing focused).
/// While Tools ▸ Shortcuts records a key, every key is the recorder's, drawn later in the pass.
/// While the MTEXT editor is open every key is the editor's: a line entered here would replace the
/// whole text.
pub fn keyboard(app: &mut CadApp, ctx: &egui::Context) {
    // Enter and Escape belong to the layer delete alert or the dialog the running command waits on
    // (QLEADER's Leader Settings) while either is open. Save Changes takes every key.
    if crate::framework::widget_has_keyboard(ctx)
        || crate::keys::recording(ctx)
        || crate::mtext_editor::editing(app).is_some()
        || app.session.settings_dialog().is_some()
        // It opens before this runs, and takes the keyboard only once it is drawn.
        || app.paste_special.is_some()
        || crate::layers::delete_alert_open(app)
        || app.close_prompt().is_some()
    {
        app.cmd.preedit.clear();
        app.cmd.ime_on = false;
        return;
    }
    // Only a payload that can never fit is dropped here; whether the rest fits depends on the
    // buffer after the events before it in this batch, so the event loop checks that.
    let mut rejected_paste = false;
    let events = ctx.input(|i| {
        i.events
            .iter()
            .enumerate()
            .filter_map(|(at, event)| {
                if matches!(event, egui::Event::Paste(t) if t.len() > MAX_PASTED_BUFFER_BYTES) {
                    rejected_paste = true;
                    None
                } else {
                    Some((at, event.clone()))
                }
            })
            .collect::<Vec<_>>()
    });
    if rejected_paste {
        app.session.echo("Clipboard text is too long for the command line (64 KiB limit)");
    }
    let selection = app.session.selection();
    app.cmd.watch_selection(&selection);
    let mac = ctx.os() == egui::os::OperatingSystem::Mac;
    let text_prompt = collects_text(app);
    if text_prompt {
        enable_ime(app, ctx);
    } else {
        // No prompt is collecting text: a composition left over from one cannot belong here.
        app.cmd.preedit.clear();
        app.cmd.ime_on = false;
    }
    options_still_fit(app);
    // Numbers and points: the keypad's decimal key is a decimal point, a prompt taking text keeps its comma.
    let mut keypad = crate::NumpadDecimal::default();
    let mut used_escapes = Vec::new();
    for (at, mut ev) in events {
        // An earlier key opened a dialog the command waits on, or Save Changes: the rest of the
        // frame's keys are the dialog's (a second Enter would close it before it is drawn).
        if app.session.settings_dialog().is_some() || app.close_prompt().is_some() {
            break;
        }
        app.cmd.forget_stale_caret();
        app.cmd.forget_stale_first(dyn_frame(app).is_some());
        // Asked per event: an Enter earlier in the same batch can move on to a text prompt.
        let numeric = keypad_types_point(app);
        keypad.step(&mut ev, numeric);
        // Space types a space where the caret is inside an unclosed LISP expression, whatever comes
        // after the caret (`(+ 1|2)`), as it does when the whole entry is one.
        let space_is_text = app.session.space_is_text(&app.cmd.buffer) || app.session.space_is_text(&app.cmd.buffer[..app.cmd.caret()]);
        // Escape is handled per press so a dialog can still use a later, unclaimed press.
        if let egui::Event::Key { key: Key::Escape, pressed: true, repeat, .. } = ev {
            let used = !repeat && keyboard_escape(app, ctx) && !esc_owned(app, ctx);
            used_escapes.extend(used.then_some(at));
            continue;
        }
        // The options menu takes the arrows and Enter; typing closes it.
        if app.cmd.options.is_some() {
            let space = matches!(&ev, egui::Event::Text(t) if t == " ") && !space_is_text;
            match &ev {
                _ if space => {
                    if let Some(k) = app.cmd.options.as_ref().and_then(|m| m.current()).map(str::to_owned) {
                        pick_option(app, k);
                    }
                    continue;
                }
                egui::Event::Key { key: Key::Enter, pressed: true, .. } => {
                    if let Some(k) = app.cmd.options.as_ref().and_then(|m| m.current()).map(str::to_owned) {
                        pick_option(app, k);
                    }
                    continue;
                }
                egui::Event::Key { key: Key::ArrowUp, pressed: true, modifiers, .. } if !modifiers.any() => {
                    options_key(app, -1);
                    continue;
                }
                egui::Event::Key { key: Key::ArrowDown | Key::ArrowUp, pressed: true, .. } => {}
                // Space arrives as a key and as text; the text picks.
                egui::Event::Key { key: Key::Space, .. } => {}
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Key { pressed: true, .. } => app.cmd.options = None,
                _ => {}
            }
        }
        match ev {
            egui::Event::Paste(t) => {
                // Paste is editable text, never a sequence of Enter/Space/Tab key presses.
                // Keep the single-line buffer readable without executing clipboard commands.
                if t.len() > MAX_PASTED_BUFFER_BYTES.saturating_sub(app.cmd.buffer.len()) {
                    app.session.echo("Clipboard text is too long for the command line (64 KiB limit)");
                    continue;
                }
                let mut pasted = String::with_capacity(t.len());
                paste_into_buffer(&mut pasted, &t);
                let f = dyn_frame(app);
                app.cmd.type_text(&pasted, f);
            }
            egui::Event::Text(t) => {
                if t == " " && !space_is_text {
                    submit(app);
                } else {
                    app.cmd.preedit.clear();
                    let f = dyn_frame(app);
                    app.cmd.type_text(&t, f);
                }
            }
            // IME composition: the pre-edit is shown but stays out of the buffer; the commit is
            // the only text that is inserted. Enter/Return commits arrive separately as keys, so
            // a newline commit is ignored (as egui's own text fields do) instead of submitting.
            egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => app.cmd.preedit = text,
            egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                app.cmd.preedit.clear();
                if text != "\n" && text != "\r" {
                    let f = dyn_frame(app);
                    app.cmd.type_text(&text, f);
                }
            }
            egui::Event::Ime(_) => {}
            egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => match key {
                Key::Enter => submit(app),
                Key::Backspace => {
                    let press = KeyPress { repeat, plain: !(modifiers.alt || modifiers.ctrl || modifiers.command) };
                    let erase = backspace_erases(
                        mac,
                        press,
                        &app.cmd.buffer,
                        app.session.prompting(),
                        !app.session.selection().is_empty(),
                        app.cmd.typed_since_selection,
                    );
                    if erase {
                        let _ = app.run("erase.selection", serde_json::json!({}));
                    } else {
                        app.cmd.backspace();
                    }
                }
                Key::ArrowUp | Key::ArrowDown if modifiers == egui::Modifiers::SHIFT && !app.session.prompting() => {
                    let count = suggestions_in(&app.session, &app.cmd.buffer).len();
                    if count > 0 {
                        let index = app.cmd.suggestion_index().unwrap_or(0);
                        let step = if key == Key::ArrowDown { 1 } else { count - 1 };
                        app.cmd.suggestion = Some((app.cmd.buffer.clone(), (index + step) % count));
                    }
                }
                Key::ArrowUp if !modifiers.any() && !app.cmd.history.is_empty() => {
                    let n = app.cmd.history.len();
                    let pos = app.cmd.history_pos.map(|p| p.saturating_sub(1)).unwrap_or(n - 1);
                    app.cmd.history_pos = Some(pos);
                    app.cmd.buffer = app.cmd.history.get(pos).cloned().unwrap_or_default();
                    app.cmd.caret = None;
                    app.cmd.first_active = None;
                }
                Key::ArrowDown if !modifiers.any() => {
                    if !options_key(app, 1)
                        && let Some(p) = app.cmd.history_pos
                    {
                        let np = p + 1;
                        if np >= app.cmd.history.len() {
                            app.cmd.history_pos = None;
                            app.cmd.buffer.clear();
                        } else {
                            app.cmd.history_pos = Some(np);
                            app.cmd.buffer = app.cmd.history.get(np).cloned().unwrap_or_default();
                            app.cmd.caret = None;
                            app.cmd.first_active = None;
                        }
                    }
                }
                Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End if !modifiers.any() => app.cmd.move_caret(key),
                Key::Tab => tab(app),
                Key::Delete => forward_delete(app, repeat, modifiers),
                _ => {}
            },
            _ => {}
        }
        if app.cmd.suggestion_index().is_none() {
            app.cmd.suggestion = None;
        }
        app.cmd.note_typing();
    }
    finish_keyboard_escapes(app, ctx, used_escapes);
    app.cmd.forget_stale_first(dyn_frame(app).is_some());
}

/// Remove only the Escape presses handled by the drawing, leaving later presses available.
fn finish_keyboard_escapes(app: &mut CadApp, ctx: &egui::Context, used_escapes: Vec<usize>) {
    if !used_escapes.is_empty() {
        crate::framework::note_taken_escape(ctx);
        ctx.input_mut(|input| {
            for at in used_escapes.into_iter().rev() {
                input.events.remove(at);
            }
        });
    }
    // With nothing focused, Escape is the window's Cancel intent, kept out of egui's events.
    while app.session.settings_dialog().is_none() && crate::framework::window_cancel_pending(ctx) {
        if !keyboard_escape(app, ctx) || esc_owned(app, ctx) || !crate::framework::take_window_cancel(ctx) {
            break;
        }
        crate::framework::note_taken_escape(ctx);
    }
}

fn keyboard_escape(app: &mut CadApp, ctx: &egui::Context) -> bool {
    if app.cmd.options.take().is_some() {
        return true;
    }
    let reaches = esc_reaches_open(app, ctx);
    escape_with(app, reaches)
}

/// The Delete key at the command line: erase the character after the caret. With nothing typed
/// and no command running, a fresh press erases the selection; a held Delete's repeats stay with
/// the command line, so holding it to erase typed text can't run on into the drawing, as with
/// Backspace on a Mac.
fn forward_delete(app: &mut CadApp, repeat: bool, modifiers: egui::Modifiers) {
    if !modifiers.any() && app.cmd.caret() < app.cmd.buffer.len() {
        app.cmd.delete_forward();
    } else if !repeat && app.cmd.buffer.is_empty() && !app.session.prompting() {
        let _ = app.run("erase.selection", serde_json::json!({}));
    }
}

/// What Escape does, and the right-click or menu "Cancel" that stand for it: what was typed so far
/// goes, and so does the running command. When nothing else would take it (no command, LISP
/// routine or held paste, nothing typed or being composed, no selection or half-drawn selection
/// window), it cancels the drawings being opened in the background instead (#3830), so an Esc
/// meant for something else never throws an open away.
pub fn escape(app: &mut CadApp) {
    escape_with(app, true);
}

/// The app's dialogs that close (or cancel what they show) on Esc, each through
/// `dialogs::tool` / `framework::escape_pressed`. The others (Find, Layers, ...) leave Esc to the drawing.
const DIALOGS_TAKING_ESC: [&str; 7] = ["hatch", "wblock", "preview", "pdfimport", "exportsvg", "stylesmanager", "rename"];

/// Whether something other than the command line reads an Esc as things are now: a modal, menu
/// or popup, a widget other than the drawing that has the keyboard, the shortcut editor while it
/// records a key, or a dialog that closes on Esc.
pub(crate) fn esc_owned(app: &CadApp, ctx: &egui::Context) -> bool {
    crate::framework::overlay_open(app, ctx)
        || crate::framework::widget_has_keyboard(ctx)
        || crate::keys::recording(ctx)
        || app.ui.dialog.as_deref().is_some_and(|d| DIALOGS_TAKING_ESC.contains(&d))
}

/// Whether an Esc may reach the drawings being opened in the background (#3830): not one that
/// something else reads. That is decided from what was up before the frame's menus, popups and
/// focused widgets took this Esc and closed ([`CadApp::esc_owned`]), and from what is up now (a
/// dialog an Enter earlier in this pass opened). The selection cycling list and a list grip's
/// choices consume the press they close on before it can reach the command line.
fn esc_reaches_open(app: &CadApp, ctx: &egui::Context) -> bool {
    !app.esc_owned && !esc_owned(app, ctx)
}

/// Whether nothing but the opens would take an Esc: no command, LISP routine or held paste,
/// nothing typed or being composed, no selection or half-drawn selection window.
fn nothing_else(app: &CadApp) -> bool {
    !app.session.prompting()
        && !app.session.lisp_running()
        && !app.paste.holding()
        && app.cmd.buffer.trim().is_empty()
        && app.cmd.preedit.is_empty()
        && app.session.pending_window.is_none()
        && !app.session.state().is_ok_and(|s| !s.selection.is_empty())
}

/// The Start page has no drawing area, so [`keyboard`] doesn't run there and an Esc never reaches
/// the drawing behind the Start tab: one that nothing else reads cancels the drawings being
/// opened, whatever that drawing has running, selected or typed, and leaves it as it is. With
/// nothing focused, Esc is the window's cancel, given once per press (never for key repeats).
pub(crate) fn start_page_escape(app: &mut CadApp, ctx: &egui::Context) {
    if esc_reaches_open(app, ctx)
        && (ctx.input(|input| crate::framework::fresh_escape(&input.events).is_some()) || crate::framework::window_cancel_pending(ctx))
        && app.cancel_opening()
    {
        crate::framework::take_fresh_escape(ctx);
    }
}

/// [`escape`]; with `may_cancel_open` false (an Esc a dialog, menu or popup also reads) it leaves
/// the drawings being opened alone. Returns whether there was anything to cancel.
fn escape_with(app: &mut CadApp, may_cancel_open: bool) -> bool {
    let nothing_else = nothing_else(app);
    if may_cancel_open && nothing_else && app.cancel_opening() {
        return true;
    }
    app.paste.cancel();
    app.cmd.clear_entry();
    app.cmd.preedit.clear();
    app.session.cancel();
    !nothing_else
}

pub fn submit(app: &mut CadApp) {
    app.cmd.preedit.clear();
    // Grip dimensional input: the typed lengths and angles place the grip.
    if crate::grip_dyn::submit(app) {
        return;
    }
    // Dynamic Input: a split entry (`40,30`, `40<90`, `40,`) is completed from the cursor and
    // measured from the last point.
    if let Some(f) = entry_frame(app) {
        let cursor = app.canvas.cursor.unwrap_or(app.session.cursor);
        let last = app.session.last_point;
        let done = crate::dyninput::parse(&app.cmd.buffer, &f).and_then(|e| {
            // A held entry is completed as the preview shows it: at TK, from the point before the
            // run held it. Completed from the run, the lock would be applied a second time.
            let from = if crate::dyninput::holds_cursor(&e, app.cmd.second_locked()) {
                app.canvas.before_run(app.session.tracking_run(cursor).map(|(from, _)| from), cursor)
            } else {
                cursor
            };
            crate::dyninput::complete(&e, &f, from, last)
        });
        if let Some(text) = done {
            app.cmd.buffer = text;
        }
    }
    let selected = app.cmd.suggestion_index();
    app.cmd.suggestion = None;
    let mut text = std::mem::take(&mut app.cmd.buffer);
    // Keep the normal alias and unknown-command fallback until the user explicitly chooses a row.
    let mut completion = None;
    if !app.session.prompting()
        && !text.trim().is_empty()
        && let Some(choice) = suggestions_in(&app.session, text.trim()).into_iter().nth(selected.unwrap_or(0))
    {
        if selected.is_some() {
            text = choice.id;
        } else {
            completion = Some(choice.id.to_ascii_lowercase());
        }
    }
    app.cmd.caret = None;
    app.cmd.locked_second = None;
    app.cmd.first_active = None;
    app.cmd.history_pos = None;
    if !text.trim().is_empty() && !app.session.prompting() {
        app.cmd.history.push(text.clone());
        if app.cmd.history.len() > 200 {
            app.cmd.history.remove(0);
        }
    }
    crate::context_menu::note_input(app, &text);
    if text.is_empty() {
        app.cmdline("");
        return;
    }
    // OPEN with a file name reads it in the background, as File ▸ Open does (no frozen window).
    if !app.session.prompting() && app.open_typed(&text) {
        return;
    }
    app.cmdline_or(&text, completion.as_deref());
}

/// Dock the command line at the bottom of `area` when Options say so: take its strip off `area`
/// and return what is left for the drawing. The strip has room for the bar and the history lines
/// asked for, whether or not there are that many yet, and is at most half of `area`.
pub fn dock(app: &mut CadApp, area: Rect) -> Rect {
    app.cmd.area = Some(area);
    app.cmd.strip = (app.options.dock_command_line && app.ui.show_command_line).then(|| {
        let lines = match app.ui.history_lines.min(MAX_LINES) {
            0 => 0.0,
            n => LINE_H * n as f32 + STRIP_GAP,
        };
        let h = (BAR_H + lines).min((area.height() * 0.5).max(BAR_H)).min(area.height());
        area.with_min_y(area.bottom() - h)
    });
    app.cmd.strip.map_or(area, |strip| area.with_max_y(strip.top()))
}

/// The widths, in points, a floating command line can be set to.
pub const BAR_WIDTHS: std::ops::RangeInclusive<f32> = 360.0..=8192.0;

/// `width` as a width the floating command line can have, in whole points as Options shows it; `None` when it is not a number.
pub fn valid_width(width: f64) -> Option<f32> {
    width.is_finite().then(|| (width as f32).round().clamp(*BAR_WIDTHS.start(), *BAR_WIDTHS.end()))
}

/// The width of a floating command line that follows `canvas`: 48 % of it, 360 to 760 points.
pub(crate) fn automatic_width(canvas: Rect) -> f32 {
    (canvas.width() * 0.48).clamp(360.0, 760.0)
}

/// The floating command bar at the bottom-centre of `canvas`: as wide as the user made it, or else
/// its [`automatic_width`], and never wider than the canvas minus 8 points.
fn floating_bar(app: &CadApp, canvas: Rect) -> Rect {
    let width = app.ui.cmdline_width.and_then(|w| valid_width(w.into())).unwrap_or_else(|| automatic_width(canvas));
    let w = width.min((canvas.width() - 8.0).max(0.0));
    Rect::from_min_size(pos2(canvas.center().x - w / 2.0, canvas.bottom() - BAR_H - 10.0), vec2(w, BAR_H))
}

fn visible_lines(app: &CadApp, canvas: Rect, bar: Rect) -> usize {
    let canvas = app.cmd.strip.unwrap_or(canvas);
    let available = ((bar.top() - canvas.top() - 8.0).max(0.0) / LINE_H) as usize;
    app.ui.history_lines.min(MAX_LINES).min(available)
}

/// Measure the same text we paint. A keyword and its hit target move together,
/// including multi-word choices such as -PURGE's "Orphaned data".
#[derive(Default)]
struct PromptLayout {
    parts: Vec<(Pos2, std::sync::Arc<egui::Galley>, Option<usize>)>,
    cursor: Pos2,
}

impl PromptLayout {
    fn new(app: &CadApp, painter: &egui::Painter, width: f32, input_width: f32) -> Self {
        let mut layout = Self::default();
        let Some(pr) = app.session.current_prompt() else { return layout };
        let t = Tokens::get();
        let font = crate::theme::body();
        let mut add = |text: String, color, keyword: Option<usize>| {
            if text.is_empty() {
                return;
            }
            let g = painter.layout(text, font.clone(), color, width);
            if layout.cursor.x > 0.0 && layout.cursor.x + g.size().x > width {
                layout.cursor.x = 0.0;
                layout.cursor.y += LINE_H;
            }
            let at = layout.cursor;
            if let Some(last) = g.rows.last() {
                layout.cursor.y += last.pos.y;
                layout.cursor.x = if g.rows.len() > 1 { at.x + last.rect().right() } else { at.x + g.size().x };
            }
            // Do not put another option inside a wrapped keyword's hit rectangle.
            if keyword.is_some() && g.rows.len() > 1 {
                layout.cursor.x = 0.0;
                layout.cursor.y += LINE_H;
            }
            layout.parts.push((at, g, keyword));
        };
        if let Some(r) = app.session.running.as_ref().filter(|r| r.id != "grip") {
            add(r.id.to_ascii_uppercase() + " ", t.text_faint, None);
        }
        if pr.raw {
            add(pr.display(), t.text, None);
            if !pr.message.ends_with(' ') {
                layout.cursor.x += 4.0;
            }
            layout.make_room(width, input_width);
            return layout;
        }
        add(crate::i18n::t(&pr.message).to_string(), t.text, None);
        if !pr.keywords.is_empty() {
            let lead = match pr.keyword_lead() {
                " or [" => crate::tl!(" or ["),
                lead => lead,
            };
            add(lead.into(), t.text, None);
        }
        for (i, keyword) in pr.keywords.iter().enumerate() {
            if i > 0 {
                add("/".into(), t.text, None);
            }
            add(keyword.clone(), t.cmd_keyword, Some(i));
        }
        let mut tail = String::new();
        if !pr.keywords.is_empty() {
            tail.push(']');
        }
        if let Some(d) = pr.default {
            tail.push_str(&format!(" <{d}>"));
        }
        tail.push_str(": ");
        add(tail, t.text, None);
        layout.make_room(width, input_width);
        layout
    }

    fn make_room(&mut self, width: f32, input_width: f32) {
        if self.cursor.x + input_width > width {
            self.cursor.x = 0.0;
            self.cursor.y += LINE_H;
        }
    }

    fn paint(&self, ui: &mut egui::Ui, origin: Pos2, app: &mut CadApp) {
        let t = Tokens::get();
        for (offset, g, keyword) in &self.parts {
            let at = origin + offset.to_vec2();
            if let Some(i) = keyword {
                let rect = Rect::from_min_size(at, g.size()).intersect(ui.clip_rect());
                let resp = ui.interact(rect, ui.scope_id().with(("kw", i)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), g.text()));
                if resp.hovered() || resp.has_focus() {
                    ui.painter().rect_filled(rect, 2.0, t.cmd_keyword_hover);
                }
                if resp.clicked() {
                    pick_option(app, g.text().to_owned());
                }
            }
            ui.painter().galley(at, g.clone(), t.text);
        }
    }
}

/// Draw the command bar and its history. Docked, they fill the strip [`dock`] took below `canvas`.
/// Otherwise they float over the bottom-centre of `canvas` ([`floating_bar`]).
pub fn show(app: &mut CadApp, ui: &mut egui::Ui, canvas: Rect) {
    let t = Tokens::get();
    let h = BAR_H;
    let strip = app.cmd.strip;
    // A long prompt, AutoComplete and the full history reach up over the drawing.
    let canvas = strip.map_or(canvas, |s| canvas.union(s));
    let entry = if let Some(s) = strip { s.with_min_y(s.bottom() - h) } else { floating_bar(app, canvas) };
    let w = entry.width();
    let p = ui.painter_at(canvas);
    if let Some(s) = strip {
        p.rect_filled(s, 0.0, t.cmd_bg);
        p.hline(s.x_range(), s.top(), Stroke::new(1.0, t.cmd_border));
    }
    let font = crate::theme::body();
    // The IME's composition text sits at the caret (underlined) until it is committed.
    let at = app.cmd.caret();
    let input = p.layout_no_wrap(format!("{}{}{}", &app.cmd.buffer[..at], app.cmd.preedit, &app.cmd.buffer[at..]), font, t.text);
    let composed_from = app.cmd.buffer[..at].chars().count();
    let caret_at = composed_from + app.cmd.preedit.chars().count();
    // Leave room for the prompt glyph on the left and the history chevron on the right.
    let left = entry.left() + 30.0;
    let width = (entry.right() - 28.0 - left).max(1.0);
    let input_width = input.size().x;
    let prompt = PromptLayout::new(app, &p, width, input_width);
    let mut bar = entry;
    let scrolling = prompt.cursor.y > (entry.top() - canvas.top()).max(0.0);
    bar.min.y = (entry.top() - prompt.cursor.y).max(canvas.top()).min(entry.top());
    history(app, ui, canvas, bar);
    // History lines above the bar (the expanded window replaces them).
    let n = if app.cmd.expanded { 0 } else { visible_lines(app, canvas, bar) };
    let lines: Vec<String> = app.session.log.iter().rev().take(n).rev().cloned().collect();
    if !lines.is_empty() {
        let lh = 16.0;
        let hr = Rect::from_min_size(pos2(bar.left(), bar.top() - lh * lines.len() as f32 - 4.0), vec2(w, lh * lines.len() as f32 + 2.0));
        if strip.is_none() {
            p.rect_filled(hr, 3.0, t.cmd_history);
        }
        for (i, l) in lines.iter().enumerate() {
            p.text(pos2(hr.left() + 8.0, hr.top() + 1.0 + lh * i as f32), egui::Align2::LEFT_TOP, l, crate::theme::small(), t.text_dim);
        }
    }
    p.rect_filled(bar, 3.0, t.cmd_bg);
    p.rect_stroke(bar, 3.0, Stroke::new(1.0, t.cmd_border), egui::StrokeKind::Inside);
    // Prompt glyph.
    p.text(pos2(bar.left() + 8.0, bar.top() + h / 2.0), egui::Align2::LEFT_CENTER, ">_", crate::theme::mono(), t.text_dim);
    let origin = pos2(left, bar.top() + (h - LINE_H) / 2.0);
    if scrolling {
        // On a very short canvas, keep the input on screen and scroll the prompt above it.
        let viewport = Rect::from_min_max(origin, pos2(bar.right() - 26.0, entry.top()));
        if viewport.is_positive() {
            let prompt = PromptLayout::new(app, &p, (width - 18.0).max(1.0), 0.0);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(viewport).layout(egui::Layout::top_down(egui::Align::Min)));
            egui::ScrollArea::vertical().id_salt("cmd_options").auto_shrink([false, false]).show(&mut child, |ui| {
                ui.set_min_height(prompt.cursor.y + LINE_H);
                prompt.paint(ui, ui.min_rect().min, app);
            });
        }
    } else {
        prompt.paint(ui, origin, app);
    }
    let x = left + if scrolling { 0.0 } else { prompt.cursor.x };
    if !app.session.prompting() && app.cmd.buffer.is_empty() {
        p.text(pos2(x, entry.center().y), egui::Align2::LEFT_CENTER, crate::tl!("Type a command"), egui::FontId::proportional(12.5), t.text_faint);
    }
    let input_painter = p.with_clip_rect(Rect::from_min_max(pos2(left, entry.top()), pos2(left + width + 2.0, entry.bottom())));
    // A long entry is shifted left only as far as it takes to keep the caret in the field, and
    // never past its own end: with the caret at the end, the end shows.
    let in_entry = |chars: usize| input.pos_from_cursor(CCursor::new(chars)).min.x;
    let (composed_in, caret_in) = (in_entry(composed_from), in_entry(caret_at));
    app.cmd.shifted = app.cmd.shifted.max(caret_in - width).min(caret_in).clamp(0.0, (input_width - width).max(0.0));
    let x = x - app.cmd.shifted;
    let caret_x = x + caret_in;
    input_painter.galley(pos2(x, entry.center().y - input.size().y / 2.0), input, t.text);
    if composed_in < caret_in {
        input_painter.line_segment([pos2(x + composed_in, bar.bottom() - 7.0), pos2(caret_x, bar.bottom() - 7.0)], Stroke::new(1.0, t.accent));
    }
    // Caret.
    let blink = (ui.input(|i| i.time) * 2.0).floor() as i64 % 2 == 0;
    if blink {
        p.line_segment([pos2(caret_x + 1.0, entry.top() + 5.0), pos2(caret_x + 1.0, bar.bottom() - 5.0)], Stroke::new(1.0, t.text));
    }
    // Where the IME's composition window follows: the whole command line and the caret in it.
    let caret = Rect::from_min_size(pos2(caret_x + 1.0, entry.top() + 5.0), vec2(1.0, h - 10.0));
    app.cmd.ime_rect = Some((bar, caret));
    // History chevron.
    crate::icons::paint(
        &p,
        Rect::from_center_size(pos2(bar.right() - 14.0, bar.center().y), vec2(14.0, 14.0)),
        if app.cmd.expanded { crate::icons::Icon::ChevronDown } else { crate::icons::Icon::ChevronUp },
        false,
    );
    // AutoComplete list.
    if !app.session.prompting() {
        let sug = suggestions_in(&app.session, &app.cmd.buffer);
        if !sug.is_empty() {
            let rh = 20.0;
            let lr = Rect::from_min_size(
                pos2(bar.left(), bar.top() - 6.0 - rh * sug.len() as f32 - (if lines.is_empty() { 0.0 } else { 16.0 * lines.len() as f32 + 6.0 })),
                vec2(bar.width(), rh * sug.len() as f32),
            );
            p.rect_filled(lr, 3.0, t.list_bg);
            p.rect_stroke(lr, 3.0, Stroke::new(1.0, t.cmd_border), egui::StrokeKind::Inside);
            for (i, s) in sug.iter().enumerate() {
                let r = Rect::from_min_size(pos2(lr.left(), lr.top() + rh * i as f32), vec2(lr.width(), rh));
                let resp = ui.interact(r, ui.scope_id().with(("sug", i)), Sense::click());
                let selected = i == app.cmd.suggestion_index().unwrap_or(0);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, resp.enabled(), selected, &s.display));
                if resp.hovered() || selected {
                    p.rect_filled(r.shrink(1.0), 2.0, if resp.hovered() { t.cmd_keyword_hover } else { t.list_row });
                }
                p.text(Pos2::new(r.left() + 8.0, r.center().y), egui::Align2::LEFT_CENTER, &s.display, crate::theme::body(), t.text);
                p.text(
                    Pos2::new(r.right() - 8.0, r.center().y),
                    egui::Align2::RIGHT_CENTER,
                    crate::i18n::t(s.label),
                    crate::theme::small(),
                    t.text_faint,
                );
                if resp.clicked() {
                    app.cmd.buffer.clear();
                    app.start(&s.id.to_ascii_lowercase());
                }
            }
        }
    }
}

/// The command line's areas, laid out like [`show`] draws them.
struct Zones {
    /// The inline history lines (when there are any and the window is closed).
    lines: Option<Rect>,
    /// The expanded history window.
    window: Option<Rect>,
    chevron: Rect,
    /// The top edge that resizes the inline history.
    grip: Rect,
    /// The left and right edges that widen the floating bar.
    sides: Option<[Rect; 2]>,
    /// Everything, AutoComplete list included: kept away from the drawing underneath.
    all: Rect,
}

fn zones(app: &CadApp, canvas: Rect, bar: Rect) -> Zones {
    let n = if app.cmd.expanded { 0 } else { visible_lines(app, canvas, bar).min(app.session.log.len()) };
    let lines =
        (n > 0).then(|| Rect::from_min_size(pos2(bar.left(), bar.top() - LINE_H * n as f32 - 4.0), vec2(bar.width(), LINE_H * n as f32 + 2.0)));
    let window = app.cmd.expanded.then(|| {
        // As tall as the log (at least three lines), at most half the drawing area.
        let full = LINE_H * app.session.log.len().max(3) as f32 + 4.0;
        let h = full.min((canvas.height() * 0.5).max(3.0 * LINE_H));
        Rect::from_min_size(pos2(bar.left(), bar.top() - h - 4.0), vec2(bar.width(), h + 2.0))
    });
    let strip = app.cmd.strip;
    let top = window.or(strip).or(lines).map_or(bar.top(), |r| r.top()).min(bar.top());
    let grip = Rect::from_min_max(pos2(bar.left(), top - 3.0), pos2(bar.right(), top + 3.0));
    let sides = strip.is_none().then(|| [bar.left(), bar.right()].map(|x| Rect::from_x_y_ranges(x - 3.0..=x + 3.0, bar.y_range())));
    let mut all = strip.map_or(bar, |s| s.union(bar)).union(grip);
    if let Some([left, right]) = sides {
        all = all.union(left).union(right);
    }
    if !app.session.prompting() {
        let k = suggestions_in(&app.session, &app.cmd.buffer).len();
        if k > 0 {
            let above = if n == 0 { 0.0 } else { LINE_H * n as f32 + 6.0 };
            all = all.union(Rect::from_min_size(pos2(bar.left(), bar.top() - 6.0 - 20.0 * k as f32 - above), vec2(bar.width(), 1.0)));
        }
    }
    Zones { lines, window, chevron: Rect::from_center_size(pos2(bar.right() - 14.0, bar.center().y), vec2(24.0, 22.0)), grip, sides, all }
}

/// The pointer on the command line: one widget under all of it keeps clicks, drags and the wheel
/// off the drawing (the keywords and AutoComplete rows sit on top of it). Clicking the history
/// lines or the chevron opens/closes the history window (`ui.toggle.history`, also F2); dragging
/// the top edge sets how many lines show (`ui.cmdline.lines`), and a side edge of the floating bar
/// how wide it is (`ui.cmdline.width`).
fn history(app: &mut CadApp, ui: &mut egui::Ui, canvas: Rect, bar: Rect) {
    let z = zones(app, canvas, bar);
    let resp = ui.interact(z.all, ui.scope_id().with("cmdline"), Sense::click_and_drag());
    let at = resp.hover_pos().or(resp.interact_pointer_pos());
    let on_side = |p: Pos2| z.sides.is_some_and(|s| s.iter().any(|r| r.contains(p)));
    let on_grip = |p: Pos2| z.grip.contains(p) && z.window.is_none() && !on_side(p);
    let on_toggle = |p: Pos2| z.chevron.contains(p) || z.lines.is_some_and(|r| r.contains(p));
    if app.cmd.widen_from.is_some() || (app.cmd.resize_from.is_none() && at.is_some_and(on_side)) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    } else if app.cmd.resize_from.is_some() || at.is_some_and(on_grip) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    } else if at.is_some_and(on_toggle) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.drag_started()
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
        && on_grip(o)
    {
        // A long prompt fills the strip's lines while it is on; the strip still has room for them.
        let bar = app.cmd.strip.map_or(bar, |s| s.with_min_y(s.bottom() - BAR_H));
        app.cmd.resize_from = Some((o.y, visible_lines(app, canvas, bar)));
    }
    // The bar stays centred, so both edges move and the dragged one keeps to the pointer; past the
    // middle the bar stays at its narrowest.
    let from_middle = |p: Pos2, side: f32| (p.x - bar.center().x) * side;
    if resp.drag_started()
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
        && on_side(o)
    {
        let side = if o.x < bar.center().x { -1.0 } else { 1.0 };
        app.cmd.widen_from = Some((side, from_middle(o, side) - bar.width() / 2.0));
    }
    if let Some((side, outside)) = app.cmd.widen_from {
        if let (true, Some(p)) = (resp.dragged() && z.sides.is_some(), resp.interact_pointer_pos()) {
            let _ = app.run("ui.cmdline.width", serde_json::json!({ "width": ((from_middle(p, side) - outside) * 2.0).min(canvas.width() - 8.0) }));
        } else {
            app.cmd.widen_from = None;
        }
    }
    if let Some((y0, n0)) = app.cmd.resize_from {
        if let (true, Some(p)) = (resp.dragged(), resp.interact_pointer_pos()) {
            let n = (n0 as f32 + (y0 - p.y) / LINE_H).round().clamp(0.0, MAX_LINES as f32) as usize;
            if n != app.ui.history_lines {
                let _ = app.run("ui.cmdline.lines", serde_json::json!({ "lines": n }));
            }
        } else {
            app.cmd.resize_from = None;
        }
    }
    if resp.clicked() && resp.interact_pointer_pos().is_some_and(on_toggle) {
        let _ = app.run("ui.toggle.history", serde_json::json!({}));
    }
    crate::shortcut_menus::attach(app, ui, &resp, crate::shortcut_menus::command_line_entries);
    if let Some(r) = zones(app, canvas, bar).window {
        history_window(app, ui, r);
    }
}

/// The expanded history: the whole command log, scrollable, newest at the bottom.
fn history_window(app: &CadApp, ui: &mut egui::Ui, r: Rect) {
    let t = Tokens::get();
    ui.painter().rect_filled(r, 3.0, t.cmd_bg);
    ui.painter().rect_stroke(r, 3.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
    let inner = r.shrink2(vec2(8.0, 3.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
    child.spacing_mut().item_spacing.y = 0.0;
    let log = &app.session.log;
    egui::ScrollArea::vertical().id_salt("cmd_history").stick_to_bottom(true).auto_shrink([false, false]).show_rows(
        &mut child,
        LINE_H,
        log.len(),
        |ui, rows| {
            for l in log.get(rows).into_iter().flatten() {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), LINE_H), Sense::hover());
                let p = ui.painter().with_clip_rect(row.intersect(ui.clip_rect()));
                p.text(pos2(row.left(), row.center().y), egui::Align2::LEFT_CENTER, l, crate::theme::small(), t.text_dim);
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::Session;
    use egui::{Event, PointerButton};

    #[test]
    fn purge_options_wrap_inside_the_bar_and_click_like_typed_keywords() {
        use egui::accesskit::Role;
        use egui_kittest::{Harness, kittest::Queryable};

        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.cmdline("-PURGE").unwrap();
        let options = app.session.current_prompt().unwrap().keywords;
        let mut h = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(700.0, 480.0))
            .build_ui_state(|ui, app: &mut CadApp| show(app, ui, ui.max_rect()), app);
        h.run_steps(3);
        let (bar, caret) = h.state().cmd.ime_rect.unwrap();
        assert!(bar.contains_rect(caret));
        for keyword in &options {
            let option = h.get_by_role_and_label(Role::Button, keyword).rect();
            assert!(bar.contains_rect(option), "{keyword} outside the command bar");
        }
        h.set_size(vec2(1600.0, 480.0));
        h.run_steps(3);
        assert!(h.state().cmd.ime_rect.unwrap().0.height() < bar.height());
        h.set_size(vec2(700.0, 480.0));
        h.run_steps(3);
        let first = h.get_by_role_and_label(Role::Button, "Blocks").rect();
        let last = h.get_by_role_and_label(Role::Button, "All");
        assert!(last.rect().top() > first.bottom());
        last.click();
        h.run_steps(3);
        let mut typed = Session::new();
        typed.cmdline("-PURGE").unwrap();
        typed.cmdline("All").unwrap();
        assert_eq!(h.state().session.prompt_text(), typed.prompt_text());
        assert!(h.state().cmd.ime_rect.unwrap().0.height() < bar.height());
    }

    #[test]
    fn compact_canvas_contains_history_controls_without_changing_line_preference() {
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.ui.history_lines = 12;
        for i in 0..20 {
            app.session.echo(format!("line {i}"));
        }
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(300.0, 180.0));
        let bar = floating_bar(&app, canvas);
        let z = zones(&app, canvas, bar);
        assert!(canvas.contains_rect(bar));
        assert!(canvas.contains_rect(z.chevron));
        assert!(z.lines.is_some_and(|r| canvas.contains_rect(r)));
        assert!(canvas.contains_rect(z.grip));
        assert_eq!(app.ui.history_lines, 12);
    }

    pub(super) fn frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<Event>) -> egui::FullOutput {
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        out
    }

    fn press(app: &mut CadApp, ctx: &egui::Context, at: Pos2, pressed: bool) {
        frame(app, ctx, vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: egui::Modifiers::default() }]);
    }

    /// A Greek-layout prefix completes like its Latin keys; a prefix in another script is matched
    /// as it is.
    #[test]
    fn autocomplete_reads_a_greek_layout_prefix_as_its_latin_keys() {
        // ΛΙΝ is the keys L-I-N on the Greek layout: it completes like the Latin prefix does.
        let latin: Vec<String> = suggestions("lin", &|_| false).into_iter().map(|s| s.id).collect();
        assert!(latin.iter().any(|id| id == "LINE"), "{latin:?}");
        let greek: Vec<String> = suggestions("ΛΙΝ", &|_| false).into_iter().map(|s| s.id).collect();
        assert_eq!(greek, latin);
        // A prefix that is not Greek-layout typing is matched as it is.
        assert!(suggestions("ЖЖЖ", &|_| false).is_empty());
    }

    /// A Greek word the user made an alias is offered as that alias's command, which is what Enter
    /// runs.
    #[test]
    fn autocomplete_offers_the_greek_alias_the_user_defined_that_enter_would_run() {
        // Enter runs a word that is an alias as typed, so AutoComplete must not read it as Latin keys first:
        // Ξ is the J key (JOIN's alias), but the user made Ξ an alias of QSAVE. The alias store is
        // process-wide and the alias dialog's tests clear it, so this test takes its turn with them.
        let _alone = crate::aliasdlg::lock_alias_store();
        let mut session = Session::empty();
        session.execute("aliasedit", &serde_json::json!({ "set": { "Ξ": "qsave" } })).unwrap();
        let first = suggestions("Ξ", &|_| false).into_iter().next().map(|s| s.id);
        session.execute("aliasedit", &serde_json::json!({ "remove": ["Ξ"] })).unwrap();
        assert_eq!(first.as_deref(), Some("QSAVE"));
    }

    /// An alias from the user's alias file is offered while its name is typed, as built-in aliases
    /// are, not only once the whole name is there; a built-in alias the user moved to another
    /// command is not offered for its old one.
    #[test]
    fn autocomplete_offers_user_aliases_by_prefix() {
        // The alias store is process-wide and the alias dialog's tests clear it.
        let _alone = crate::aliasdlg::lock_alias_store();
        let mut session = Session::empty();
        // X is EXPLODE's built-in alias; here the user made it XLINE's.
        session.execute("aliasedit", &serde_json::json!({ "set": { "zzkreis": "circle", "zzlänge": "lengthen", "x": "xline" } })).unwrap();
        let partial = suggestions("zzkr", &|_| false);
        let umlaut = suggestions("zzlä", &|_| false);
        let moved = suggestions("x", &|_| false);
        session.execute("aliasedit", &serde_json::json!({ "remove": ["zzkreis", "zzlänge", "x"] })).unwrap();
        assert_eq!(partial.first().map(|s| (s.id.as_str(), s.display.as_str())), Some(("CIRCLE", "ZZKREIS (CIRCLE)")), "{partial:?}");
        assert_eq!(umlaut.first().map(|s| (s.id.as_str(), s.display.as_str())), Some(("LENGTHEN", "ZZLÄNGE (LENGTHEN)")), "{umlaut:?}");
        assert_eq!(moved.first().map(|s| s.id.as_str()), Some("XLINE"), "{moved:?}");
        // EXPLODE's other aliases (XP, XPLODE) still match the prefix; only the moved X is gone.
        assert!(!moved.iter().any(|s| s.display == "X (EXPLODE)"), "{moved:?}");
    }

    /// Several user aliases of one command are each listed, also once one of them is typed in full.
    #[test]
    fn autocomplete_lists_every_user_alias_of_a_command() {
        let _alone = crate::aliasdlg::lock_alias_store();
        let mut session = Session::empty();
        session.execute("aliasedit", &serde_json::json!({ "set": { "spec": "mirror", "specchia": "mirror", "specchio": "mirror" } })).unwrap();
        let typed = suggestions("spe", &|_| false);
        let whole = suggestions("spec", &|_| false);
        session.execute("aliasedit", &serde_json::json!({ "remove": ["spec", "specchia", "specchio"] })).unwrap();
        for found in [&typed, &whole] {
            for display in ["SPEC (MIRROR)", "SPECCHIA (MIRROR)", "SPECCHIO (MIRROR)"] {
                assert_eq!(found.iter().filter(|s| s.id == "MIRROR" && s.display == display).count(), 1, "{display}: {found:?}");
            }
        }
    }

    /// A user alias named in Greek is offered while its beginning is typed, though the
    /// Greek-layout fallback reads the prefix as Latin keys.
    #[test]
    fn autocomplete_offers_a_greek_user_alias_by_prefix() {
        let _alone = crate::aliasdlg::lock_alias_store();
        let mut session = Session::empty();
        session.execute("aliasedit", &serde_json::json!({ "set": { "ΖΖΚΥΚ": "circle" } })).unwrap();
        let greek = suggestions("ΖΖΚ", &|_| false);
        // In another case or with an accent, as Enter would still run it.
        let lower = suggestions("ζζκ", &|_| false);
        let accented = suggestions("ζζκύ", &|_| false);
        // A Latin prefix is not read as Greek: zzk does not offer the Greek alias.
        let latin = suggestions("zzk", &|_| false);
        session.execute("aliasedit", &serde_json::json!({ "remove": ["ΖΖΚΥΚ"] })).unwrap();
        for found in [&greek, &lower, &accented] {
            assert!(found.iter().any(|s| s.id == "CIRCLE" && s.display == "ΖΖΚΥΚ (CIRCLE)"), "{found:?}");
        }
        assert!(!latin.iter().any(|s| s.display.starts_with("ΖΖΚΥΚ")), "{latin:?}");
    }

    /// A Greek word the drawing's LISP defines as a command is not completed to the Latin name of
    /// its keys.
    #[test]
    fn autocomplete_leaves_a_greek_word_the_drawings_lisp_defines_as_typed() {
        // ΛΙΝΕ is the keys of LINE, but the drawing defines a command of that Greek name: Enter runs that
        // command, so Tab must not replace the word with LINE.
        let mut session = Session::new();
        session.cmdline("(defun c:ΛΙΝΕ () (princ))").unwrap();
        for word in ["ΛΙΝΕ", "λινε", "λίνε"] {
            assert!(suggestions_in(&session, word).is_empty(), "{word}: {:?}", suggestions_in(&session, word));
        }
        // Another word of the same keys is still read as Latin: Enter would start LINE for it too.
        assert!(suggestions_in(&session, "ΛΙΝ").iter().any(|s| s.id == "LINE"));
        // Without the definition ΛΙΝΕ completes as LINE.
        let plain = Session::new();
        assert!(suggestions_in(&plain, "ΛΙΝΕ").iter().any(|s| s.id == "LINE"));
    }

    #[test]
    fn ime_preedit_is_shown_and_its_commit_is_inserted_once() {
        use cadcraft_engine::geom::Vec2;
        // TEXT's own text prompt: the command line collects it (TEXTEDIT on a TEXT edits it in
        // place instead, #842, with the IME going into that box).
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.start("text");
        app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
        app.session.input(Input::Text("2.5".into())).unwrap();
        app.session.input(Input::Enter).unwrap();
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Enter text"));
        assert!(app.session.text_editor().is_none(), "no in-place editor at this prompt");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let out = frame(&mut app, &ctx, Vec::new());
        // The IME is enabled for the command line while it is collecting text.
        assert!(out.platform_output.ime.is_some());
        // Composition is shown at the command line but is not part of the text being edited.
        frame(&mut app, &ctx, vec![Event::Ime(egui::ImeEvent::Preedit { text: "zhong".into(), active_range_chars: None })]);
        assert_eq!(app.cmd.preedit, "zhong");
        assert!(app.cmd.buffer.is_empty());
        // The committed text replaces the pre-edit, exactly once.
        frame(&mut app, &ctx, vec![Event::Ime(egui::ImeEvent::Commit("中文".into()))]);
        assert!(app.cmd.preedit.is_empty());
        assert_eq!(app.cmd.buffer, "中文");
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, &ctx, vec![enter(true), enter(false)]);
        let text = app.session.doc().unwrap().model.iter().next().map(|e| match &e.kind {
            cadcraft_engine::doc::EntityKind::Text(t) => t.value.clone(),
            _ => String::new(),
        });
        assert_eq!(text.as_deref(), Some("中文"));
        // An empty line ends TEXT.
        frame(&mut app, &ctx, vec![enter(true), enter(false)]);
        assert!(app.session.running.is_none());
        // No text asked for: the next frame lets the IME go, so it can't swallow ASCII typing.
        let out = frame(&mut app, &ctx, Vec::new());
        assert!(out.platform_output.ime.is_none());
    }

    /// The AutoComplete list lines up with the command line on both sides (#4213).
    #[test]
    fn autocomplete_list_is_as_wide_as_the_command_line() {
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.start("ui.sample");
        app.cmd.buffer = "lin".to_string();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        ctx.enable_accesskit();
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        let Some((bar, _)) = app.cmd.ime_rect else { panic!("the command line was drawn") };
        let Some(update) = out.platform_output.accesskit_update else { panic!("an accessibility tree") };
        let rows: Vec<_> = update
            .nodes
            .iter()
            .filter(|(_, n)| n.label() == Some("LINE") && n.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, n)| n.bounds())
            .collect();
        assert!(!rows.is_empty(), "LINE is suggested");
        for r in rows {
            assert_eq!((r.x0 as f32, r.x1 as f32), (bar.left(), bar.right()), "the row spans the command line");
        }
    }

    #[test]
    fn the_keypad_comma_is_a_point_at_the_command_line_but_not_in_a_text_prompt() {
        use cadcraft_engine::geom::Vec2;
        // The keypad's decimal key under a German layout on the desktop: no physical key, a comma typed.
        let keypad = || {
            vec![
                Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
                Event::Text(",".into()),
            ]
        };
        let main_comma = || {
            vec![
                Event::Key { key: Key::Comma, physical_key: Some(Key::Comma), pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
                Event::Text(",".into()),
            ]
        };
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        let typed = [vec![Event::Text("2".into())], keypad(), vec![Event::Text("5".into())], main_comma(), vec![Event::Text("3".into())]];
        frame(&mut app, &ctx, typed.concat());
        assert_eq!(app.cmd.buffer, "2.5,3");

        // A prompt collecting text keeps the comma the layout types. TEXT's "Enter text" asks at
        // the command line (TEXTEDIT on a TEXT opens the in-place editor instead, #842).
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.start("text");
        app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
        app.session.input(Input::Enter).unwrap();
        app.session.input(Input::Enter).unwrap();
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Enter text"));
        assert!(app.session.text_editor().is_none(), "no in-place editor at this prompt");
        frame(&mut app, &ctx, [vec![Event::Text("2".into())], keypad(), vec![Event::Text("5".into())]].concat());
        assert_eq!(app.cmd.buffer, "2,5");
    }

    #[test]
    fn the_keypad_comma_follows_the_prompt_in_force_when_it_is_typed() {
        use cadcraft_engine::geom::Vec2;
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let keypad = Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.start("text");
        app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Specify height"));
        // One batch: Enter takes the default height, Enter the default rotation, then the keypad's
        // comma arrives at "Enter text" and stays a comma.
        frame(&mut app, &ctx, vec![enter(true), enter(false), enter(true), enter(false), keypad, Event::Text(",".into())]);
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Enter text"));
        assert_eq!(app.cmd.buffer, ",");
    }

    #[test]
    fn the_keypad_comma_is_a_point_at_a_prompt_that_takes_no_text() {
        use cadcraft_engine::geom::Vec2;
        let keypad = Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.start("text");
        app.session.input(Input::Point(Vec2::new(0.0, 0.0))).unwrap();
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Specify height"));
        assert!(app.session.current_prompt().is_some_and(|p| !p.accept.text), "this prompt takes no text");
        frame(&mut app, &ctx, vec![Event::Text("2".into()), keypad, Event::Text(",".into()), Event::Text("5".into())]);
        assert_eq!(app.cmd.buffer, "2.5");
    }

    #[test]
    fn a_prompt_that_takes_names_keeps_the_keypad_comma() {
        let keypad = Event::Key { key: Key::Comma, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.start("-layer");
        app.session.input(Input::Keyword("New".into())).unwrap();
        assert_eq!(app.session.current_prompt().map(|p| p.message.clone()).as_deref(), Some("Enter name list for new layer(s)"));
        frame(&mut app, &ctx, vec![Event::Text("A".into()), keypad, Event::Text(",".into()), Event::Text("B".into())]);
        assert_eq!(app.cmd.buffer, "A,B");
    }

    #[test]
    fn history_expands_by_click_chevron_f2_and_resizes_by_drag_without_touching_the_drawing() {
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.start("ui.sample");
        for i in 0..20 {
            app.session.echo(format!("line {i}"));
        }
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut app, &ctx, Vec::new());
        frame(&mut app, &ctx, Vec::new());
        let canvas = app.canvas.rect.unwrap_or(Rect::NOTHING);
        let bar = floating_bar(&app, canvas);
        let z = zones(&app, canvas, bar);
        let Some(lines) = z.lines else { panic!("three history lines show by default") };
        // A click on the history lines opens the history window, and doesn't start a selection.
        for (at, pressed) in [(lines.center(), true), (lines.center(), false)] {
            frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
            press(&mut app, &ctx, at, pressed);
        }
        frame(&mut app, &ctx, Vec::new());
        assert!(app.cmd.expanded);
        assert!(app.session.pending_window.is_none(), "the click stayed on the command line");
        // The chevron closes it; F2 and TEXTSCR open it.
        let chevron = z.chevron.center();
        press(&mut app, &ctx, chevron, true);
        press(&mut app, &ctx, chevron, false);
        frame(&mut app, &ctx, Vec::new());
        assert!(!app.cmd.expanded);
        let f2 = |pressed| Event::Key { key: Key::F2, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut app, &ctx, vec![f2(true), f2(false)]);
        assert!(app.cmd.expanded);
        assert_eq!(app.run("ui.toggle.history", serde_json::json!({"on": false})), Ok(serde_json::json!({"on": false})));
        app.cmdline("textscr");
        assert!(app.cmd.expanded);
        let _ = app.run("ui.toggle.history", serde_json::json!({"on": false}));
        frame(&mut app, &ctx, Vec::new());
        // Dragging the top edge up by two lines shows two more lines (capped).
        let top = pos2(lines.center().x, lines.top() - 1.0);
        frame(&mut app, &ctx, vec![Event::PointerMoved(top)]);
        press(&mut app, &ctx, top, true);
        for dy in [8.0, 20.0, 2.0 * LINE_H] {
            frame(&mut app, &ctx, vec![Event::PointerMoved(top - vec2(0.0, dy))]);
        }
        press(&mut app, &ctx, top - vec2(0.0, 2.0 * LINE_H), false);
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(app.ui.history_lines, 5);
        assert!(!app.cmd.expanded, "a drag isn't a click");
        assert!(app.session.pending_window.is_none());
        assert_eq!(app.run("ui.cmdline.lines", serde_json::json!({"lines": 99})), Ok(serde_json::json!({"lines": MAX_LINES})));
    }
    #[test]
    fn a_side_edge_of_the_floating_bar_sets_its_width_within_the_drawing() {
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.start("ui.sample");
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(&mut app, &ctx, Vec::new());
        frame(&mut app, &ctx, Vec::new());
        let shown = |app: &CadApp| app.cmd.ime_rect.unwrap().0;
        let drag = |app: &mut CadApp, from: Pos2, to: Pos2| {
            frame(app, &ctx, vec![Event::PointerMoved(from)]);
            press(app, &ctx, from, true);
            for at in [from.lerp(to, 0.5), to] {
                frame(app, &ctx, vec![Event::PointerMoved(at)]);
            }
            press(app, &ctx, to, false);
            frame(app, &ctx, Vec::new());
        };
        let canvas = app.canvas.rect.unwrap();
        let first = shown(&app);
        // Each edge follows the pointer, and the bar stays in the middle.
        drag(&mut app, first.right_center(), first.right_center() + vec2(60.0, 0.0));
        let wide = shown(&app);
        assert!((wide.right() - first.right() - 60.0).abs() < 1.0 && (wide.center().x - first.center().x).abs() < 1.0, "{first:?} {wide:?}");
        drag(&mut app, wide.left_center(), wide.left_center() + vec2(40.0, 0.0));
        let narrower = shown(&app);
        assert!((narrower.left() - wide.left() - 40.0).abs() < 1.0, "{wide:?} {narrower:?}");
        assert!(app.session.pending_window.is_none(), "the drags stayed on the command line");
        // Past the middle it stays at its narrowest, from either side.
        for from in [Rect::right_center, Rect::left_center] {
            app.run("ui.cmdline.width", serde_json::json!({ "width": 700 })).unwrap();
            frame(&mut app, &ctx, Vec::new());
            let bar = shown(&app);
            let from = from(&bar);
            drag(&mut app, from, from + (bar.center() - from) * 1.9);
            assert_eq!(shown(&app).width(), *BAR_WIDTHS.start(), "{bar:?}");
        }
        app.run("ui.cmdline.width", serde_json::json!({ "width": narrower.width() })).unwrap();
        frame(&mut app, &ctx, Vec::new());
        // However far it is dragged, or whatever is asked for, it stays inside the drawing.
        drag(&mut app, narrower.right_center(), canvas.right_center() + vec2(500.0, 0.0));
        assert!(shown(&app).width() > narrower.width() && canvas.contains_rect(shown(&app)));
        app.run("ui.cmdline.width", serde_json::json!({ "width": 1e300 })).unwrap();
        frame(&mut app, &ctx, Vec::new());
        assert!(canvas.contains_rect(shown(&app)));
        assert!(app.run("ui.cmdline.width", serde_json::json!({ "width": "wide" })).is_err());
        app.run("ui.cmdline.width", serde_json::json!({ "width": null })).unwrap();
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(shown(&app), first);
    }

    /// The bar spans the drawing area, not the current viewport.
    #[test]
    fn turning_automatic_off_with_two_viewports_keeps_the_width_of_the_bar() {
        use egui_kittest::{Harness, kittest::Queryable as _};

        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.run("-vports", serde_json::json!({ "option": "2", "arrangement": "vertical" })).unwrap();
        let mut h = Harness::builder().with_context_setup(crate::framework::install_headless).with_size(vec2(1600.0, 1000.0)).build_ui_state(
            |ui, app: &mut CadApp| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        let bar = h.state().cmd.ime_rect.unwrap().0.width();
        assert!(bar > automatic_width(h.state().canvas.rect.unwrap()) + 1.0, "wider than one viewport asks for: {bar}");
        h.state_mut().ui.dialog = Some("options:display".into());
        h.run_steps(3);
        h.get_by_label("Automatic").click();
        h.run_steps(3);
        let set = h.state().ui.cmdline_width.expect("Automatic is off");
        assert!((set - bar).abs() <= 1.0, "set {set}, shown {bar}");
    }

    #[test]
    fn a_long_entry_is_shifted_only_to_keep_its_caret_in_the_field() {
        use egui_kittest::Harness;

        fn caret_after(h: &mut Harness<'_, CadApp>, key: Key) -> (Rect, Rect) {
            h.state_mut().cmd.move_caret(key);
            h.run_steps(3);
            h.state().cmd.ime_rect.unwrap()
        }
        let mut app = CadApp::new(Session::empty(), crate::Services::default());
        app.cmd.type_text(&"0123456789 ".repeat(20), None);
        let mut h = Harness::builder()
            .with_context_setup(crate::framework::install_headless)
            .with_size(vec2(700.0, 480.0))
            .build_ui_state(|ui, app: &mut CadApp| show(app, ui, ui.max_rect()), app);
        let (bar, end) = caret_after(&mut h, Key::End);
        assert!(bar.contains_rect(end), "the end of a long entry shows");
        let (_, before_end) = caret_after(&mut h, Key::ArrowLeft);
        assert!(before_end.left() < end.left(), "Left moves the caret in the field, not the text under it");
        let (bar, home) = caret_after(&mut h, Key::Home);
        assert!(bar.contains_rect(home), "Home shows the start of a long entry");
        assert!(home.left() < before_end.left());
        let (bar, back) = caret_after(&mut h, Key::End);
        assert!(bar.contains_rect(back) && back.left() > home.left(), "End shows the end again");
    }

    #[test]
    fn multiline_raw_prompt_keeps_the_input_after_the_text() {
        let mut app = CadApp::new(Session::new(), crate::Services::default());
        app.session.cmdline(r#"(progn (command "LINE") (getstring "AA\nBB: "))"#).unwrap();

        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let layout = PromptLayout::new(&app, ui.painter(), 1000.0, 80.0);
            let (at, g, _) = layout.parts.last().unwrap();

            assert!(at.x > 4.0);
            assert!(g.rows.len() > 1);
            assert!(layout.cursor.x >= at.x + g.rows.last().unwrap().rect().right());
        });
        out.textures_delta.clear();
    }
}

#[cfg(test)]
mod delete_key_tests {
    use super::*;
    use cadcraft_doc::Handle;

    const PRESS: KeyPress = KeyPress { repeat: false, plain: true };

    #[test]
    fn mac_delete_erases_a_fresh_selection() {
        assert!(backspace_erases(true, PRESS, "", false, true, false));
        // Not on Windows/Linux, where Backspace never deletes objects.
        assert!(!backspace_erases(false, PRESS, "", false, true, false));
        // Nothing selected, a command running, or text on the command line: just edit text.
        assert!(!backspace_erases(true, PRESS, "", false, false, false));
        assert!(!backspace_erases(true, PRESS, "", true, true, false));
        assert!(!backspace_erases(true, PRESS, "m", false, true, false));
        // Option/Cmd+delete are text-editing gestures on macOS.
        assert!(!backspace_erases(true, KeyPress { plain: false, ..PRESS }, "", false, true, false));
    }

    #[test]
    fn holding_delete_to_clear_typing_never_erases() {
        // Auto-repeat after the last character is gone.
        assert!(!backspace_erases(true, KeyPress { repeat: true, ..PRESS }, "", false, true, false));
        // Typed, then cleared with separate presses: still not erased.
        assert!(!backspace_erases(true, PRESS, "", false, true, true));
    }

    #[test]
    fn typing_is_forgotten_when_the_selection_changes() {
        let mut c = CmdLine::default();
        c.watch_selection(&[Handle(1)]);
        c.buffer.push('m');
        c.note_typing();
        c.buffer.clear();
        c.watch_selection(&[Handle(1)]);
        assert!(c.typed_since_selection);
        c.watch_selection(&[Handle(1), Handle(2)]);
        assert!(!c.typed_since_selection);
    }
}

#[cfg(test)]
mod autocomplete_tests {
    use super::tests::frame;
    use super::*;

    #[test]
    fn exact_alias_is_first_suggestion_with_alias_display() {
        let rec = suggestions("rec", &|_| false);
        assert!(!rec.is_empty());
        assert_eq!(rec[0].id, "RECTANG");
        assert_eq!(rec[0].display, "REC (RECTANG)");
        assert_eq!(rec[0].label, "Rectangle");
        // RECOVER should follow RECTANG, not precede it
        assert!(rec.iter().any(|s| s.id == "RECOVER"));
        assert_eq!(rec[1].id, "RECOVER");
        assert_eq!(rec[1].display, "RECOVER");

        let l = suggestions("l", &|_| false);
        assert_eq!(l[0].id, "LINE");
        assert_eq!(l[0].display, "L (LINE)");

        let c = suggestions("c", &|_| false);
        assert_eq!(c[0].id, "CIRCLE");
        assert_eq!(c[0].display, "C (CIRCLE)");

        let co = suggestions("co", &|_| false);
        assert_eq!(co[0].id, "COPY");
        assert_eq!(co[0].display, "CO (COPY)");
    }

    #[test]
    fn prefix_without_alias_shows_command_id() {
        let rect = suggestions("rect", &|_| false);
        assert_eq!(rect[0].id, "RECTANG");
        assert_eq!(rect[0].display, "RECTANG");

        let line = suggestions("line", &|_| false);
        assert_eq!(line[0].id, "LINE");
        assert_eq!(line[0].display, "LINE");
    }

    #[test]
    fn tab_autocompletes_alias_to_resolved_command() {
        let mut app = CadApp::new(cadcraft_engine::Session::empty(), crate::Services::default());
        app.cmd.buffer = "rec".to_string();
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "RECTANG");
    }

    fn key(key: Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn keyboard_context(app: &mut CadApp) -> egui::Context {
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        frame(app, &ctx, Vec::new());
        ctx
    }

    /// #5608: what is typed once Save Changes is up, even in the frame it opens in, runs nothing
    /// behind it.
    #[test]
    fn save_changes_keeps_the_keys_from_the_command_line() {
        use egui::Modifiers as M;
        let mut app = app();
        app.session.execute("circle", &serde_json::json!({ "center": [0, 0], "radius": 1 })).unwrap();
        let ctx = keyboard_context(&mut app);
        let line = || vec![egui::Event::Text("LINE".into()), key(Key::Enter, M::NONE)];
        frame(&mut app, &ctx, [vec![egui::Event::Text("CLOSE".into()), key(Key::Enter, M::NONE)], line()].concat());
        for _ in 0..2 {
            assert!(app.close_prompt().is_some(), "the prompt waits for an answer");
            assert_eq!(app.cmd.buffer, "");
            assert!(!app.session.prompting(), "LINE must not start behind the prompt");
            frame(&mut app, &ctx, line());
        }
    }

    #[test]
    fn arrows_browse_history_and_shift_arrows_cycle_before_tab() {
        use egui::Modifiers as M;
        let mut app = app();
        let ctx = keyboard_context(&mut app);
        app.cmd.history = vec!["line".into(), "rec".into()];
        frame(&mut app, &ctx, vec![key(Key::ArrowUp, M::NONE), key(Key::ArrowUp, M::NONE)]);
        assert_eq!(app.cmd.buffer, "line");
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, M::NONE)]);
        assert_eq!(app.cmd.buffer, "rec");
        let count = suggestions_in(&app.session, "rec").len();
        frame(&mut app, &ctx, vec![key(Key::ArrowUp, M::SHIFT)]);
        assert_eq!(app.cmd.suggestion_index(), Some(count - 1));
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, M::SHIFT), key(Key::ArrowDown, M::SHIFT), key(Key::Tab, M::NONE)]);
        assert_eq!(app.cmd.buffer, "RECOVER");
        assert_eq!(app.cmd.history_pos, Some(1));
    }

    /// Left and Right move the caret, Home and End go to either end, and typing, Backspace and
    /// Delete edit where the caret is (#4042); a line recalled from history has its caret at the
    /// end again.
    #[test]
    fn arrows_home_and_end_move_the_caret_where_typing_and_erasing_edit() {
        use egui::Event::Text;
        use egui::Modifiers as M;
        let mut app = app();
        let ctx = keyboard_context(&mut app);
        frame(&mut app, &ctx, vec![Text("lne".into()), key(Key::ArrowLeft, M::NONE), key(Key::ArrowLeft, M::NONE), Text("i".into())]);
        assert_eq!(app.cmd.buffer, "line");
        frame(&mut app, &ctx, vec![key(Key::Home, M::NONE), key(Key::Delete, M::NONE), Text("p".into())]);
        assert_eq!(app.cmd.buffer, "pine");
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, M::NONE), key(Key::Backspace, M::NONE)]);
        assert_eq!(app.cmd.buffer, "pne");
        frame(&mut app, &ctx, vec![key(Key::End, M::NONE), Text("s".into())]);
        assert_eq!(app.cmd.buffer, "pnes");

        app.cmd.history = vec!["circle".into()];
        frame(&mut app, &ctx, vec![key(Key::Home, M::NONE), key(Key::ArrowUp, M::NONE), Text("x".into())]);
        assert_eq!(app.cmd.buffer, "circlex");
    }

    /// A held Delete that erased the typed text stays with the command line: its repeats do not run
    /// on into the drawing, where a fresh press erases the selected objects.
    #[test]
    fn a_held_delete_that_cleared_the_text_does_not_erase_the_selection() {
        use egui::Event::Text;
        use egui::Modifiers as M;
        let mut app = app();
        let ctx = keyboard_context(&mut app);
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        let line = app.session.doc().ok().and_then(|d| d.model.iter().last().map(|e| e.handle)).expect("a line");
        let there = |app: &CadApp| app.session.doc().is_ok_and(|d| d.entity(line).is_some());
        app.session.set_selection(vec![line]);
        let held = || egui::Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: true, modifiers: M::NONE };
        frame(&mut app, &ctx, vec![Text("li".into()), key(Key::Home, M::NONE), key(Key::Delete, M::NONE), held(), held(), held()]);
        assert!(app.cmd.buffer.is_empty());
        assert!(there(&app), "the held key erased the selected line");
        // Released and pressed again with nothing typed, the key is the drawing's.
        let released = egui::Event::Key { key: Key::Delete, physical_key: None, pressed: false, repeat: false, modifiers: M::NONE };
        frame(&mut app, &ctx, vec![released, key(Key::Delete, M::NONE)]);
        assert!(!there(&app));
    }

    /// The caret belongs to one entry: when the same text comes back after Escape, Enter, a recall
    /// from history or AutoComplete, its caret is at the end, not where the entry before left it.
    #[test]
    fn the_same_text_entered_again_has_its_caret_at_the_end() {
        use egui::Event::Text;
        use egui::Modifiers as M;
        for (how, back) in [
            ("typed after Escape", vec![key(Key::Escape, M::NONE), Text("LINE".into())]),
            ("typed after Enter", vec![key(Key::Enter, M::NONE), Text("LINE".into())]),
            ("recalled after Escape", vec![key(Key::Escape, M::NONE), key(Key::ArrowUp, M::NONE)]),
            ("recalled over itself", vec![key(Key::ArrowUp, M::NONE)]),
            ("completed to itself", vec![key(Key::Tab, M::NONE)]),
        ] {
            let mut app = app();
            let ctx = keyboard_context(&mut app);
            app.cmd.history = vec!["LINE".into()];
            frame(&mut app, &ctx, vec![Text("LINE".into()), key(Key::ArrowLeft, M::NONE), key(Key::ArrowLeft, M::NONE)]);
            assert!(app.cmd.caret() < app.cmd.buffer.len(), "{how}: the caret is inside the text");
            frame(&mut app, &ctx, back);
            frame(&mut app, &ctx, vec![Text("x".into())]);
            assert_eq!(app.cmd.buffer, "LINEx", "{how}");
        }
    }

    /// Space with the caret inside a LISP expression types a space there, though the whole entry
    /// is a finished expression; at its end Space still submits it.
    #[test]
    fn space_inside_a_lisp_expression_types_a_space_at_the_caret() {
        use egui::Event::Text;
        use egui::Modifiers as M;
        let space = || vec![key(Key::Space, M::NONE), Text(" ".into())];
        let mut app = app();
        let ctx = keyboard_context(&mut app);
        frame(&mut app, &ctx, vec![Text("(+ 12)".into()), key(Key::ArrowLeft, M::NONE), key(Key::ArrowLeft, M::NONE)]);
        frame(&mut app, &ctx, space());
        assert_eq!(app.cmd.buffer, "(+ 1 2)");
        frame(&mut app, &ctx, vec![key(Key::End, M::NONE)]);
        frame(&mut app, &ctx, space());
        assert_eq!(app.cmd.buffer, "", "Space after the closing parenthesis submits");
    }

    #[test]
    fn enter_and_space_start_the_chosen_command_even_for_an_exact_alias() {
        use egui::Modifiers as M;
        for accept in [vec![key(Key::Enter, M::NONE)], vec![key(Key::Space, M::NONE), egui::Event::Text(" ".into())]] {
            let mut app = app();
            let ctx = keyboard_context(&mut app);
            app.cmd.buffer = "c".into();
            let choices = suggestions_in(&app.session, "c");
            let index = choices.iter().position(|s| s.id == "COPY").unwrap();
            assert!(index > 0);
            frame(&mut app, &ctx, vec![key(Key::ArrowDown, M::SHIFT); index]);
            frame(&mut app, &ctx, accept);
            assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("copy"));
            assert_eq!(app.cmd.history.last().map(String::as_str), Some("COPY"));
        }
    }

    #[test]
    fn editing_the_prefix_discards_the_selection() {
        use egui::Modifiers as M;
        let mut app = app();
        let ctx = keyboard_context(&mut app);
        app.cmd.buffer = "rec".into();
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, M::SHIFT), egui::Event::Text("t".into()), key(Key::Backspace, M::NONE)]);
        assert_eq!(app.cmd.buffer, "rec");
        assert_eq!(app.cmd.suggestion_index(), None);
    }

    fn app() -> CadApp {
        let mut app = CadApp::new(cadcraft_engine::Session::empty(), crate::Services::default());
        app.start("ui.sample");
        app
    }

    #[test]
    fn enter_on_a_partial_name_runs_the_highlighted_suggestion() {
        let mut app = app();
        app.cmd.buffer = "RECT".to_string();
        submit(&mut app);
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("rectang"));
        assert!(!app.session.log.iter().any(|l| l.contains("unknown command")), "{:?}", app.session.log);
    }

    #[test]
    fn enter_keeps_exact_names_and_reports_names_nothing_matches() {
        let mut app = app();
        // An exact alias is not replaced by a longer suggestion.
        app.cmd.buffer = "l".to_string();
        submit(&mut app);
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("line"));
        app.session.cancel();
        // A system variable name still acts as SETVAR.
        app.cmd.buffer = "orthomode".to_string();
        submit(&mut app);
        assert_eq!(app.session.running.as_ref().map(|r| r.id.as_str()), Some("setvar"));
        app.session.cancel();
        // No suggestion: still an unknown command.
        app.cmd.buffer = "zzqx".to_string();
        submit(&mut app);
        assert!(app.session.running.is_none());
        assert!(app.session.log.iter().any(|l| l.contains("unknown command")), "{:?}", app.session.log);
    }
}

#[cfg(test)]
mod dyn_tab_tests {
    use super::*;
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::Vec2;

    /// LINE with Dynamic Input on, at its second point (from the origin).
    fn line_from_origin() -> CadApp {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        app.cmdline("line");
        app.cmdline("0,0");
        assert!(dyn_frame(&app).is_some_and(|f| f.base.is_some()), "a second point prompt");
        app
    }

    /// Type `text` at the command line with the Dynamic Input frame on screen.
    fn type_in(app: &mut CadApp, text: &str) {
        let f = dyn_frame(app);
        app.cmd.type_text(text, f);
    }

    fn line_end(app: &CadApp) -> Option<Vec2> {
        app.session.doc().ok()?.model.iter().find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.b.xy()),
            _ => None,
        })
    }

    #[test]
    fn tab_wraps_back_to_the_first_box_and_keeps_the_second_value() {
        // #3201: `40` Tab `90`, Tab back to the length, change it to 50, Enter.
        let mut app = line_from_origin();
        type_in(&mut app, "40");
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "40<");
        assert!(!app.cmd.first_active());
        type_in(&mut app, "90");
        // Tab locks the angle and wraps around to the length box.
        tab(&mut app);
        assert!(app.cmd.first_active() && app.cmd.second_locked());
        // Backspace and typing edit only the length; the angle and its lock stay.
        app.cmd.backspace();
        app.cmd.backspace();
        app.cmd.backspace();
        assert_eq!(app.cmd.buffer, "<90");
        type_in(&mut app, "50");
        assert_eq!(app.cmd.buffer, "50<90");
        assert!(app.cmd.first_active() && app.cmd.second_locked());
        // Tab moves on to the angle box again, and again wraps around.
        tab(&mut app);
        assert!(!app.cmd.first_active());
        assert_eq!(app.cmd.buffer, "50<90");
        tab(&mut app);
        assert!(app.cmd.first_active());
        submit(&mut app);
        let b = line_end(&app);
        assert!(b.is_some_and(|b| b.dist(Vec2::new(0.0, 50.0)) < 1e-9), "{b:?}");
        assert!(!app.cmd.first_active());
    }

    #[test]
    fn a_caret_key_leaves_the_first_box_and_tab_back_to_it_takes_the_caret_along() {
        let mut app = line_from_origin();
        type_in(&mut app, "40");
        tab(&mut app);
        type_in(&mut app, "90");
        tab(&mut app);
        assert!(app.cmd.first_active() && app.cmd.second_locked());
        // Left puts the caret inside the angle: the length box is left, since typing now edits the
        // text at the caret. Nothing was typed, so the angle's lock holds.
        app.cmd.move_caret(Key::ArrowLeft);
        assert!(!app.cmd.first_active() && app.cmd.second_locked());
        // Tab wraps around to the length box again and the caret goes with it: typing edits the
        // length, not the angle the caret was in.
        tab(&mut app);
        assert!(app.cmd.first_active());
        type_in(&mut app, "0");
        assert_eq!(app.cmd.buffer, "400<90");
        assert!(app.cmd.first_active() && app.cmd.second_locked());
    }

    fn run_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    /// The key events of typing `text`, a tab character as a press of Tab.
    fn typed(text: &str) -> Vec<egui::Event> {
        let event = |c: char| match c {
            '\t' => egui::Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE },
            c => egui::Event::Text(c.to_string()),
        };
        text.chars().map(event).collect()
    }

    #[test]
    fn escape_forgets_the_first_box() {
        // Retyping the text the first box was active at must not reactivate it without Tab.
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        app.cmdline("line");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        run_frame(&mut app, &ctx, typed("40\t90\t"));
        assert!(app.cmd.first_active(), "{:?}", app.cmd.buffer);
        let escape = egui::Key::Escape;
        let m = egui::Modifiers::NONE;
        run_frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Key { key: escape, physical_key: None, pressed: true, repeat: false, modifiers: m },
                egui::Event::Key { key: escape, physical_key: None, pressed: false, repeat: false, modifiers: m },
            ],
        );
        app.cmdline("line");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, typed("40<90"));
        assert!(!app.cmd.first_active());
        run_frame(&mut app, &ctx, typed("1"));
        assert_eq!(app.cmd.buffer, "40<901");
    }

    #[test]
    fn dynamic_input_off_edits_the_end_of_the_command_line() {
        // F12 with the first box active: Backspace and typing must edit the end again.
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        app.cmdline("line");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        run_frame(&mut app, &ctx, typed("40\t90\t"));
        assert!(app.cmd.first_active(), "{:?}", app.cmd.buffer);
        app.session.settings.dynmode = false;
        let back = egui::Key::Backspace;
        let m = egui::Modifiers::NONE;
        run_frame(
            &mut app,
            &ctx,
            vec![
                egui::Event::Key { key: back, physical_key: None, pressed: true, repeat: false, modifiers: m },
                egui::Event::Key { key: back, physical_key: None, pressed: false, repeat: false, modifiers: m },
            ],
        );
        assert_eq!(app.cmd.buffer, "40<9");
        assert!(!app.cmd.first_active());
        run_frame(&mut app, &ctx, typed("5"));
        assert_eq!(app.cmd.buffer, "40<95");
    }

    #[test]
    fn the_locked_angle_holds_the_click_once_the_length_is_erased() {
        // #3201: `40` Tab `90` Tab, erase the 40: the angle box keeps its lock, so the canvas
        // cursor lies along 90 degrees at the pointer's distance, and a click places the line's
        // end there.
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        app.cmdline("line");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        run_frame(&mut app, &ctx, typed("40\t90\t"));
        let back = egui::Key::Backspace;
        let m = egui::Modifiers::NONE;
        let key = |pressed| egui::Event::Key { key: back, physical_key: None, pressed, repeat: false, modifiers: m };
        run_frame(&mut app, &ctx, vec![key(true), key(false), key(true), key(false)]);
        assert_eq!(app.cmd.buffer, "<90");
        assert!(app.cmd.first_active() && app.cmd.second_locked());
        let at = center + egui::vec2(37.0, -23.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let c = app.canvas.cursor;
        assert!(c.is_some_and(|c| c.x.abs() < 1e-9 && c.y > 0.0), "{c:?}");
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: m };
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        let b = line_end(&app);
        assert!(b.zip(c).is_some_and(|(b, c)| b.dist(c) < 1e-9), "{b:?} {c:?}");
    }

    #[test]
    fn tab_from_an_empty_second_box_wraps_without_locking() {
        let mut app = line_from_origin();
        type_in(&mut app, "40");
        tab(&mut app);
        tab(&mut app);
        assert!(app.cmd.first_active() && !app.cmd.second_locked());
        // A separator typed in the first box moves to the second box again.
        type_in(&mut app, "5<");
        assert_eq!(app.cmd.buffer, "405<");
        assert!(!app.cmd.first_active());
        type_in(&mut app, "0");
        assert_eq!(app.cmd.buffer, "405<0");
    }

    /// A 10-long line from the origin, SCALE of it at "Specify scale factor" with the base point
    /// at the origin, Dynamic Input on and the pointer over the canvas.
    fn scale_at_factor() -> (CadApp, egui::Context, egui::Pos2) {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        app.cmdline("scale");
        app.cmdline("all");
        app.cmdline("");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        (app, ctx, center)
    }

    fn line_length(app: &CadApp) -> Option<f64> {
        app.session.doc().ok()?.model.iter().find_map(|e| match &e.kind {
            EntityKind::Line(l) => Some(l.a.xy().dist(l.b.xy())),
            _ => None,
        })
    }

    #[test]
    fn the_scale_factor_prompt_shows_one_number_box() {
        // #3788: no distance-and-angle pointer boxes at the factor prompt, so Tab types no `<`
        // and Enter sends the typed factor.
        let (mut app, ctx, _) = scale_at_factor();
        assert!(factor_box(&app));
        assert!(dyn_frame(&app).is_none(), "pointer boxes at the factor prompt");
        // 3, as some command names start with it (3DPOLY).
        run_frame(&mut app, &ctx, typed("3	"));
        assert_eq!(app.cmd.buffer, "3");
        assert_eq!(typed_factor(&app.cmd.buffer), Some(3.0));
        submit(&mut app);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        assert_eq!(line_length(&app), Some(30.0));
    }

    #[test]
    fn a_point_typed_at_the_scale_factor_prompt_is_measured_from_the_base_point() {
        // As the pointer boxes read it: `4<90` is 4 from the base point (here at 100,0), not the
        // absolute point 4<90. So the factor is 4, or with reLative 4 over the 10-long line, 0.4.
        for (relative, factor) in [(false, 4.0), (true, 0.4)] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            app.session.settings.dynmode = true;
            app.cmdline("line 100,0 110,0");
            app.cmdline("");
            app.cmdline("scale");
            app.cmdline("all");
            app.cmdline("");
            app.cmdline("100,0");
            if relative {
                app.cmdline("L");
            }
            assert!(factor_box(&app));
            app.cmd.buffer = "4<90".into();
            submit(&mut app);
            assert!(app.session.running.is_none(), "{:?}", app.session.log);
            let len = line_length(&app).unwrap();
            assert!((len - 10.0 * factor).abs() < 1e-9, "relative {relative}: {len}");
        }
    }

    #[test]
    fn a_click_at_the_scale_factor_prompt_uses_up_a_typed_factor() {
        // As a click does with the pointer boxes: the point is placed, the typed text goes.
        let (mut app, ctx, center) = scale_at_factor();
        run_frame(&mut app, &ctx, typed("2"));
        let at = center + egui::vec2(40.0, 0.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let c = app.canvas.cursor.expect("cursor over the canvas");
        let f = app.session.live_factor(c).expect("a factor at the cursor");
        let m = egui::Modifiers::NONE;
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: m };
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        assert_eq!(app.cmd.buffer, "");
        let len = line_length(&app).unwrap();
        assert!((len - 10.0 * f).abs() < 1e-6, "{len} for the factor {f} at {c:?}");

        // A point typed into the box holds the cursor as with the pointer boxes (`3,` holds X at 3
        // from the base point): the click places it there, and the text goes.
        let (mut app, ctx, _) = scale_at_factor();
        run_frame(&mut app, &ctx, typed("3,"));
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let c = app.canvas.cursor.expect("cursor over the canvas");
        assert!((c.x - 3.0).abs() < 1e-9, "{c:?}");
        let f = app.session.live_factor(c).expect("a factor at the cursor");
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        assert_eq!(app.cmd.buffer, "");
        let len = line_length(&app).unwrap();
        assert!((len - 10.0 * f).abs() < 1e-6, "{len} for the factor {f} at {c:?}");
    }

    #[test]
    fn other_point_prompts_keep_the_pointer_boxes() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        app.cmdline("rotate");
        app.cmdline("all");
        app.cmdline("");
        app.cmdline("0,0");
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_some_and(|f| f.base.is_some()));
        app.session.cancel();
        app.session.set_selection(Vec::new());
        // SCALE's base point prompt is a point prompt.
        app.cmdline("scale");
        app.cmdline("all");
        app.cmdline("");
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_some());
        // Dynamic Input off: no box at all.
        app.cmdline("0,0");
        assert!(factor_box(&app));
        app.session.settings.dynmode = false;
        assert!(!factor_box(&app));
    }

    #[test]
    fn escape_and_a_click_drop_the_second_value_lock() {
        // #3231 review: after Escape or a click, retyping `40<90` must not be locked without Tab.
        for click in [false, true] {
            let mut app = line_from_origin();
            type_in(&mut app, "40<90");
            tab(&mut app);
            assert!(app.cmd.second_locked());
            if click {
                app.cmd.clear_entry();
            } else {
                escape(&mut app);
                app.cmdline("line");
                app.cmdline("0,0");
            }
            type_in(&mut app, "40<90");
            assert!(!app.cmd.second_locked(), "click: {click}");
            assert!(!app.cmd.first_active(), "click: {click}");
        }
    }

    #[test]
    fn a_canvas_click_drops_the_second_value_lock() {
        // #3231: the click is taken when the button goes down; using up the typed `40<90` there
        // must drop the Tab lock too, or retyping `40<90` comes back locked without Tab.
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        app.cmdline("line");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        run_frame(&mut app, &ctx, typed("40<90\t"));
        assert!(app.cmd.second_locked());
        let at = center + egui::vec2(37.0, -23.0);
        let m = egui::Modifiers::NONE;
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: m };
        run_frame(&mut app, &ctx, vec![click(true)]);
        run_frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.cmd.buffer.is_empty(), "{:?}", app.cmd.buffer);
        assert!(!app.cmd.second_locked());
        run_frame(&mut app, &ctx, typed("40<90"));
        assert!(!app.cmd.second_locked());
        assert!(!app.cmd.first_active());
    }
}

#[cfg(test)]
mod lisp_space_tests {
    use super::*;
    use cadcraft_doc::EntityKind;
    use cadcraft_geom::Vec2;

    fn run_frame(app: &mut CadApp, ctx: &egui::Context, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn space_types_inside_an_open_lisp_expression_and_submits_once_closed() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());

        let send = |app: &mut CadApp, text: &str| {
            let mut events = Vec::new();
            for c in text.chars() {
                if c == ' ' {
                    events.push(egui::Event::Key {
                        key: egui::Key::Space,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                events.push(egui::Event::Text(c.to_string()));
            }
            run_frame(app, &ctx, events);
        };

        // Nested forms, an escaped quote, a `)` inside a string and a `;| ... |;` block comment
        // stay open across spaces; once the outer `)` closes the form, Space evaluates it.
        send(&mut app, "(defun c:greet () (princ \"hi \\\" ) there\") ;| ) |; (princ))");
        assert_eq!(app.cmd.buffer, "(defun c:greet () (princ \"hi \\\" ) there\") ;| ) |; (princ))");
        send(&mut app, " ");
        assert!(app.cmd.buffer.is_empty());
        send(&mut app, "greet ");
        assert_eq!(app.session.log.last().map(String::as_str), Some("hi \" ) there"));

        // At point and number prompts (including with the Dynamic Input options menu open),
        // spaces stay inside `(...)` and Space after `)` answers the prompt.
        send(&mut app, "(setq r 5) ");
        send(&mut app, "circle ");
        run_frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key { key: egui::Key::ArrowDown, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }],
        );
        assert!(app.cmd.options.is_some());
        send(&mut app, "(list 3 4) (* 2 r) ");
        assert!(app.session.running.is_none());
        let circle = app.session.doc().unwrap().model.iter().find_map(|e| match &e.kind {
            EntityKind::Circle(c) => Some((c.center.xy(), c.radius)),
            _ => None,
        });
        assert_eq!(circle, Some((Vec2::new(3.0, 4.0), 10.0)));

        // A `)` inside a `;` line comment does not close the form, so Space keeps typing text.
        send(&mut app, "(+ 1 ; ) ");
        assert_eq!(app.cmd.buffer, "(+ 1 ; ) ");
        escape(&mut app);

        // A free-text prompt still keeps spaces after a closing parenthesis as text.
        send(&mut app, "-text 0,0 2.5 0 (3+4) 5");
        assert_eq!(app.cmd.buffer, "(3+4) 5");
    }
}
