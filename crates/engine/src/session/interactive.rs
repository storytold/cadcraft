use crate::DisplayOnly;

use super::{
    Arc, Bounds2, Drag, Drawing, EngineError, Entity, Handle, Input, Origin, PendingWindow, Prompt, Result, Running, Session, Snapshot, Step, Value,
    Vec2, Vec3, assoc, cmd, find_command, guard, pointmod, select, snap, sysvars,
};

/// What a typed command-line name resolves to, by [`Session::start`]'s lookups.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CommandName {
    /// A registered command, by its resolved id.
    Command(String),
    /// A command defined in LISP (`(defun c:NAME …)`), by its lower-case name.
    Lisp(String),
    /// A bare system-variable name (ORTHOMODE, GRIDMODE…), which acts as SETVAR on it.
    Sysvar(String),
}

impl Session {
    // ---------------- interactive commands ----------------

    /// The id of the registered command `name` resolves to: the command-line prefixes (`_`, `.`,
    /// `-`) and aliases are resolved, and a form with an id of its own (`-ATTEDIT`) is not the
    /// command it prefixes. `None` when no registered command has those keys.
    fn command_id(&self, name: &str) -> Option<String> {
        let lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        let dashed = cmd::resolve_alias(&name.trim_start_matches(['_', '.']).to_ascii_lowercase());
        let id = if find_command(&dashed).is_some() { dashed } else { cmd::resolve_alias(&lower) };
        find_command(&id).is_some().then_some(id)
    }

    /// Whether `name`, exactly as typed, is already a registered command, alias or LISP command,
    /// before its Greek keys are read as Latin ones: a Greek alias, or a Greek `defun`, is its own
    /// name and stays it.
    fn names_a_command_directly(&self, name: &str) -> bool {
        let lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        self.command_id(name).is_some() || self.lisp_command(&lower).is_some()
    }

    /// The command, LISP command or system variable a name typed at the command line resolves to,
    /// and whether a leading `'` asked for a transparent run. These are exactly the lookups
    /// [`Session::start`] makes, so the routine-input guard asks what the start would do.
    fn resolve_command_name(&self, name: &str) -> Option<(CommandName, bool)> {
        let name = name.trim();
        let transparent = name.starts_with('\'');
        let name = name.strip_prefix('\'').unwrap_or(name);
        // A name typed with the Greek keyboard layout active (ΛΙΝΕ for LINE) is the Latin name's
        // keys, unless it is a command, alias or LISP function of its own, in any case or accent.
        let latin = crate::keyboard::latin_keys(name)
            .filter(|_| !self.names_a_command_directly(name))
            .map(|latin| self.greek_command_name(name).unwrap_or(latin));
        let name = latin.as_deref().unwrap_or(name);
        if let Some(id) = self.command_id(name) {
            return Some((CommandName::Command(id), transparent));
        }
        let lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        if !transparent && self.lisp_command(&lower).is_some() {
            return Some((CommandName::Lisp(lower), transparent));
        }
        // A bare system variable name (ORTHOMODE, GRIDMODE…) acts as SETVAR on that variable.
        let var = lower.to_ascii_uppercase();
        if !name.starts_with(['_', '.', '-']) && sysvars::get(self, &var).is_some() {
            return Some((CommandName::Sysvar(var), transparent));
        }
        None
    }

    /// Whether `name` is a registered command whose line must not answer the prompt the routine
    /// owns ([`Session::lisp_owns_typed_command`]): a drawing command's undo step would join the
    /// routine's, U, UNDO, REDO, a viewport's stored view or a block save would change the drawing
    /// with no step of their own, and ZOOM would take a mode such as Previous from the line. Uses
    /// [`Session::resolve_command_name`], so a Greek command spelling, a Greek alias or a
    /// prefixed form is the command [`Session::start`] would run.
    pub(crate) fn names_a_drawing_command(&self, name: &str) -> bool {
        self.typed_command_spec(name).is_some_and(|(spec, quoted)| {
            // A quoted non-transparent command replaces a paused command through start_from.
            // Its arguments go to the replacement after the cancellation checks.
            let replaces_paused = quoted && !spec.transparent && self.lisp_paused_in_command();
            self.lisp_owns_typed_command(spec) && !replaces_paused
        })
    }

    /// Whether `name` is a registered command that may start at a clean keyword wait as the
    /// person's own step ([`Session::lisp_takes_its_own_step`]): the command line starts it with
    /// the rest of the line as its input instead of answering the routine's prompt.
    pub(crate) fn names_a_keyword_wait_command(&self, name: &str) -> bool {
        self.typed_command_spec(name).is_some_and(|(spec, _)| self.lisp_takes_its_own_step(spec))
    }

    /// Whether `name` is a quoted transparent command that runs inside the command paused now.
    pub(crate) fn names_transparent_command(&self, name: &str) -> bool {
        let Some((CommandName::Command(id), true)) = self.resolve_command_name(name.trim()) else { return false };
        find_command(&id).is_some_and(|spec| spec.transparent) && self.running.is_some()
    }

    /// The registered command a name typed at the command line starts, and whether it was quoted
    /// for a transparent run: a bare system variable name starts SETVAR on it, as
    /// [`Session::start`] runs it. A LISP command is none.
    fn typed_command_spec(&self, name: &str) -> Option<(&'static cmd::CommandSpec, bool)> {
        match self.resolve_command_name(name)? {
            (CommandName::Command(id), quoted) => find_command(&id).map(|spec| (spec, quoted)),
            (CommandName::Sysvar(_), quoted) => find_command("setvar").map(|spec| (spec, quoted)),
            (CommandName::Lisp(_), _) => None,
        }
    }

    /// The alias or LISP command that is the Greek word `name` in another case or accent (λινε for
    /// c:ΛΙΝΕ): those lookups fold ASCII only.
    fn greek_command_name(&self, name: &str) -> Option<String> {
        let bare = name.trim_start_matches(['_', '.', '-']);
        let same = crate::keyboard::same_greek_word_as(bare)?;
        let lisp = || self.lisp_commands().into_iter().find(|c| same(c) && self.lisp_command(c).is_some());
        cmd::file::greek_alias(bare).or_else(lisp)
    }

    /// Whether the Greek word `name` is a command of its own, which [`Session::start`] runs instead
    /// of the Latin name its keys type.
    pub fn greek_word_is_a_command(&self, name: &str) -> bool {
        self.names_a_command_directly(name) || self.greek_command_name(name).is_some()
    }

