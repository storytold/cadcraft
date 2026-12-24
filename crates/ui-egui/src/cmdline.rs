//! The floating command line: history, the active prompt with clickable keywords, typed input
//! (keyboard focus stays on the drawing — typing anywhere goes here) and AutoComplete.

use std::collections::HashSet;

use cadcraft_engine::Input;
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
    /// What was typed at command prompts (not command names), oldest first: the in-command
    /// shortcut menu's Recent Input.
    pub recent_input: Vec<String>,
    /// The expanded history window is open (F2, the chevron, or a click on the history lines).
    pub expanded: bool,
    /// Dragging the history's top edge: (pointer y, line count) when the drag started.
    resize_from: Option<(f32, usize)>,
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
    /// The IME's composition (pre-edit) text: shown after the buffer while composing, never saved.
    pub preedit: String,
    /// The command line's editing rectangle and caret (screen) from the last frame, for the IME's
    /// composition window (see `enable_ime`).
    pub ime_rect: Option<(Rect, Rect)>,
    /// The command line's IME context generation: a new one each time it starts collecting text,
    /// as egui asks of an IME owner that (re)gains focus.
    ime_generation: u64,
    /// Whether the command line published an IME context last frame.
    ime_on: bool,
}

/// The most history lines the command line shows above its bar.
pub const MAX_LINES: usize = 12;
const LINE_H: f32 = 16.0;

/// The Dynamic Input frame for the pointer boxes on screen, or `None` when they are not live
/// (Dynamic Input off, no point prompt, a prompt showing its one scalar value box instead, or a
/// pending selection window).
pub fn dyn_frame(app: &CadApp) -> Option<crate::dyninput::Frame> {
    entry_frame(app).filter(|_| !scalar_box(app))
}

/// The frame a typed point is read in at the prompt on screen with Dynamic Input on: as
/// [`dyn_frame`], and also at a scalar prompt, where a point typed instead of a value (`40<90`,
/// `3,4`) is still measured from the base point, holds the cursor and is used up by a click, as
/// with the pointer boxes.
pub fn entry_frame(app: &CadApp) -> Option<crate::dyninput::Frame> {
    let st = &app.session.settings;
    if !st.dynmode || app.session.pending_window.is_some() {
        return None;
    }
    let p = app.session.current_prompt().filter(cadcraft_engine::pointmod::accepts)?;
    let ucs = app.session.input_ucs();
    Some(crate::dyninput::Frame { base: p.base, cartesian: st.dynpi_cartesian || p.xy, absolute: st.dynpi_absolute, ucs })
}

/// Whether the prompt on screen asks for one scalar value rather than a point: a point prompt
/// that also takes a number, not a distance (`SCALE` factor, `ROTATE` angle, array spacing...).
fn scalar_prompt(p: cadcraft_engine::Prompt) -> bool {
    // A scale factor (`SCALE`, `MOCORO Scale`, `grip SCALE`) is one value too, even without
    // `.scalar()`: its box is the factor box.
    cadcraft_engine::pointmod::accepts(&p) && p.accept.number && !p.distance && (p.scalar || p.angle || p.factor)
}

/// Whether the prompt on screen shows Dynamic Input's single scalar value box
/// ([`scalar_prompt`]): Dynamic Input on, no pending selection window.
pub fn scalar_box(app: &CadApp) -> bool {
    app.session.settings.dynmode && app.session.pending_window.is_none() && app.session.current_prompt().is_some_and(scalar_prompt)
}

/// Whether the prompt on screen shows Dynamic Input's scale factor box
/// ([`cadcraft_engine::Prompt::factor`]): a scalar box whose prompt asks for a scale factor.
pub fn factor_box(app: &CadApp) -> bool {
    scalar_box(app) && app.session.current_prompt().is_some_and(|p| p.factor)
}

/// The factor typed in the scale factor box: the command line's `text` read as SCALE reads a
/// typed factor, when it is one SCALE applies ([`cadcraft_engine::cmd::applied_scale_factor`]).
pub fn typed_factor(text: &str) -> Option<f64> {
    cadcraft_engine::units::parse_distance(text.trim()).and_then(cadcraft_engine::cmd::applied_scale_factor)
}

/// Whether Tab on the command line has something to act on: a running command or LISP prompt, typed
/// text, the Dynamic Input edit frame (or grip value boxes), or a snap marker under the cursor.
pub(crate) fn tab_has_work(app: &CadApp) -> bool {
    app.session.prompting() || !app.cmd.buffer.is_empty() || entry_frame(app).is_some() || app.canvas.snap.is_some()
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
    // A scalar prompt has one value box: Tab types no separator and completes no command name
    // (such a value as 3 would become 3DPOLY). A point already typed (`3,4`, `4<90`) still
    // locks its second coordinate, as it does with the pointer boxes, and over a snap with
    // nothing typed Tab cycles the snaps under the cursor.
    if scalar_box(app) {
        if app.cmd.buffer.is_empty() && app.canvas.snap.is_some() {
            app.canvas.snap_tab = true;
        } else if let Some(f) = entry_frame(app)
            && crate::dyninput::is_split(&app.cmd.buffer, &f)
        {
            lock_second(app, &f);
        }
        return;
    }
    // Over a snap marker with nothing typed, Tab cycles the candidate snaps.
    if app.cmd.buffer.is_empty() && app.canvas.snap.is_some() {
        app.canvas.snap_tab = true;
    } else if let Some(f) = entry_frame(app)
        && let Some(sep) = crate::dyninput::tab_separator(&app.cmd.buffer, &f)
    {
        app.cmd.buffer.push(sep);
    } else if let Some(f) = entry_frame(app)
        && crate::dyninput::is_split(&app.cmd.buffer, &f)
    {
        lock_second(app, &f);
    } else if let Some(s) = suggestions_in(&app.session, &app.cmd.buffer).get(app.cmd.suggestion_index().unwrap_or(0)) {
        app.cmd.buffer = s.id.clone();
    }
}