    /// The existing block that is the Greek word `word`: as spelled, else in another case or accent
    /// (μ for Μ).
    pub(crate) fn greek_block_name(&self, word: &str) -> Option<String> {
        let same = crate::keyboard::same_greek_word_as(word)?;
        let blocks = &self.doc().ok()?.blocks;
        blocks.keys().find(|k| *k == word).or_else(|| blocks.keys().find(|k| same(k))).cloned()
    }

    /// Give an interactive drawing edit outside the command registry the same ownership checks
    /// as any command that edits the drawing. A real pause can be cancelled by the person, but a
    /// handler that takes over can still own the drawing after cancellation.
    pub(crate) fn prepare_interactive_edit(&mut self, id: &str) -> Result<()> {
        self.lisp_settle_answer();
        if self.lisp_owns_drawing() && !self.lisp_paused_in_command() {
            return Err(EngineError::Busy(id.into()));
        }
        if self.running.is_some() {
            self.cancel();
        }
        if self.lisp_owns_drawing() {
            return Err(EngineError::Busy(id.into()));
        }
        Ok(())
    }

    /// The existing block `word` names, where its keys would be read as something else: a Greek
    /// word ([`Session::greek_block_name`]), or a word with the Turkish İ or ı, as spelled or in
    /// another ASCII case (PREVİOUS is that block, not Previous).
    pub(super) fn layout_block_name(&self, word: &str) -> Option<String> {
        self.greek_block_name(word).or_else(|| {
            if !crate::keyboard::has_turkish_i(word) {
                return None;
            }
            let blocks = &self.doc().ok()?.blocks;
            blocks.keys().find(|k| *k == word).or_else(|| blocks.keys().find(|k| k.eq_ignore_ascii_case(word))).cloned()
        })
    }

    /// Launch a non-nested interactive state machine through the standard command-start checks
    /// (`enabled`, `refused_in_editor`, `commands_started`, `last_command`, `Guarded`, `feed`).
    /// As in [`Session::start`], the value of an expression the frames are working out answers
    /// its prompt before the command it was typed in is cancelled for this one.
    pub(crate) fn launch_interactive(
        &mut self,
        id: &str,
        enabled: fn(&Session) -> std::result::Result<(), String>,
        machine: Box<dyn crate::Interactive>,
    ) -> Result<()> {
        self.prepare_interactive_edit(id)?;
        self.last_polar = None;
        self.pick_hint = None;
        self.commands_started = self.commands_started.wrapping_add(1);
        self.command_origin = if self.in_script || self.program_input { Origin::Program } else { Origin::Person };
        self.command_routine = if self.program_input { self.lisp_routine() } else { None };
        enabled(self).map_err(|m| EngineError::Disabled(id.into(), m))?;
        if let Some(why) = cmd::blocks::bedit::refused_in_editor(self, id) {
            return Err(EngineError::Disabled(id.into(), why));
        }
        self.last_command = Some(id.to_string());
        self.echo(format!("Command: {}", id.to_ascii_uppercase()));
        let guarded = guard::Guarded::wrap(machine);
        let st = self.state()?;
        let (before, selection_before) = (st.doc.clone(), st.selection.clone());
        self.running = Some(Running { id: id.to_string(), machine: guarded, before, selection_before, own_step: false });
        self.pending_window = None;
        self.point_mods.clear();
        self.feed(None)?;
        Ok(())
    }

    /// Who started the command running now ([`Origin`]): fixed when it started, so a scripted or
    /// LISP-started command keeps its origin while it prompts.
    pub fn command_origin(&self) -> Origin {
        self.command_origin
    }

    /// Whether the routine running now started the command running now with its own input
    /// ([`Session::lisp_program_input`]), not a script's line, a person or an earlier routine.
    pub(crate) fn command_started_by_routine(&self) -> bool {
        self.command_routine.is_some() && self.command_routine == self.lisp_routine()
    }

    /// Whether the input now arriving is the person's own, not a script, LISP routine or
    /// JSON/MCP call. Source only: it does not read Shift.
    pub fn person_input(&self) -> bool {
        self.command_origin == Origin::Person && !self.in_script && !self.program_input
    }

    /// Whether an AutoLISP routine is feeding the command line now: the `(command …)` call it makes,
    /// or the token it types into a command that is already running. A script's own lines are the
    /// program's input too ([`Session::start`] records [`Origin::Program`] for them), so this tells a
    /// routine's call from a script's line, and a routine's call inside a script is this, not the
    /// script's.
    pub fn lisp_program_input(&self) -> bool {
        self.program_input
    }

    /// Start a command by name or alias as if typed at the command line. A script's commands are
    /// the program's ([`Origin::Program`]), as those of [`Session::start_programmatic`] are, and so
    /// is a command started by a token a LISP routine feeds through [`Session::typed`]: `(command
    /// "LINE" "0,0" "'-INSERT" …)` replaces LINE with an INSERT the routine started.
    pub fn start(&mut self, name: &str) -> Result<()> {
        let origin = if self.in_script || self.program_input { Origin::Program } else { Origin::Person };
        self.start_from(name, origin)
    }

    /// Start a command as a program does: an AutoLISP `(command …)` cannot answer a dialog, so
    /// none opens for what it starts, even after the routine ends.
    pub fn start_programmatic(&mut self, name: &str) -> Result<()> {
        self.start_from(name, Origin::Program)
    }

    /// [`Session::start`] with the command's origin recorded for its whole life.
    fn start_from(&mut self, name: &str, origin: Origin) -> Result<()> {
        self.lisp_settle_answer();
        self.last_polar = None;
        self.pick_hint = None;
        let typed = name.trim();
        let unknown = typed.strip_prefix('\'').unwrap_or(typed).to_string();
        let Some((resolved, transparent)) = self.resolve_command_name(typed) else {
            return Err(EngineError::UnknownCommand(unknown));
        };
        let id = match resolved {
            CommandName::Command(id) => id,
            // A command defined in LISP: (defun c:NAME …).
            CommandName::Lisp(lower) => {
                let Some(f) = self.lisp_command(&lower) else { return Err(EngineError::UnknownCommand(unknown)) };
                self.commands_started = self.commands_started.wrapping_add(1);
                if self.running.is_some() {
                    self.cancel();
                }
                self.last_command = Some(lower.clone());
                self.echo(format!("Command: {}", lower.to_ascii_uppercase()));
                return self.lisp_run_command(&lower, f);
            }
            CommandName::Sysvar(var) => {
                self.start_from(if transparent { "'setvar" } else { "setvar" }, origin)?;
                return self.input(Input::Text(var));
            }
        };
        // `resolve_command_name` found this id, so its spec is here; a start never panics on a
        // name that stopped resolving between the two reads.
        let Some(spec) = find_command(&id) else { return Err(EngineError::UnknownCommand(unknown)) };
        if let Some(why) = crate::file_access::commands::refusal(spec.id) {
            return Err(EngineError::Disabled(spec.id.into(), why));
        }
        if transparent && spec.transparent && self.running.is_some() {
            // Transparent commands (zoom, pan…) run without cancelling the active one.
            if spec.interactive.is_none() {
                self.echo(format!(">>{}", spec.label));
                return self.execute(spec.id, &Value::Null).map(|_| ());
            }
            if self.suspended.is_some() {
                self.echo("A transparent command is already in progress.");
                return Ok(());
            }
        }
        let nested = transparent && spec.transparent && self.running.is_some() && spec.interactive.is_some();
        // Ctrl+Z / U / UNDO while a command's prompt offers its own Undo keyword (LINE, PLINE…)
        // takes back the last segment and keeps the command running, as the keyword does.
        if !nested && matches!(spec.id, "u" | "undo") && self.current_prompt().is_some_and(|p| p.keywords.iter().any(|k| k == "Undo")) {
            self.echo(format!("Command: {}", spec.id.to_ascii_uppercase()));
            return self.input(Input::Keyword("Undo".into()));
        }
        // A command from outside a routine must not start while the routine owns the drawing: its
        // undo step would join the routine's, it could take back what the routine holds, and its
        // prompts could take the routine's input. The exceptions are a person replacing the command
        // the routine paused in (an actual `Need::Pause` with that command running): that start
        // cancels the command and records its own origin as before, and a person's own undoable
        // command at a clean keyword wait ([`Session::lisp_takes_its_own_step`]), which takes the
        // input with the routine's prompt set aside and records its own step. A command whose own
        // input decides its effect (ZOOM's mode) is judged by what it would change as it is asked
        // ([`Session::lisp_owns_change`]); the command line refuses the line that would answer its
        // prompt instead ([`Session::names_a_drawing_command`]). Scripts sequence their lines
        // around the routine themselves. This is checked before the previous command is cancelled,
        // the origin is recorded or the command count changes.
        let replacing_paused = !nested && self.lisp_paused_in_command();
        let own_step = self.lisp_takes_its_own_step(spec);
        let blocked = |s: &Self| {
            s.lisp_owns_change(spec, &Value::Null)
                || (!nested && spec.interactive.is_some() && s.lisp_owns_drawing() && (s.lisp_holds_prompt() || s.lisp_prompt().is_some()))
        };
        if blocked(self) && !own_step && !replacing_paused {
            return Err(EngineError::Busy(spec.id.into()));
        }
        if !nested {
            // The command this one replaces is cancelled first: its cancellation can run a paused
            // LISP routine's `*error*` handler, and a handler that starts a command records that
            // command's Program origin. Origin and number go in after it, so they describe this
            // start and the factory below still sees the origin this command was started with.
            if self.running.is_some() {
                self.cancel();
            }
            // The handler can leave the routine owning the drawing: a handler that yields has
            // frame work left, and one that calls a `get…` function waits for input. Starting this
            // command then would join the routine's undo step, take back what it holds or take its
            // input, so refuse it before recording the start or its origin. A handler that ends,
            // as ordinary ones do, leaves `lisp_running` false and the replacement proceeds. A
            // clean keyword wait only the handler reaches now is not a place to take the input:
            // the start was decided before the cancel.
            if blocked(self) && !own_step {
                return Err(EngineError::Busy(spec.id.into()));
            }
            self.commands_started = self.commands_started.wrapping_add(1);
            self.command_origin = origin;
            self.command_routine = if self.program_input { self.lisp_routine() } else { None };
        }
        (spec.enabled)(self).map_err(|m| EngineError::Disabled(spec.id.into(), m))?;
        if let Some(why) = cmd::blocks::bedit::refused_in_editor(self, spec.id) {
            return Err(EngineError::Disabled(spec.id.into(), why));
        }
        if nested {
            // The outer command stays the one Enter repeats.
            self.echo(format!(">>{}", spec.id.to_ascii_uppercase()));
        } else {
            self.last_command = Some(spec.id.to_string());
            self.echo(format!("Command: {}", spec.id.to_ascii_uppercase()));
        }
        match spec.interactive {
            Some(factory) => {
                let st = self.state()?;
                let before = st.doc.clone();
                let selection_before = st.selection.clone();
                // A person's own command at a clean keyword wait takes the input: the routine's
                // prompt waits untouched until this command ends ([`Self::finish`]).
                if own_step {
                    self.lisp_hold_prompt();
                }
                let machine = match guard::Guarded::create(spec.id, factory, self) {
                    Ok(m) => m,
                    Err(e) => {
                        if own_step {
                            self.lisp_release_prompt();
                        }
                        return Err(e);
                    }
                };
                if nested {
                    self.suspended = self.running.take();
                }
                self.running = Some(Running { id: spec.id.to_string(), machine, before, selection_before, own_step });
                self.pending_window = None;
                // Some commands complete immediately (e.g. ERASE with a pickfirst selection).
                self.feed(None)?;
                Ok(())
            }
            None => {
                let r = self.execute(spec.id, &Value::Null)?;
                if let Some(s) = r.as_str() {
                    self.echo(s.to_string());
                } else if !r.is_null()
                    && let Some(msg) = r.get("message").and_then(Value::as_str)
                {
                    for l in msg.lines() {
                        self.echo(l.to_string());
                    }
                }
                Ok(())
            }
        }
    }