/// Tab in a split entry: move between its two boxes, locking a fully typed second value so a
/// click keeps it.
fn lock_second(app: &mut CadApp, f: &crate::dyninput::Frame) {
    if app.cmd.first_active() {
        // Back in the first box: Tab moves on to the second one again.
        app.cmd.first_active = None;
    } else {
        // Leaving the second box: a typed value locks as well (both values typed), and Tab
        // wraps around to the first box so its value can be changed.
        if crate::dyninput::can_lock_second(&app.cmd.buffer, f) {
            app.cmd.locked_second = Some(app.cmd.buffer.clone());
        }
        app.cmd.first_active = Some(app.cmd.buffer.clone());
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

    // 3. Alias prefix matches (for commands not yet added): the user's aliases (ALIASEDIT) and the
    //    built-in ones. A built-in alias the user gave to another command is not offered for its
    //    old command, since Enter would run the user's.
    //    A user alias is looked up as typed too: with the Greek-layout fallback `p` holds the Latin
    //    keys, and an alias the user named in Greek would be missed.
    let mut alias_matches: Vec<(String, &'static cadcraft_engine::CommandSpec)> = Vec::new();
    let as_typed = prefix.to_ascii_lowercase();
    let mut user_aliases = cadcraft_engine::cmd::file::user_aliases_starting_with(&p);
    if as_typed != p {
        user_aliases.extend(cadcraft_engine::cmd::file::user_aliases_starting_with(&as_typed));
    }
    for (alias, id) in user_aliases {
        if let Some(c) = cadcraft_engine::cmd::find_command(&id)
            && !c.id.contains('.')
            && !seen_ids.contains(c.id)
        {
            alias_matches.push((alias, c));
        }
    }
    for c in cadcraft_engine::command_specs() {
        if c.id.contains('.') || seen_ids.contains(c.id) {
            continue;
        }
        let matching_alias =
            c.aliases.iter().copied().filter(|a| a.starts_with(&p) && cadcraft_engine::cmd::resolve_alias(a) == c.id).min_by_key(|a| (a.len(), *a));
        if let Some(alias) = matching_alias {
            alias_matches.push((alias.to_string(), c));
        }
    }
    alias_matches.sort_by(|(a, c), (b, d)| (a.chars().count(), a.as_str(), c.id).cmp(&(b.chars().count(), b.as_str(), d.id)));
    for (alias, c) in alias_matches {
        if seen_ids.insert(c.id) {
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
    /// does not reactivate the first box without Tab. `edit_live` is false while the Dynamic Input
    /// edit frame is off (F12 turned it off, or no point prompt accepts input): the record goes too,
    /// and Backspace and typing edit the end of the command line again.
    fn forget_stale_first(&mut self, edit_live: bool) {
        if !edit_live || !self.first_active() {
            self.first_active = None;
        }
    }

    /// Type `text` at the command line: at the end, or into the first Dynamic Input box when Tab
    /// wrapped around to it (the second value, and its lock, are kept). `frame` is the Dynamic
    /// Input edit frame ([`entry_frame`], also on show at a scalar prompt), which decides whether
    /// a separator may switch formats.
    fn type_text(&mut self, text: &str, frame: Option<crate::dyninput::Frame>) {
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
    /// goes, and so do the first-box record and the second value's lock, so typing the same text
    /// again later does not lock anything without Tab.
    pub fn clear_entry(&mut self) {
        self.buffer.clear();
        self.suggestion = None;
        self.first_active = None;
        self.locked_second = None;
    }

    /// Backspace at the command line: erase the last character, or the first Dynamic Input
    /// value's last character while its box is active (the separator and second value stay).
    fn backspace(&mut self) {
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
pub fn keyboard(app: &mut CadApp, ctx: &egui::Context) {
    if crate::framework::widget_has_keyboard(ctx) || crate::keys::recording(ctx) {
        app.cmd.preedit.clear();
        app.cmd.ime_on = false;
        return;
    }
    // Only a payload that can never fit is dropped here; whether the rest fits depends on the
    // buffer after the events before it in this batch, so the event loop checks that.
    let mut rejected_paste = false;
    let mut events = ctx.input(|i| {
        i.events
            .iter()
            .filter(|e| {
                if matches!(e, egui::Event::Paste(t) if t.len() > MAX_PASTED_BUFFER_BYTES) {
                    rejected_paste = true;
                    false
                } else {
                    true
                }
            })
            .cloned()
            .collect::<Vec<_>>()
    });
    if rejected_paste {
        app.session.echo("Clipboard text is too long for the command line (64 KiB limit)");
    }
    // With nothing focused, Escape is the window's cancel, which the runtime keeps out of egui's events.
    if crate::framework::window_cancel_pending(ctx) {
        events.push(egui::Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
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
    for mut ev in events {
        app.cmd.forget_stale_first(entry_frame(app).is_some());
        // Asked per event: an Enter earlier in the same batch can move on to a text prompt.
        let numeric = keypad_types_point(app);
        keypad.step(&mut ev, numeric);
        let space_is_text = app.session.space_is_text(&app.cmd.buffer);
        // The options menu takes the arrows, Enter and Escape; typing closes it.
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
                egui::Event::Key { key: Key::Escape, pressed: true, .. } => {
                    app.cmd.options = None;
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
                    let f = entry_frame(app);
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
                    let f = entry_frame(app);
                    app.cmd.type_text(&text, f);
                }
            }
            egui::Event::Ime(_) => {}
            egui::Event::Key { key, pressed: true, repeat, modifiers, .. } => match key {
                Key::Enter => submit(app),
                // A held Esc's repeats reach no one: the window's cancel comes once per press.
                // Asked at the key: an Enter before it in the same pass can open a dialog that reads Esc.
                Key::Escape => {
                    let reaches = esc_reaches_open(app, ctx);
                    escape_with(app, reaches);
                }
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
                            app.cmd.first_active = None;
                        }
                    }
                }
                Key::Tab => tab(app),
                Key::Delete if app.cmd.buffer.is_empty() && !app.session.prompting() => {
                    let _ = app.run("erase.selection", serde_json::json!({}));
                }
                _ => {}
            },
            _ => {}
        }
        if app.cmd.suggestion_index().is_none() {
            app.cmd.suggestion = None;
        }
        app.cmd.note_typing();
    }
    app.cmd.forget_stale_first(entry_frame(app).is_some());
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
/// `framework::escape_pressed`. The others (Find, Layers, ...) leave Esc to the drawing.
const DIALOGS_TAKING_ESC: [&str; 5] = ["hatch", "wblock", "preview", "pdfimport", "stylesmanager"];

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
/// dialog an Enter earlier in this pass opened); the selection cycling list and a list grip's
/// choices mark the Esc they close on as used.
fn esc_reaches_open(app: &CadApp, ctx: &egui::Context) -> bool {
    !app.esc_owned && !esc_owned(app, ctx) && !app.canvas.esc_used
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
    if crate::framework::window_cancel_pending(ctx) && esc_reaches_open(app, ctx) {
        app.cancel_opening();
    }
}

/// [`escape`]; with `may_cancel_open` false (an Esc a dialog, menu or popup also reads) it leaves
/// the drawings being opened alone.
fn escape_with(app: &mut CadApp, may_cancel_open: bool) {
    let only_the_opens = may_cancel_open && nothing_else(app);
    if only_the_opens && app.cancel_opening() {
        return;
    }
    app.paste.cancel();
    app.cmd.clear_entry();
    app.cmd.preedit.clear();
    app.session.cancel();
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
        let done = crate::dyninput::parse(&app.cmd.buffer, &f).and_then(|e| crate::dyninput::complete(&e, &f, cursor, last));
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

fn visible_lines(app: &CadApp, canvas: Rect, bar: Rect) -> usize {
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

/// Draw the floating command bar and its history over the bottom-centre of `canvas`; the bar is 48 % of the canvas width, clamped to 360–760 points and never wider than the canvas minus 8 points.
pub fn show(app: &mut CadApp, ui: &mut egui::Ui, canvas: Rect) {
    let t = Tokens::get();
    let w = (canvas.width() * 0.48).clamp(360.0, 760.0).min((canvas.width() - 8.0).max(0.0));
    let h = 24.0;
    let entry = Rect::from_min_size(pos2(canvas.center().x - w / 2.0, canvas.bottom() - h - 10.0), vec2(w, h));
    let p = ui.painter_at(canvas);
    let font = crate::theme::body();
    let input = p.layout_no_wrap(app.cmd.buffer.clone(), font.clone(), t.text);
    let preedit = (!app.cmd.preedit.is_empty()).then(|| p.layout_no_wrap(app.cmd.preedit.clone(), font, t.text));
    // Leave room for the prompt glyph on the left and the history chevron on the right.
    let left = entry.left() + 30.0;
    let width = (entry.right() - 28.0 - left).max(1.0);
    let input_width = input.size().x + preedit.as_ref().map_or(0.0, |g| g.size().x);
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
        p.rect_filled(hr, 3.0, t.cmd_history);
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
    let x = x - (input_width - width).max(0.0);
    let mut caret_x = x + input.size().x;
    input_painter.galley(pos2(x, entry.center().y - input.size().y / 2.0), input, t.text);
    // The IME's composition text sits after the buffer (underlined) until it is committed.
    if let Some(pg) = preedit {
        let pw = pg.size().x;
        input_painter.galley(pos2(caret_x, entry.center().y - pg.size().y / 2.0), pg, t.text);
        input_painter.line_segment([pos2(caret_x, bar.bottom() - 7.0), pos2(caret_x + pw, bar.bottom() - 7.0)], Stroke::new(1.0, t.accent));
        caret_x += pw;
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
    let top = window.or(lines).map_or(bar.top(), |r| r.top());
    let grip = Rect::from_min_max(pos2(bar.left(), top - 3.0), pos2(bar.right(), top + 3.0));
    let mut all = bar.union(grip);
    if !app.session.prompting() {
        let k = suggestions_in(&app.session, &app.cmd.buffer).len();
        if k > 0 {
            let above = if n == 0 { 0.0 } else { LINE_H * n as f32 + 6.0 };
            all = all.union(Rect::from_min_size(pos2(bar.left(), bar.top() - 6.0 - 20.0 * k as f32 - above), vec2(bar.width(), 1.0)));
        }
    }
    Zones { lines, window, chevron: Rect::from_center_size(pos2(bar.right() - 14.0, bar.center().y), vec2(24.0, 22.0)), grip, all }
}

/// The pointer on the command line: one widget under all of it keeps clicks, drags and the wheel
/// off the drawing (the keywords and AutoComplete rows sit on top of it). Clicking the history
/// lines or the chevron opens/closes the history window (`ui.toggle.history`, also F2); dragging
/// the top edge sets how many lines show (`ui.cmdline.lines`).
fn history(app: &mut CadApp, ui: &mut egui::Ui, canvas: Rect, bar: Rect) {
    let z = zones(app, canvas, bar);
    let resp = ui.interact(z.all, ui.scope_id().with("cmdline"), Sense::click_and_drag());
    let at = resp.hover_pos().or(resp.interact_pointer_pos());
    let on_grip = |p: Pos2| z.grip.contains(p) && z.window.is_none();
    let on_toggle = |p: Pos2| z.chevron.contains(p) || z.lines.is_some_and(|r| r.contains(p));
    if app.cmd.resize_from.is_some() || at.is_some_and(on_grip) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    } else if at.is_some_and(on_toggle) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.drag_started()
        && let Some(o) = ui.input(|i| i.pointer.press_origin())
        && on_grip(o)
    {
        app.cmd.resize_from = Some((o.y, visible_lines(app, canvas, bar)));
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
    crate::shortcut_menus::attach(app, &resp, crate::shortcut_menus::command_line_entries);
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
        let w = (canvas.width() * 0.48).clamp(360.0, 760.0).min((canvas.width() - 8.0).max(0.0));
        let bar = Rect::from_min_size(pos2(canvas.center().x - w / 2.0, canvas.bottom() - 34.0), vec2(w, 24.0));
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
        let w = (canvas.width() * 0.48).clamp(360.0, 760.0).min((canvas.width() - 8.0).max(0.0));
        let bar = Rect::from_min_size(pos2(canvas.center().x - w / 2.0, canvas.bottom() - 34.0), vec2(w, 24.0));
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

    /// MOCORO Scale is a factor prompt without `.scalar()`: it shows the one factor box (and no
    /// pointer boxes), and Tab types no separator there.
    #[test]
    fn the_mocoro_scale_factor_prompt_shows_one_factor_box() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        app.cmdline("mocoro");
        app.cmdline("all");
        app.cmdline("");
        // The base point first, then the Scale option.
        app.cmdline("0,0");
        app.cmdline("Scale");
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify scale factor");
        assert!(factor_box(&app), "a scale factor prompt is a factor box");
        assert!(scalar_box(&app));
        assert!(dyn_frame(&app).is_none(), "no pointer boxes at the factor prompt");
        app.cmd.buffer = "3".into();
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "3", "Tab types no separator at the factor box");
        submit(&mut app);
        assert_eq!(line_length(&app), Some(30.0), "the typed factor scales the line");
        // MOCORO goes back to its option prompt; Enter ends it.
        app.cmdline("");
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
    }

    /// Tab at a scalar prompt with a split point already typed (`3,4`, `4<90`) still locks the
    /// second coordinate, as with the pointer boxes; it only never types a new separator.
    #[test]
    fn tab_at_a_scalar_prompt_locks_a_typed_split_point() {
        let (mut app, _, _) = scale_at_factor();
        for split in ["3,4", "4<90"] {
            app.cmd.locked_second = None;
            app.cmd.first_active = None;
            app.cmd.buffer = split.into();
            tab(&mut app);
            assert_eq!(app.cmd.locked_second.as_deref(), Some(split), "{split}: Tab locks the typed second value");
        }
    }

    /// SCALE Reference's reference length takes a typed length or two points: `3`, Tab, `4` is
    /// the point (3,4), not the number 34.
    #[test]
    fn scale_reference_takes_two_points_separated_by_tab() {
        let (mut app, ctx, _) = scale_at_factor();
        run_frame(&mut app, &ctx, typed("R\t"));
        assert_eq!(app.cmd.buffer, "R");
        submit(&mut app);
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify reference length");
        assert!(!scalar_box(&app), "the reference length takes a point too");
        run_frame(&mut app, &ctx, typed("3\t4"));
        assert_eq!(app.cmd.buffer, "3,4");
        // The first point then asks for the second: the reference length is their distance, 10
        // (the entry is relative to the first point, as Dynamic Input reads the boxes).
        submit(&mut app);
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify second point");
        app.cmd.buffer = "10,0".into();
        submit(&mut app);
        // A new length of 20 scales the 10-long line by 2.
        app.cmd.buffer = "20".into();
        submit(&mut app);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        assert_eq!(line_length(&app), Some(20.0));
    }

    /// A headless app with Dynamic Input on, a line drawn and the pointer over the canvas.
    fn app_with_line() -> (CadApp, egui::Context) {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        (app, ctx)
    }

    /// Run `commands`, then check the prompt and type `3`, Tab, `4` at it.
    fn tab_through(app: &mut CadApp, ctx: &egui::Context, commands: &[&str], prompt: &str) {
        for c in commands {
            app.cmdline(c);
        }
        run_frame(app, ctx, Vec::new());
        assert_eq!(app.session.current_prompt().unwrap().message, prompt, "{:?}", app.session.log);
        run_frame(app, ctx, typed("3\t4"));
    }

    /// A point answers these prompts with a corner or the first of two points, so they keep the
    /// pointer boxes and Tab's separator: `3`, Tab, `4` is the point (3,4) (`3<4` where there is a
    /// base point and the format is polar), not the number 34. The separator and the next prompt
    /// are the ones a point gives.
    #[test]
    fn prompts_where_a_point_is_a_corner_or_a_first_point_keep_the_tab_separator() {
        const ARRAY_ROWS: &str = "Enter the distance between rows or specify unit cell (---)";
        const MINSERT_ROWS: &str = "Enter distance between rows or specify unit cell (---)";
        // (commands that reach the prompt, its message, what `3`, Tab, `4` reads, the prompt after Enter)
        let cases: [(&[&str], &str, &str, &str); 10] = [
            (&["offset"], "Specify offset distance", "3,4", "Specify second point"),
            (&["-array", "all", "", "R", "2", "2"], ARRAY_ROWS, "3,4", "Specify opposite corner"),
            (&["-insert", "B", "scale"], "Specify scale factor for XYZ axes", "3,4", "Specify second point"),
            (&["-insert", "B", "X"], "Specify X scale factor", "3,4", "Specify second point"),
            (&["-insert", "B", "Y"], "Specify Y scale factor", "3,4", "Specify second point"),
            (&["-insert", "B", "Z"], "Specify Z scale factor", "3,4", "Specify second point"),
            (&["-insert", "B", "20,10"], "Enter X scale factor, specify opposite corner", "3<4", "Specify rotation angle"),
            // After XYZ the X scale still takes the opposite corner, and Z is asked next.
            (&["-insert", "B", "20,10", "XYZ"], "Specify X scale factor", "3<4", "Specify Z scale factor or"),
            (&["minsert", "B", "20,10", "1", "", "0", "2", "2"], MINSERT_ROWS, "3,4", "Specify opposite corner"),
            (&["minsert", "B", "20,10", "1", "", "0", "2", "2", "5"], "Specify distance between columns (|||)", "3,4", "Specify second point"),
        ];
        for (commands, prompt, buffer, next) in cases {
            let (mut app, ctx) = app_with_line();
            let line = app.session.doc().unwrap().model.last().unwrap().handle.hex();
            // Keep the line: the -ARRAY case selects it.
            let block = serde_json::json!({"name": "B", "base": [0, 0], "keep": "retain", "handles": [line]});
            app.session.execute("-block", &block).unwrap();
            tab_through(&mut app, &ctx, commands, prompt);
            assert!(!scalar_box(&app), "{prompt}: a point is not a number here");
            assert_eq!(app.cmd.buffer, buffer, "{prompt}");
            submit(&mut app);
            assert_eq!(app.session.current_prompt().map(|p| p.message), Some(next.to_owned()), "{prompt}: {:?}", app.session.log);
        }
    }

    /// INSERT's rotation angle takes a number, or a point measured from the insertion point as
    /// the same number: it keeps the one value box, and Tab leaves what was typed.
    #[test]
    fn a_prompt_that_reads_a_point_as_the_same_number_keeps_one_scalar_box() {
        let (mut app, ctx) = app_with_line();
        let line = app.session.doc().unwrap().model.last().unwrap().handle.hex();
        app.session.execute("-block", &serde_json::json!({"name": "B", "base": [0, 0], "handles": [line]})).unwrap();
        for c in ["-insert", "B", "20,10", "1", ""] {
            app.cmdline(c);
        }
        run_frame(&mut app, &ctx, Vec::new());
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify rotation angle", "{:?}", app.session.log);
        assert!(scalar_box(&app));
        assert!(dyn_frame(&app).is_none());
        run_frame(&mut app, &ctx, typed("3\t"));
        assert_eq!(app.cmd.buffer, "3");
    }

    /// ROTATE Reference's new angle is a scalar prompt with the live angle from the base point,
    /// as ROTATE's own angle prompt.
    #[test]
    fn rotate_reference_new_angle_has_a_live_value() {
        let (mut app, ctx, center) = rotate_at_angle();
        run_frame(&mut app, &ctx, typed("R\t"));
        submit(&mut app);
        app.cmd.buffer = "0".into();
        submit(&mut app);
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify the new angle");
        let at = center + egui::vec2(100.0, -50.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        let c = app.canvas.cursor.expect("cursor over the canvas");
        assert!(app.session.live_value(c).is_some(), "the new angle has a live value at the cursor");
    }

    /// At a scalar prompt, editing a split point after Tab works on the first box through the
    /// edit frame (`entry_frame`): Backspace removes the first value, not the second, and typing
    /// replaces the first value while `<90` and its lock stay.
    #[test]
    fn a_scalar_prompt_edits_the_first_value_of_a_split_point() {
        let (mut app, ctx, _) = rotate_at_angle();
        run_frame(&mut app, &ctx, typed("4<90\t"));
        assert_eq!(app.cmd.buffer, "4<90");
        assert!(app.cmd.first_active() && app.cmd.second_locked(), "Tab wrapped to the first box and locked the second");
        let back = egui::Key::Backspace;
        let m = egui::Modifiers::NONE;
        run_frame(&mut app, &ctx, vec![egui::Event::Key { key: back, physical_key: None, pressed: true, repeat: false, modifiers: m }]);
        assert_eq!(app.cmd.buffer, "<90", "Backspace edits the first value, not the angle");
        assert!(app.cmd.first_active() && app.cmd.second_locked(), "the first box and the second lock stay");
        run_frame(&mut app, &ctx, typed("5"));
        assert_eq!(app.cmd.buffer, "5<90", "typing replaces the first value and keeps the angle");
        assert!(app.cmd.first_active() && app.cmd.second_locked());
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

    /// A 10-long line from the origin, ROTATE of it at "Specify rotation angle" with the base
    /// point at the origin, Dynamic Input on and the pointer over the canvas.
    fn rotate_at_angle() -> (CadApp, egui::Context, egui::Pos2) {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        app.run("ucsicon", serde_json::json!({"on": false})).unwrap();
        app.cmdline("line 0,0 10,0");
        app.cmdline("");
        app.cmdline("rotate");
        app.cmdline("all");
        app.cmdline("");
        app.cmdline("0,0");
        run_frame(&mut app, &ctx, Vec::new());
        (app, ctx, center)
    }

    #[test]
    fn a_rotation_angle_prompt_shows_one_scalar_box() {
        // #3477: a non-distance numeric prompt shows one scalar box, and its typed value stays
        // at the cursor even with DYNPROMPT = 0.
        let (mut app, ctx, center) = rotate_at_angle();
        assert!(scalar_box(&app));
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_none(), "pointer boxes at the rotation angle prompt");
        app.session.settings.dynprompt = false;
        app.ui.show_command_line = false;
        assert!(scalar_box(&app), "DYNMODE on, DYNPROMPT off");
        let at = center + egui::vec2(130.0, -70.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        // Before anything is typed, the box shows the live angle from the base point.
        let c = app.canvas.cursor.expect("cursor over the canvas");
        let live = app.session.live_value(c).expect("ROTATE's live angle");
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
        assert!(text.lines().any(|l| l == live), "live angle {live:?} not in the scalar box:\n{text}");
        run_frame(&mut app, &ctx, typed("45"));
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
        assert!(text.lines().any(|l| l == "45"), "typed angle not in the cursor box:\n{text}");
        assert!(!text.lines().any(|l| matches!(l, "X" | "Y" | "<")), "pointer box labels:\n{text}");
        submit(&mut app);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        let b = line_end(&app).unwrap();
        assert!((b.angle().to_degrees() - 45.0).abs() < 1e-6, "{b:?}");
        assert!((b.len() - 10.0).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn tab_at_a_scalar_prompt_leaves_the_number_and_enter_uses_it() {
        let (mut app, ctx, _) = rotate_at_angle();
        run_frame(&mut app, &ctx, typed("3\t"));
        assert_eq!(app.cmd.buffer, "3");
        submit(&mut app);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        let b = line_end(&app).unwrap();
        assert!((b.angle().to_degrees() - 3.0).abs() < 1e-6, "{b:?}");
        assert!((b.len() - 10.0).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn a_split_point_entry_at_a_scalar_prompt_completes_from_the_base_point() {
        // The base is not the origin, so completing relative to it is not the same as absolute.
        for (text, want) in [("4<90", Vec2::new(100.0, 10.0)), ("3,4", Vec2::new(100.0, 0.0) + Vec2::new(0.6, 0.8) * 10.0)] {
            let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            app.session.settings.dynmode = true;
            app.cmdline("line 100,0 110,0");
            app.cmdline("");
            app.cmdline("rotate");
            app.cmdline("all");
            app.cmdline("");
            app.cmdline("100,0");
            assert!(scalar_box(&app));
            assert!(entry_frame(&app).is_some(), "{text}: split entries are still read in the point frame");
            app.cmd.buffer = text.into();
            submit(&mut app);
            assert!(app.session.running.is_none(), "{text}: {:?}", app.session.log);
            let b = line_end(&app).unwrap();
            assert!(b.dist(want) < 1e-6, "{text}: {b:?} vs {want:?}");
        }
    }

    #[test]
    fn other_non_distance_numeric_prompts_also_show_one_scalar_box() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        // TEXT's height prompt is POINT_OR_NUMBER with a base point, where a point is the same
        // number measured from it. (OFFSET's distance prompt is POINT_OR_NUMBER too, but a point
        // there is the first of two points: see the corner and first-point test above.)
        app.cmdline("text");
        app.cmdline("0,0");
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify height");
        assert!(scalar_box(&app));
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_none());
    }

    #[test]
    fn distance_and_plain_point_prompts_keep_their_existing_input() {
        // LINE's second point is a plain point prompt: pointer boxes and Tab's separator stay.
        let mut app = line_from_origin();
        assert!(!scalar_box(&app));
        assert!(dyn_frame(&app).is_some());
        type_in(&mut app, "40");
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "40<");

        // CIRCLE's radius prompt has .distance(): its own distance field, not a scalar box.
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        app.cmdline("circle");
        app.cmdline("0,0");
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify radius of circle");
        assert!(app.session.current_prompt().unwrap().distance);
        assert!(!scalar_box(&app));
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_some());
        app.cmdline("25");
        let radius = app.session.doc().unwrap().model.iter().find_map(|e| match &e.kind {
            EntityKind::Circle(c) => Some(c.radius),
            _ => None,
        });
        assert_eq!(radius, Some(25.0));
    }

    #[test]
    fn inserts_second_point_prompt_keeps_the_pointer_boxes_and_tab_separator() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
        app.session.settings.dynmode = true;
        app.run("line", serde_json::json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let handles: Vec<String> = app.session.doc().unwrap().model.iter().map(|e| e.handle.hex()).collect();
        app.run("block", serde_json::json!({"name": "B1", "base": [0, 0], "keep": "delete", "handles": handles})).unwrap();
        app.cmdline("insert");
        app.cmdline("B1");
        app.cmdline("scale");
        app.cmdline("3,4");
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify second point");
        assert!(!scalar_box(&app), "INSERT's second point asks for a point, not one scalar value");
        assert!(dyn_frame(&app).is_some());
        type_in(&mut app, "4");
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "4<");
        type_in(&mut app, "90");
        submit(&mut app);
        assert_eq!(app.session.current_prompt().map(|p| p.message), Some("Specify insertion point".to_owned()), "{:?}", app.session.log);
        app.cmdline("0,0");
        app.cmdline("0");
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
    }

    #[test]
    fn zoom_window_prompt_keeps_two_pointer_boxes_for_tab_entry() {
        let mut app = CadApp::new(cadcraft_engine::Session::new(), Default::default());
        app.session.settings.dynmode = true;
        app.cmdline("zoom");
        assert!(!scalar_box(&app), "ZOOM corner/scale prompt must keep two pointer boxes");
        assert!(dyn_frame(&app).is_some());
        type_in(&mut app, "3");
        tab(&mut app);
        assert_eq!(app.cmd.buffer, "3,");
        type_in(&mut app, "4");
        submit(&mut app);
        assert_eq!(app.session.current_prompt().map(|p| p.message), Some("Specify opposite corner".to_owned()), "{:?}", app.session.log);
        app.cmdline("10,10");
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
    }

    #[test]
    fn turning_dynamic_input_off_hides_the_scalar_box() {
        let (mut app, ctx, center) = rotate_at_angle();
        app.session.settings.dynmode = false;
        // Keep the command line hidden so only a box at the cursor could paint the typed value.
        app.ui.show_command_line = false;
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
        run_frame(&mut app, &ctx, typed("45"));
        assert!(!scalar_box(&app));
        assert!(dyn_frame(&app).is_none());
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, center);
        assert!(!text.lines().any(|l| l == "45"), "scalar box shown with DYNMODE off:\n{text}");
        assert!(!text.lines().any(|l| matches!(l, "X" | "Y" | "<")), "pointer boxes with DYNMODE off:\n{text}");
    }

    #[test]
    fn scalar_box_reads_negative_and_decimal_numbers() {
        for (text, want_deg) in [("-45", -45.0_f64), ("-0.5", -0.5), (".25", 0.25)] {
            let (mut app, ctx, center) = rotate_at_angle();
            app.session.settings.dynprompt = false;
            app.ui.show_command_line = false;
            let at = center + egui::vec2(130.0, -70.0);
            run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
            run_frame(&mut app, &ctx, typed(text));
            let painted = crate::canvas::tests::painted_text(&mut app, &ctx, at);
            assert!(painted.lines().any(|l| l == text), "{text} not shown in scalar box:\n{painted}");
            submit(&mut app);
            assert!(app.session.running.is_none(), "{text}: {:?}", app.session.log);
            let b = line_end(&app).unwrap();
            let want = Vec2::from_angle(want_deg.to_radians()) * 10.0;
            assert!(b.dist(want) < 1e-6, "{text}: {b:?} vs {want:?}");
        }
    }

    #[test]
    fn scalar_prompt_keywords_still_submit_and_tab_keeps_them() {
        // R = Reference: Tab leaves it as typed, Enter takes the option.
        let (mut app, ctx, _) = rotate_at_angle();
        run_frame(&mut app, &ctx, typed("R\t"));
        assert_eq!(app.cmd.buffer, "R");
        submit(&mut app);
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify the reference angle");
        // The reference angle takes a typed angle or two points: pointer boxes, so Tab types
        // the separator rather than leaving `34`.
        assert!(!scalar_box(&app), "the reference angle prompt is not a scalar prompt");
        assert!(dyn_frame(&app).is_some());
        run_frame(&mut app, &ctx, typed("3\t4"));
        assert_eq!(app.cmd.buffer, "3,4");

        // C = Copy: the option runs and the angle prompt stays.
        let (mut app, ctx, _) = rotate_at_angle();
        run_frame(&mut app, &ctx, typed("C"));
        assert_eq!(app.cmd.buffer, "C");
        submit(&mut app);
        assert_eq!(app.session.current_prompt().unwrap().message, "Specify rotation angle");
        app.cmd.buffer = "30".into();
        submit(&mut app);
        assert!(app.session.running.is_none(), "{:?}", app.session.log);
        let lines = app.session.doc().unwrap().model.iter().filter(|e| matches!(e.kind, EntityKind::Line(_))).count();
        assert_eq!(lines, 2, "Copy left the original and rotated a copy");
    }

    #[test]
    fn tab_at_a_scalar_prompt_never_types_a_separator() {
        let (mut app, ctx, _) = rotate_at_angle();
        for _ in 0..3 {
            run_frame(&mut app, &ctx, typed("\t"));
        }
        assert_eq!(app.cmd.buffer, "");
        run_frame(&mut app, &ctx, typed("45"));
        for _ in 0..3 {
            run_frame(&mut app, &ctx, typed("\t"));
        }
        assert_eq!(app.cmd.buffer, "45");
    }

    #[test]
    fn the_rotation_grip_angle_box_is_unchanged() {
        // The dynamic block's rotation grip marks its prompt angle and shows the command's live
        // angle in one box, as before the generic scalar box.
        let src = include_str!("../../io/tests/data/dynblock_symbol.txt").replace("\r\n", "\n");
        let dxf = src
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| {
                let (code, value) = l.split_once(' ').unwrap_or((l, ""));
                format!("{code}\n{value}\n")
            })
            .collect::<String>();
        let d = cadcraft_io::read_dxf(dxf.as_bytes()).unwrap();
        let mut session = cadcraft_engine::Session::empty();
        session.open_drawing(d, "symbol", None);
        let made = session.execute("insert", &serde_json::json!({"name": "Symbol", "at": [100, 100]})).unwrap();
        let h = cadcraft_doc::Handle::parse_hex(made["handle"].as_str().unwrap()).unwrap();
        let mut app = CadApp::new(session, crate::Services::default());
        app.run("ucsicon", serde_json::json!({"on": false})).unwrap();
        app.session.settings.dynmode = true;
        app.session.settings.dynprompt = false;
        app.ui.show_command_line = false;
        app.session.start_dyn_grip(h, 15, cadcraft_engine::doc::dynblock::GripPart::End).unwrap();
        let ctx = egui::Context::default();
        crate::framework::install_headless(&ctx);
        run_frame(&mut app, &ctx, Vec::new());
        let center = app.canvas.rect.map_or(egui::pos2(700.0, 450.0), |r| r.center());
        let at = center + egui::vec2(100.0, -50.0);
        run_frame(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        assert!(app.session.current_prompt().is_some_and(|p| p.angle), "{:?}", app.session.current_prompt());
        assert!(scalar_box(&app));
        assert!(!factor_box(&app));
        assert!(dyn_frame(&app).is_none());
        let c = app.canvas.cursor.expect("cursor over the canvas");
        let live = app.session.live_value(c).expect("the rotation grip's live angle");
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
        assert!(text.lines().any(|l| l == live), "live angle {live:?} not in the angle box:\n{text}");
        run_frame(&mut app, &ctx, typed("45"));
        let text = crate::canvas::tests::painted_text(&mut app, &ctx, at);
        assert!(text.lines().any(|l| l == "45"), "typed angle not in the angle box:\n{text}");
        assert!(!text.lines().any(|l| matches!(l, "X" | "Y" | "<")), "pointer box labels:\n{text}");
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
        assert!(scalar_box(&app));
        assert!(dyn_frame(&app).is_none(), "pointer boxes at the rotation angle prompt");
        app.session.cancel();
        app.session.set_selection(Vec::new());
        // LINE's second point is a point prompt: the pointer boxes stay.
        app.cmdline("line");
        app.cmdline("0,0");
        assert!(!factor_box(&app));
        assert!(!scalar_box(&app));
        assert!(dyn_frame(&app).is_some_and(|f| f.base.is_some()));
        app.session.cancel();
        app.session.set_selection(Vec::new());
        // SCALE's base point prompt is a point prompt; its factor prompt is a scalar box.
        app.cmdline("scale");
        app.cmdline("all");
        app.cmdline("");
        assert!(!factor_box(&app));
        assert!(!scalar_box(&app));
        assert!(dyn_frame(&app).is_some());
        app.cmdline("0,0");
        assert!(factor_box(&app));
        assert!(scalar_box(&app));
        assert!(dyn_frame(&app).is_none());
        // Dynamic Input off: no box at all.
        app.session.settings.dynmode = false;
        assert!(!factor_box(&app));
        assert!(!scalar_box(&app));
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