    /// Feed an object-snap pick, retaining its viewport origin for measurements. Point modifiers
    /// that combine or constrain coordinates produce ordinary drawing-space points.
    pub fn input_snapped(&mut self, hit: snap::SnapHit) -> Result<()> {
        // The value of an expression the frames are working out comes before this pick, and is a
        // typed one: it answers its prompt before the pick's origin is in place.
        self.lisp_settle_answer();
        let source = hit.viewport.filter(|_| self.point_mods.iter().all(|f| matches!(f, pointmod::Frame::Snap { mode } if *mode != 0)));
        let previous = std::mem::replace(&mut self.picked_viewport, source);
        // An object snap gives the Z of what it snapped to, as in AutoCAD: a survey point's
        // level, a contour's elevation (OSNAPZ 1 uses the current elevation instead). A point
        // picked through a layout viewport stays at z = 0.
        self.point_z = if hit.viewport.is_none() && hit.mode != 0 { self.snap_z(&hit) } else { 0.0 };
        let result = self.input(hit.input());
        self.point_z = 0.0;
        self.picked_viewport = previous;
        result
    }

    /// The Z an object snap gives a point: the Z of the object it snapped to at that point (of
    /// the object found there, [`cmd::inquiry::z_at`], when the snap doesn't say), or ELEVATION
    /// with OSNAPZ on.
    pub(crate) fn snap_z(&self, hit: &snap::SnapHit) -> f64 {
        let elevation = self.doc().map(|d| d.header.f64("ELEVATION", 0.0)).unwrap_or(0.0);
        let on_source = || {
            let d = self.doc().ok()?;
            let src = hit.source?;
            let z = match src.leaf {
                // An object inside a block reference: its Z where the snap lies, placed by the reference.
                Some(l) => {
                    let e = d.blocks.values().find_map(|b| b.entities.get(l.handle))?;
                    cmd::inquiry::entity_z(e, l.to_block.apply(hit.point)).map(|z| l.z0 + l.zs * z)
                }
                None => cmd::inquiry::entity_z(d.entity(src.handle)?, hit.point),
            };
            z.filter(|z| z.is_finite())
        };
        let z = if self.settings.osnapz { elevation } else { on_source().unwrap_or_else(|| cmd::inquiry::z_at(self, hit.point)) };
        if z.is_finite() { z } else { 0.0 }
    }

    /// Make `p` LASTPOINT with Z 0, as a typed `x,y` at a prompt does: for a command that accepts
    /// a point without it being fed in (a default taken with Enter).
    pub fn set_last_point(&mut self, p: Vec2) {
        self.last_point = p;
        self.last_point_z = (p, 0.0);
    }

    /// LASTPOINT with its Z (z = 0 unless the last point was typed with one, or relative to one).
    pub fn last_point3(&self) -> Vec3 {
        let (p, z) = self.last_point_z;
        self.last_point.to3(if p == self.last_point { z } else { 0.0 })
    }

    /// The Z of the point a command is being given ([`Input::Point`] carries only X and Y): the
    /// third number of a typed `x,y,z` or `@dx,dy,dz` (relative forms add to LASTPOINT's Z), 0
    /// for a picked point. Commands that build 3D geometry (3DPOLY) read it with the point.
    pub fn point_z(&self) -> f64 {
        self.point_z
    }

    /// Give an input to the running command. With no command running, `Enter` repeats the last
    /// command (as in AutoCAD) and points do nothing. A LISP routine waiting in a `get…`
    /// function takes the input instead; one paused in `command` carries on after it.
    pub fn input(&mut self, input: Input) -> Result<()> {
        let typed = self.point_typed.take();
        self.lisp_settle_answer();
        self.inputs = self.inputs.wrapping_add(1);
        if self.lisp_input(input.clone()) {
            return Ok(());
        }
        // A routine that gave the interface a frame in the middle of `command` (a slow argument)
        // has the command it started running, and feeds it itself: a click or a typed token made
        // meanwhile is not one of its inputs. Esc is, and stops the routine.
        if self.lisp_busy() && self.running.is_some() && self.command_started_by_routine() && input != Input::Cancel {
            return Ok(());
        }
        // How a typed point was typed travels with it to the command that gets it, and no further:
        // not to a routine resumed afterwards, nor to a point a modifier builds from it.
        self.feed_typed = typed;
        let r = self.input_to_command(input);
        self.feed_typed = None;
        self.lisp_after_command_input();
        r
    }

    fn input_to_command(&mut self, input: Input) -> Result<()> {
        if self.running.is_none() {
            if input == Input::Enter
                && let Some(last) = self.last_command.clone()
            {
                // Why: `pastetable` has no standalone `interactive` factory because its TSV
                // payload comes from the clipboard; repeat it with the last pasted payload.
                if last == "pastetable"
                    && let Some((tsv, th)) = self.last_paste_table.clone()
                {
                    return self.start_paste_table(&tsv, th);
                }
                if last == "pasteimage"
                    && let Some(png) = self.last_paste_image.clone()
                {
                    return self.start_paste_image(&png);
                }
                return self.start(&last);
            }
            return Ok(());
        }
        if !self.point_mods.is_empty() {
            self.feed_typed = None;
            return self.modifier_input(input);
        }
        // A deferred snap is only meaningful where the prompt resolves it; elsewhere it is the
        // point it was picked at.
        let input = match input {
            Input::Deferred(d) if !self.current_prompt().is_some_and(|p| p.deferred) => Input::Point(d.at),
            other => other,
        };
        // Generic selection handling during "Select objects:" prompts.
        let input = self.preprocess_selection(input)?;
        match input {
            Some(i) => {
                // SIngle: the first selection that finds objects also ends the prompt.
                let single = self.select_single && matches!(&i, Input::Pick(hs) if !hs.is_empty());
                self.feed(Some(i))?;
                if single {
                    self.select_single = false;
                    if self.current_prompt().is_some_and(|p| p.accept.select) {
                        self.feed(Some(Input::Enter))?;
                    }
                }
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Words the native selection prompt processes as input, even if a word is also a command alias.
    pub(crate) fn selection_word_takes_input(text: &str, allow_keyword: bool) -> bool {
        let text = text.strip_prefix('_').unwrap_or(text);
        let word = crate::keyboard::latin_keys(text).unwrap_or_else(|| text.to_ascii_lowercase());
        select::SelectMode::from_keyword(&word).is_some()
            || matches!(word.as_str(), "all" | "l" | "last" | "p" | "previous" | "si" | "single" | "au" | "auto" | "m" | "multiple")
            || (allow_keyword && matches!(word.as_str(), "u" | "undo"))
    }

    fn preprocess_selection(&mut self, input: Input) -> Result<Option<Input>> {
        // The command's own prompt: a typed selection mode only applies at its "Select objects".
        let Some(prompt) = self.running.as_ref().map(|r| r.machine.prompt(self)) else { return Ok(Some(input)) };
        if !prompt.accept.select {
            return Ok(Some(input));
        }
        // ERASE and EXPLODE take proxies too (see `select::ProxyPicking`). Set before a typed selection
        // mode (`W`, `C`, `F`, ...) collects its points, which reach `select_mode_input` below.
        let _proxies = select::ProxyPicking::allow(self.running.as_ref().is_some_and(|r| matches!(r.id.as_str(), "erase" | "explode")));
        if self.select_mode.is_some() {
            return self.select_mode_input(input);
        }
        // `_L`, `_ALL`, `_W`: the English name of a selection keyword, as scripts write it.
        let input = match input {
            Input::Text(t) => Input::Text(t.trim().strip_prefix('_').map(str::to_string).unwrap_or(t)),
            other => other,
        };
        // A selection word typed with the Greek keyboard layout active (ΑΛΛ for ALL) is looked up as its
        // Latin keys. Only the lookup is: text that is no selection word (a block name at BEDIT's prompt,
        // which also takes a selection) reaches the command as typed. The name of an existing block at
        // a prompt that takes a name reaches it as stored, in whatever case it was typed: a block
        // called Μ is that block there, not Multiple. So does one whose name has the Turkish İ or ı,
        // which also read as Latin keys: PREVİOUS is that block, not Previous.
        let block = match &input {
            Input::Text(t) if prompt.accept.text => self.layout_block_name(t.trim()),
            _ => None,
        };
        let is_block = block.is_some();
        let input = block.map_or(input, Input::Text);
        let word = match &input {
            Input::Text(t) => Some(crate::keyboard::latin_keys(t.trim()).filter(|_| !is_block).unwrap_or_else(|| t.clone())),
            Input::Keyword(k) => Some(k.clone()),
            _ => None,
        };
        if let Some(w) = &word
            && let Some(m) = select::SelectMode::from_keyword(w)
        {
            self.pending_window = None;
            self.select_mode = Some(m);
            return Ok(None);
        }
        if let Some(w) = &word
            && !prompt.keywords.iter().any(|k| k.eq_ignore_ascii_case(w.trim()))
        {
            match w.trim().to_ascii_lowercase().as_str() {
                "si" | "single" => {
                    self.select_single = true;
                    return Ok(None);
                }
                // AUto (a pick, or a window where nothing is picked) is how points always select;
                // Multiple picks the same way until Enter.
                "au" | "auto" | "m" | "multiple" => return Ok(None),
                _ => {}
            }
        }
        let space = self.space();

        match input {
            Input::Point(p) => {
                let ap = self.pixel_size() * self.settings.pickbox.max(1.0) * 1.5;
                if let Some(pw) = self.pending_window.take() {
                    let crossing = self.window_is_crossing(pw.corner, p);
                    let hs = select::select_window_in(self.doc()?, &space, self.viewport_frozen(), Bounds2::new(pw.corner, p), crossing);
                    return Ok(Some(Input::Pick(cmd::groups::expand(self, hs))));
                }
                match select::pick_in(self.doc()?, &space, self.viewport_frozen(), p, ap) {
                    Some(h) => Ok(Some(Input::Pick(cmd::groups::expand(self, vec![h])))),
                    None => {
                        self.pending_window = Some(PendingWindow { corner: p, during_command: true });
                        Ok(None)
                    }
                }
            }
            Input::Text(_) | Input::Keyword(_) => {
                let tl = word.as_deref().unwrap_or_default().trim().to_ascii_lowercase();
                let d = self.doc()?;
                let store = d.space(&space);
                let frozen = self.viewport_frozen();
                let picked = match tl.as_str() {
                    "all" => store.map(|s| s.iter().filter(|e| select::selectable(d, &space, e, frozen)).map(|e| e.handle).collect()),
                    "l" | "last" => store.and_then(|s| select::last_in(s, &space, frozen)).map(|h| vec![h]),
                    "p" | "previous" => {
                        let st = self.state()?;
                        Some(st.drawn_in_viewport(&st.previous_selection))
                    }
                    _ => None,
                };
                match picked {
                    Some(hs) => Ok(Some(Input::Pick(cmd::groups::expand(self, hs)))),
                    None => Ok(Some(input)),
                }
            }
            Input::Cancel => {
                self.pending_window = None;
                Ok(Some(Input::Cancel))
            }
            other => Ok(Some(other)),
        }
    }

    /// Input while a typed selection mode (W, C, F, WP, CP) collects its points: the selected
    /// objects go to the command as a pick once the mode is complete.
    fn select_mode_input(&mut self, input: Input) -> Result<Option<Input>> {
        let Some(mut mode) = self.select_mode.take() else { return Ok(Some(input)) };
        if mode.kind == select::SelectKind::Group {
            let space = self.space();
            return match input {
                Input::Text(name) | Input::Keyword(name) => match select::select_group_in(self.doc()?, &space, self.viewport_frozen(), &name) {
                    Some(hs) => Ok(Some(Input::Pick(hs))),
                    None => {
                        self.echo(format!("No group named \"{}\".", name.trim()));
                        Ok(None)
                    }
                },
                // Enter or Esc leaves the group name prompt.
                Input::Cancel => Ok(Some(input)),
                Input::Enter => Ok(None),
                _ => {
                    self.echo("Invalid group name.");
                    self.select_mode = Some(mode);
                    Ok(None)
                }
            };
        }
        match input {
            Input::Point(p) => {
                if mode.push(p) {
                    return Ok(mode.select_in(self.doc()?, &self.space(), self.viewport_frozen()).map(Input::Pick));
                }
            }
            Input::Keyword(k) if k == "Undo" => {
                mode.pts.pop();
            }
            // Enter ends a fence or polygon; with too few points the mode is dropped.
            Input::Enter => return Ok(mode.select_in(self.doc()?, &self.space(), self.viewport_frozen()).map(Input::Pick)),
            Input::Cancel | Input::Pick(_) => return Ok(Some(input)),
            _ => self.echo("Invalid point."),
        }
        self.select_mode = Some(mode);
        Ok(None)
    }

    pub(crate) fn feed(&mut self, input: Option<Input>) -> Result<()> {
        let base = if matches!(input, Some(Input::Point(_))) { self.current_prompt().and_then(|p| p.base) } else { None };
        let Some(mut run) = self.running.take() else { return Ok(()) };
        let step = match input {
            Some(Input::Cancel) => {
                run.machine.cancelled(self);
                Ok(Step::Cancel)
            }
            Some(i) => {
                if let Input::Point(p) = &i {
                    // A typed displacement is a vector: LASTPOINT stays the point the typed text
                    // names, as before.
                    let typed = self.feed_typed.take();
                    let p = &typed.map_or(*p, |(_, place)| place);
                    // A non-finite point must not become the last point: `@` alone answers with it, so one would
                    // poison relative input for the session.
                    if p.is_finite() {
                        self.last_point = *p;
                        if self.suspended.is_none() {
                            self.last_point_vec = typed.map(|(v, place)| (place, v));
                        }
                        self.last_point_z = (*p, self.point_z);
                    }
                    if let Some(b) = base.filter(|b| b.is_finite() && p.is_finite() && b.dist(*p) > 1e-12) {
                        self.last_segment = Some((b, *p));
                    }
                    // A temporary tracking point (TT) serves one point.
                    self.tracking.release_temporary();
                }
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.machine.input(self, i)));
                match r {
                    Ok(r) => r,
                    Err(_) => Err(EngineError::Internal(run.id.clone(), "panic".into())),
                }
            }
            // A command starts with no modifiers pending.
            None => {
                self.point_mods.clear();
                run.machine.begin(self)
            }
        };
        // Redraw what the command has added so far (LINE adds a segment per point), not only when it ends.
        if let Ok(st) = self.state_mut()
            && !Arc::ptr_eq(&run.before, &st.doc)
        {
            st.revision += 1;
        }
        match step {
            Ok(Step::Continue) => {
                self.running = Some(run);
                Ok(())
            }
            Ok(Step::Done) => {
                let seed = run.before.handseed;
                self.finish(run, false);
                let added = self.doc().is_ok_and(|d| d.handseed != seed);
                // A transparent command ending inside another (`'ZOOM` in an INSERT) is not that
                // command ending: it shares its number.
                if self.suspended.is_none() {
                    self.last_finished = Some((self.commands_started, added));
                }
                self.resume_suspended();
                Ok(())
            }
            Ok(Step::Cancel) => {
                self.echo("*Cancel*");
                self.finish(run, true);
                self.resume_suspended();
                Ok(())
            }
            Err(EngineError::Internal(id, m)) => {
                self.hatch_scale_xy = None;
                // Restore and end the command.
                self.lisp_host_ends(self.suspended.is_some());
                if let Ok(st) = self.state_mut() {
                    st.restore_drawing(run.before.clone());
                }
                self.echo(format!("Internal error in {id}: {m}"));
                self.resume_suspended();
                if run.own_step {
                    self.lisp_release_prompt();
                }
                Err(EngineError::Internal(id, m))
            }
            Err(e) => {
                // Invalid input: report and keep prompting (AutoCAD re-prompts).
                self.echo(e.to_string());
                self.running = Some(run);
                Ok(())
            }
        }
    }

    /// End a command: every way out of one comes through here. The passes after a command
    /// (constraints, associativity, groups) can panic like the command itself; a panic restores
    /// the drawing as it was before the command, as a panic in its `input` does.
    fn finish(&mut self, run: Running, cancelled: bool) {
        let (id, before, selection) = (run.id.clone(), run.before.clone(), run.selection_before.clone());
        let own_step = run.own_step;
        if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.finish_guarded(run, cancelled))) {
            self.hatch_scale_xy = None;
            if let Ok(st) = self.state_mut() {
                st.restore_drawing(before);
                st.selection = selection;
            }
            self.echo(format!("Internal error in {id}: {}", crate::guard::message(&*p)));
        }
        // The command is over: its step is recorded, and the routine waits at its keyword prompt
        // again ([`Session::lisp_takes_its_own_step`]).
        if own_step {
            self.lisp_release_prompt();
        }
    }

    fn finish_guarded(&mut self, run: Running, cancelled: bool) {
        // A typed selection mode or SIngle never outlives its command.
        self.select_mode = None;
        self.select_single = false;
        // The command an expression was typed at the prompt of ends inside that expression's
        // routine (Esc, or the expression failed): it is no command of the routine's.
        let host = self.lisp_host_ends(self.suspended.is_some());
        if find_command(&run.id).is_some_and(|c| c.undoable)
            && let Err(e) = self.refuse_non_finite(None, &run.before, &run.selection_before, &run.id)
        {
            self.echo(e.to_string());
        }
        // Esc puts the selection back as it was when the command started (#2889). A "Select
        // objects" prompt highlights its picks through the selection, so without this they would
        // stay selected, and the next command would take them as a pickfirst selection without
        // asking. A pickfirst selection the command started with is kept. A cancel keeps what the
        // command already changed, so objects it removed are left out. A layout switch or
        // MSPACE/PSPACE run during the command (a program can run one) cleared the selection and
        // changed the space, so only objects in the space the drawing is in now come back; the
        // next command would otherwise take objects from another space as its selection.
        if cancelled {
            let space = self.space();
            if let Ok(st) = self.state_mut() {
                let mut kept = run.selection_before.clone();
                kept.retain(|h| st.doc.space_of(*h).as_ref() == Some(&space));
                st.selection = kept;
            }
        }
        // A command outside undo that changed the drawing (UNDO, which swapped it for an earlier
        // one) records no undo step, as in `execute`.
        if find_command(&run.id).is_some_and(|c| !c.undoable) && self.state().is_ok_and(|st| !Arc::ptr_eq(&run.before, &st.doc)) {
            self.pending_window = None;
            return;
        }
        self.pending_window = None;
        self.select_mode = None;
        let label = find_command(&run.id).map(|c| c.label).unwrap_or("Command");
        if let Some(m) = cmd::blocks::refedit::after_command(self, &run.before, &run.id) {
            self.echo(m);
        }
        self.after_command(Some(&run.before), None, true);
        // A transparent command's changes belong to the command it ran inside, and a command a
        // LISP routine ran belongs to the routine's single undo step (the routine keeps it for U
        // inside it).
        if self.suspended.is_some() || (self.lisp_groups_undo() && !host) {
            if let Ok(st) = self.state_mut()
                && !Arc::ptr_eq(&run.before, &st.doc)
            {
                st.revision += 1;
                if self.suspended.is_none() {
                    self.lisp_record_step(Snapshot { label: label.to_string(), doc: run.before, selection: run.selection_before });
                }
            }
            return;
        }
        if let Ok(st) = self.state_mut()
            && !Arc::ptr_eq(&run.before, &st.doc)
        {
            st.push_undo(Snapshot { label: label.to_string(), doc: run.before, selection: run.selection_before });
            st.revision += 1;
        }
        // The routine's own undo step starts after the command it was started in.
        if host {
            self.lisp_rebase();
        }
    }

    /// The post-command passes, in order, run after every command — by [`Session::execute`] and
    /// when an interactive command finishes — so their edits land in the command's own undo step:
    /// group membership is pruned, constraints are inferred, purged and re-solved, and
    /// associative dimensions and hatches follow their sources. A new pass is added here, once.
    ///
    /// `before` is the drawing the command started from; `uid` (when known) is the document it
    /// started in, so associativity is not applied across a document switch; `ok` is false for a
    /// failed or non-undoable programmatic command, which skips the constraint pass.
    pub(super) fn after_command(&mut self, before: Option<&Arc<Drawing>>, uid: Option<u64>, ok: bool) {
        let scale_xy = self.hatch_scale_xy.take();
        #[cfg(test)]
        crate::guard::tests::panic_if_armed();
        cmd::groups::after_command(self, before);
        cmd::constraints::after_command(self, before, ok);
        assoc::after_command_with_scale(self, before, uid, scale_xy.as_ref());
    }

    fn resume_suspended(&mut self) {
        if let Some(outer) = self.suspended.take() {
            self.echo(format!("Resuming {} command.", outer.id.to_ascii_uppercase()));
            self.running = Some(outer);
        }
    }

    /// Cancel the running command (Esc). With no command, clears the selection. Inside a
    /// transparent command, cancels it and the command it interrupted.
    pub fn cancel(&mut self) {
        self.point_mods.clear();
        // Esc stops a LISP routine waiting for input, and the command it paused in. A person's own
        // command at a clean keyword wait is not that: its Esc cancels the command, and the routine
        // waits at the keyword prompt it kept ([`Session::lisp_takes_its_own_step`]).
        if self.lisp_waiting() && !self.lisp_holds_prompt() {
            if self.running.is_some() {
                let _ = self.feed(Some(Input::Cancel));
            }
            self.echo("*Cancel*");
            self.lisp_abort("Function cancelled");
            return;
        }
        if self.running.is_some() {
            if self.suspended.is_some() {
                if let Some(mut nested) = self.running.take() {
                    nested.machine.cancelled(self);
                    self.finish(nested, true);
                }
                self.running = self.suspended.take();
            }
            let _ = self.feed(Some(Input::Cancel));
        } else {
            self.pending_window = None;
            self.set_selection(Vec::new());
        }
    }

    /// The multiline text the running command is collecting, for the in-place editor
    /// ([`Interactive::editing_mtext`]).
    pub fn editing_mtext(&self) -> Option<cadcraft_doc::MText> {
        self.running.as_ref().and_then(|r| r.machine.editing_mtext())
    }

    /// The text the running command edits in place ([`Interactive::text_editor`]).
    pub fn text_editor(&self) -> Option<crate::TextEditor> {
        self.running.as_ref().and_then(|r| r.machine.text_editor())
    }

    /// The attribute values the running command asks for in the Edit Attributes dialog
    /// ([`Interactive::attribute_entry`]), stamped with the drawing it runs in and its number in
    /// [`Session::commands_started`]: a dialog draft kept for a cancelled command never belongs
    /// to the one started after it, even for the same block.
    pub fn attribute_entry(&self) -> Option<crate::AttribEntry> {
        let mut entry = self.running.as_ref().and_then(|r| r.machine.attribute_entry())?;
        entry.drawing = self.docs.get(self.active).map_or(0, |d| d.uid);
        entry.command = self.commands_started;
        Some(entry)
    }

    pub fn current_prompt(&self) -> Option<Prompt> {
        if let Some(p) = self.lisp_prompt() {
            return Some(p);
        }
        self.running.as_ref().map(|r| {
            let p = r.machine.prompt(self);
            match &self.select_mode {
                Some(m) if p.accept.select => m.prompt(),
                _ => p,
            }
        })
    }

    /// Whether the cursor picks objects right now, so the UI shows the pick box (PICKBOX) at the
    /// crosshair: at prompts that select objects, and with no command running when PICKFIRST is on
    /// (noun-verb selection).
    pub fn picking_objects(&self) -> bool {
        match self.current_prompt() {
            Some(p) => p.picks_objects(),
            None => self.settings.pickfirst,
        }
    }

    /// Whether the object under the cursor is highlighted (SELECTIONPREVIEW): the cursor picks
    /// objects ([`Self::picking_objects`]) and the bit for a command asking for them (2) or for
    /// no command (1) is on.
    pub fn previews_selection(&self) -> bool {
        let bit = if self.current_prompt().is_some() { 2 } else { 1 };
        self.picking_objects() && self.settings.selectionpreview & bit != 0
    }

    /// The selected annotative objects at their other scales, drawn faded while they are selected
    /// (SELECTIONANNODISPLAY): each at that scale's size and position, as
    /// [`cadcraft_doc::anno_others`] gives them. In model space the current scale is CANNOSCALE;
    /// inside an active viewport it is the viewport's scale. Empty with SELECTIONANNODISPLAY 0. At
    /// most [`MAX_ANNO_OTHERS`] selected objects are looked at, and at most [`MAX_ANNO_FADED`]
    /// representations made for all of them together.
    pub fn selection_anno_others(&self) -> Vec<Entity> {
        let Ok(st) = self.state() else { return Vec::new() };
        if !self.settings.selectionannodisplay {
            return Vec::new();
        }
        let d = &st.doc;
        let vp_scale = st.anno_view();
        let mut out = Vec::new();
        let mut budget = crate::MAX_ANNO_FADED;
        for h in st.selection.iter().take(crate::MAX_ANNO_OTHERS) {
            if budget == 0 {
                break;
            }
            match vp_scale {
                Some(f) => {
                    if let Some(e) = d.model.get(*h) {
                        out.extend(cadcraft_doc::anno_others(e, f, d.anno_all_visible(), &mut budget));
                    }
                }
                None => {
                    if let Some(e) = d.entity(*h) {
                        out.extend(d.anno_others(e, &mut budget));
                    }
                }
            }
        }
        out
    }

    /// Whether selected objects show grips while `selected` objects are selected (GRIPS,
    /// GRIPOBJLIMIT).
    pub fn shows_grips(&self, selected: usize) -> bool {
        let limit = self.settings.gripobjlimit;
        self.settings.grips > 0 && (limit == 0 || selected <= limit as usize)
    }

    /// The text shown on the command line: the active prompt, or "Command:".
    pub fn prompt_text(&self) -> String {
        if let Some(p) = self.lisp_prompt() {
            return p.display();
        }
        match &self.running {
            Some(r) if self.suspended.is_some() => format!(">>{} {}", r.id.to_ascii_uppercase(), r.machine.prompt(self).display()),
            Some(r) => format!("{} {}", r.id.to_ascii_uppercase(), r.machine.prompt(self).display()),
            None => "Command:".into(),
        }
    }

    /// Preview entities for the cursor: objects drawn with their own properties
    /// ([`Interactive::preview_objects`]), then the rubber band with the current properties, in
    /// the grip blue over such objects (so it shows over their fills, whatever their colour).
    pub fn preview(&self, cursor: Vec2) -> Vec<Entity> {
        let mut common = self.current_common();
        let (kinds, mut out) = match (self.lisp_preview(cursor), &self.running) {
            (Some(k), _) => (k, Vec::new()),
            (None, Some(r)) => (r.machine.preview(self, cursor), r.machine.preview_objects(self, cursor)),
            (None, None) => (Vec::new(), Vec::new()),
        };
        if !out.is_empty() {
            common.color = cadcraft_doc::color::Color::True(cadcraft_doc::color::Rgb(0x2f, 0x6b, 0xff));
        }
        out.extend(kinds.into_iter().map(|k| Entity { handle: Handle(0), common: common.clone(), kind: k }));
        out
    }

    /// The value the cursor would give at the active command's prompt (see
    /// [`Interactive::live_value`]).
    pub fn live_value(&self, cursor: Vec2) -> Option<String> {
        self.running.as_ref()?.machine.live_value(self, cursor)
    }

    /// The scale factor the cursor would give at the active command's prompt (see
    /// [`Interactive::live_factor`]).
    pub fn live_factor(&self, cursor: Vec2) -> Option<f64> {
        self.running.as_ref()?.machine.live_factor(self, cursor)
    }

    /// What the rollover highlight shows of the object `h` under the cursor, with its properties,
    /// when the running command highlights only a part of it ([`Interactive::highlight`]: TRIM
    /// the piece a click there removes, EXTEND what it adds). `None`: the whole object.
    pub fn highlight(&self, h: Handle, cursor: Vec2) -> Option<Vec<Entity>> {
        let kinds = self.running.as_ref()?.machine.highlight(self, h, cursor)?;
        let common = self.doc().ok()?.entity(h)?.common.clone();
        Some(kinds.into_iter().map(|k| Entity { handle: h, common: common.clone(), kind: k }).collect())
    }

    /// What the running command will change wherever the cursor is, with each part's properties
    /// ([`Interactive::highlight_all`]: TRIM's Fence and Crossing). `None`: nothing of the kind.
    pub fn highlight_all(&self, cursor: Vec2) -> Option<Vec<Entity>> {
        let parts = self.running.as_ref()?.machine.highlight_all(self, cursor)?;
        let d = self.doc().ok()?;
        Some(parts.into_iter().filter_map(|(h, k)| Some(Entity { handle: h, common: d.entity(h)?.common.clone(), kind: k })).collect())
    }

    /// What the drawing area shows in place of the drawing while a command runs (DVIEW's preview
    /// set, see [`Interactive::display_only`]), also while a transparent command interrupts it.
    /// `None`: the drawing.
    pub fn display_only(&self) -> Option<DisplayOnly> {
        [&self.running, &self.suspended].into_iter().flatten().find_map(|r| r.machine.display_only(self))
    }

    /// The active command's preview as a transform of existing objects (see
    /// [`Interactive::drag`]), with its extra rubber-band geometry as entities.
    pub fn drag(&self, cursor: Vec2) -> Option<(Drag, Vec<Entity>)> {
        let r = self.running.as_ref()?;
        let d = r.machine.drag(self, cursor)?;
        let common = self.current_common();
        let extra = d.extra.iter().map(|k| Entity { handle: Handle(0), common: common.clone(), kind: k.clone() }).collect();
        Some((d, extra))
    }
    /// The live parameters of the running array command ([`Interactive::array_live`]).
    pub fn array_live(&self) -> Option<crate::ArrayLive> {
        let r = self.running.as_ref()?;
        if !r.machine.array_alive(self) {
            return None;
        }
        r.machine.array_live_in(self)
    }

    /// Change the running array's live parameters. With no array running this does nothing; an
    /// invalid value is refused and leaves the command as it was.
    pub fn set_array_live(&mut self, v: &crate::ArrayLive) -> Result<()> {
        // An edit in the array window comes after the value the frames are working out, which
        // can change the array or end the command.
        self.lisp_settle_answer();
        if self.array_live().is_none() {
            return Ok(());
        }
        let Some(mut run) = self.running.take() else { return Ok(()) };
        let r = run.machine.set_array_live(self, v);
        self.running = Some(run);
        r
    }

    /// Ask the running polar array for its centre as the next canvas point
    /// ([`Interactive::array_pick_center`]).
    pub fn array_pick_center(&mut self) -> bool {
        // The value the frames are working out answers the prompt it was typed at, not the centre's.
        self.lisp_settle_answer();
        self.running.as_mut().is_some_and(|r| r.machine.array_pick_center())
    }

    /// Finish the running array: `Ok(true)` when the command ended, `Ok(false)` when there is no
    /// array command or it is still selecting objects.
    pub fn commit_array(&mut self) -> Result<bool> {
        // The value the frames are working out is part of the array that is finished.
        self.lisp_settle_answer();
        if self.array_live().is_none() {
            return Ok(false);
        }
        if self.current_prompt().is_some_and(|p| p.accept.select) {
            return Ok(false);
        }
        if let Some(r) = self.running.as_mut()
            && !r.machine.array_set_main()
        {
            return Ok(false);
        }
        self.feed(Some(Input::Keyword("eXit".into())))?;
        Ok(self.running.is_none())
    }
}
