use crate::{DisplayOnly, EnteredZ, PointHeight};

use super::{
    Arc, Drag, Drawing, EngineError, Entity, Handle, Input, Origin, PendingInput, PendingWindow, Prompt, Result, Running, Session, Snapshot, Space,
    Step, Value, Vec2, Vec3, assoc, cmd, find_command, guard, pointmod, select, snap, sysvars,
};

impl Session {
    // ---------------- interactive commands ----------------

    /// Whether `name`, as typed, is a command, an alias or a LISP command: the lookups
    /// [`Session::start`] dispatches by, so only ASCII is lower-cased and a Greek alias stays as stored.
    fn names_a_command(&self, name: &str) -> bool {
        let lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        let dashed = name.trim_start_matches(['_', '.']);
        find_command(&cmd::resolve_alias(dashed)).is_some()
            || find_command(&cmd::resolve_alias(&lower)).is_some()
            || self.lisp_command(&lower).is_some()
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
        self.names_a_command(name) || self.greek_command_name(name).is_some()
    }

    /// The existing block that is the Greek word `word`: as spelled, else in another case or accent
    /// (μ for Μ).
    pub(super) fn greek_block_name(&self, word: &str) -> Option<String> {
        let same = crate::keyboard::same_greek_word_as(word)?;
        let blocks = &self.doc().ok()?.blocks;
        blocks.keys().find(|k| *k == word).or_else(|| blocks.keys().find(|k| same(k))).cloned()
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
        self.lisp_settle_answer();
        self.last_polar = None;
        self.pick_hint = None;
        if self.running.is_some() {
            // As in `start`: a paste its cancellation starts is not the one the expectation is for.
            let expects = self.paste_expects.take();
            self.cancel();
            self.paste_expects = expects;
        }
        self.lisp_autoload_before("command")?;
        self.commands_started = self.commands_started.wrapping_add(1);
        self.command_origin = if self.in_script || self.program_input { Origin::Program } else { Origin::Person };
        enabled(self).map_err(|m| EngineError::Disabled(id.into(), m))?;
        if let Some(why) = cmd::blocks::bedit::refused_interactive_in_editor(self, id) {
            return Err(EngineError::Disabled(id.into(), why));
        }
        self.last_command = Some(id.to_string());
        self.repeat_lisp = None;
        self.last_command_number = self.commands_started;
        if self.command_origin == Origin::Person {
            self.count_person_start(id);
        }
        self.echo(format!("Command: {}", id.to_ascii_uppercase()));
        let guarded = guard::Guarded::wrap(machine);
        self.lisp_command = self.program_input;
        let st = self.state()?;
        let (before, selection_before) = (st.doc.clone(), st.selection.clone());
        let started = before.clone();
        self.running = Some(Running {
            id: id.to_string(),
            machine: guarded,
            before,
            started,
            selection_before,
            doc_uid: st.uid,
            drawing: st.shown_drawing_id,
            points_in: None,
            mods_in: None,
            used_undo: false,
        });
        self.pending_window = None;
        self.clear_point_modifiers();
        self.feed(None)?;
        Ok(())
    }

    /// Who started the command running now ([`Origin`]): fixed when it started, so a scripted or
    /// LISP-started command keeps its origin while it prompts.
    pub fn command_origin(&self) -> Origin {
        self.command_origin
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

    /// The system clipboard replaced the objects that command number `command` (see
    /// [`Session::commands_started`]) pastes, after it started on the copy it held: a paste prompt of
    /// that command, still open or suspended under a transparent command, shows and places the
    /// objects the clipboard holds now. Nothing changes once another command has started (`false`).
    pub fn adopt_clipboard(&mut self, command: u64) -> bool {
        if self.commands_started != command {
            return false;
        }
        let mut adopted = false;
        if let Some(mut r) = self.running.take() {
            adopted |= r.machine.adopt_clipboard(self);
            self.running = Some(r);
        }
        if let Some(mut r) = self.suspended.take() {
            adopted |= r.machine.adopt_clipboard(self);
            self.suspended = Some(r);
        }
        adopted
    }

    /// Start a command by name or alias as if typed at the command line. A script's commands are
    /// the program's ([`Origin::Program`]), as those of [`Session::start_programmatic`] are, and so
    /// is a command started by a token a LISP routine feeds through [`Session::typed`]: `(command
    /// "LINE" "0,0" "'-INSERT" …)` replaces LINE with an INSERT the routine started.
    pub fn start(&mut self, name: &str) -> Result<()> {
        let origin = if self.in_script || self.program_input { Origin::Program } else { Origin::Person };
        self.start_from(name, origin)
    }

    /// Whether `name`, typed at Command:, starts a command the drawing's LISP defines
    /// (`(defun c:NAME …)`) instead of an alias of that name, the user's or a built-in one. It does
    /// not beat a built-in command's own name (CIRCLE stays CIRCLE, as a c:CIRCLE needs the
    /// built-in undefined first), and a leading `.` or `-` names the built-in command or its
    /// command-line form. The interface asks this before it routes a typed alias to a dialog.
    pub fn lisp_command_beats_alias(&self, name: &str) -> bool {
        self.lisp_command_over_alias(name).is_some()
    }

    /// The name of the LISP command [`Session::lisp_command_beats_alias`] finds for `name`, the one
    /// [`Session::start`] runs: the Greek word in another case or accent (λτ for c:ΛΤ) is the
    /// routine's own spelling, since those lookups fold ASCII only.
    fn lisp_command_over_alias(&self, name: &str) -> Option<String> {
        if name.trim_start_matches('_').starts_with(['.', '-']) {
            return None;
        }
        let mut lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        if find_command(&lower).is_some() {
            return None;
        }
        if self.lisp_command(&lower).is_none() {
            let same = crate::keyboard::same_greek_word_as(name.trim_start_matches(['_', '.', '-']))?;
            lower = self.lisp_commands().into_iter().find(|c| same(c) && self.lisp_command(c).is_some())?;
        }
        Some(lower)
    }

    /// The command Enter and the Repeat menu run again: `last_command`, unless it names a LISP
    /// command of another drawing (whose same-named routine here is a different one) or one this
    /// drawing no longer defines. While a routine runs, a person is offered only a command they
    /// started since it began: its own commands overwrite `last_command`.
    pub fn repeat_command(&self) -> Option<&str> {
        // Not a routine's own input, nor the lines of a script it started.
        if self.lisp_running() && !self.program_input && !self.in_script {
            let newer = self.lisp_person_starts().is_some_and(|starts| starts != self.person_starts);
            return self.person_last.as_ref().filter(|_| newer).map(|(name, _)| name.as_str());
        }
        let last = self.last_command.as_deref()?;
        match &self.repeat_lisp {
            // Another drawing's routine, one this drawing no longer defines (`(setq c:ls nil)`),
            // or any while a routine runs its own input, when no `c:` name is looked up:
            // the name would start a built-in alias, not what was repeated.
            Some((name, uid))
                if name == last
                    && (self.lisp_running()
                        || self.state().map(|s| s.uid).ok() != Some(*uid)
                        || !self.lisp_commands().iter().any(|c| c.eq_ignore_ascii_case(name))) =>
            {
                None
            }
            _ => Some(last),
        }
    }

    /// The routine Repeat runs, when [`Session::repeat_command`] names one: a shortcut can start a
    /// routine named like a built-in command, whose name alone would start the built-in one.
    pub fn repeat_routine(&self) -> Option<&str> {
        let last = self.repeat_command().filter(|_| !self.lisp_running())?;
        self.repeat_lisp.as_ref().filter(|(name, _)| name == last).map(|(name, _)| name.as_str())
    }

    /// The number in `commands_started` of the start that [`Session::repeat_command`] names.
    pub fn repeat_command_number(&self) -> u64 {
        // While a routine runs its own input or a script it started, as in `repeat_command`.
        if self.lisp_running() && !self.program_input && !self.in_script {
            return self.person_last.as_ref().map_or(self.last_command_number, |(_, number)| *number);
        }
        self.last_command_number
    }

    /// Whether the active drawing's LISP defines the command `name` (`(defun c:NAME …)`), also
    /// while a routine runs.
    pub fn defines_lisp_command(&self, name: &str) -> bool {
        self.lisp_commands().iter().any(|c| c.eq_ignore_ascii_case(name))
    }

    /// Start the command `name` the active drawing's LISP defines, and only that: a built-in
    /// command or alias of the same name is never run instead. A command or routine that waits is
    /// cancelled first, as any command start does; a name the drawing doesn't define cancels nothing.
    /// Refused when that cancel (a routine's `*error*`) switched drawings.
    pub fn start_lisp(&mut self, name: &str) -> Result<()> {
        self.lisp_settle_answer();
        if !self.defines_lisp_command(name) {
            return Err(EngineError::UnknownCommand(name.to_string()));
        }
        self.last_polar = None;
        self.pick_hint = None;
        // Only with something to cancel: with nothing running, a cancel clears the selection.
        if self.running.is_some() || self.lisp_waiting() {
            let target = self.state()?.uid;
            self.cancel();
            self.require_history_target(target, name)?;
        }
        // The cancelled routine's `*error*` handler can itself wait, or drop the command.
        if self.lisp_running() {
            return Err(EngineError::Other("a LISP routine is already running".into()));
        }
        let f = self.lisp_command(name).ok_or_else(|| EngineError::UnknownCommand(name.to_string()))?;
        self.start_lisp_command(&name.to_ascii_lowercase(), f)
    }

    /// Run the LISP-defined command `lower` (`f` is its `c:` function) as a command start.
    fn start_lisp_command(&mut self, lower: &str, f: crate::lisp::value::Value) -> Result<()> {
        self.commands_started = self.commands_started.wrapping_add(1);
        if self.running.is_some() {
            self.cancel();
        }
        // A selection window begun while idle ends, as at the start of a built-in command.
        self.pending_window = None;
        self.last_command = Some(lower.to_string());
        self.last_command_number = self.commands_started;
        self.repeat_lisp = self.state().ok().map(|s| (lower.to_string(), s.uid));
        self.echo(format!("Command: {}", lower.to_ascii_uppercase()));
        // Enter repeats this command, not the last one the routine ran itself.
        self.lisp.repeat_as = Some(lower.to_string());
        let started = self.lisp_run_command(lower, f);
        // A start that never made a run (an error before it) leaves nothing for a later routine.
        self.lisp.repeat_as = None;
        started
    }

    /// Start a command as a program does: an AutoLISP `(command …)` cannot answer a dialog, so
    /// none opens for what it starts, even after the routine ends.
    pub fn start_programmatic(&mut self, name: &str) -> Result<()> {
        self.start_from(name, Origin::Program)
    }

    /// A command a person started: a routine that waits leaves Repeat on it.
    fn count_person_start(&mut self, id: &str) {
        self.person_starts = self.person_starts.wrapping_add(1);
        self.person_last = Some((id.to_string(), self.last_command_number));
    }

    /// [`Session::start`] with the command's origin recorded for its whole life.
    fn start_from(&mut self, name: &str, origin: Origin) -> Result<()> {
        self.lisp_settle_answer();
        self.last_polar = None;
        self.pick_hint = None;
        let name = name.trim();
        let (transparent, name) = match name.strip_prefix('\'') {
            Some(n) => (true, n),
            None => (false, name),
        };
        // A name typed with the Greek keyboard layout active (ΛΙΝΕ for LINE) is the Latin name's keys,
        // unless it is a command, alias or LISP function of its own, in any case or accent.
        let typed = name;
        let latin =
            crate::keyboard::latin_keys(name).filter(|_| !self.names_a_command(name)).map(|latin| self.greek_command_name(name).unwrap_or(latin));
        let name = latin.as_deref().unwrap_or(name);
        let lower = name.trim_start_matches(['_', '.', '-']).to_ascii_lowercase();
        // A command-line form with an id of its own (-ATTEDIT) is not the command it prefixes.
        let as_typed = name.trim_start_matches(['_', '.']).to_ascii_lowercase();
        let dashed = cmd::resolve_alias(&as_typed);
        // The prefix is read from what was typed: the Greek word's alias or command drops it.
        if !transparent
            && !typed.trim_start_matches('_').starts_with(['.', '-'])
            && let Some(routine) = self.lisp_command_over_alias(name)
            && let Some(f) = self.lisp_command(&routine)
        {
            return self.start_lisp_command(&routine, f);
        }
        // Nor does one the user turned off (-LAYER) start that command.
        let id = if find_command(&dashed).is_some() || cmd::file::built_in_alias_off(&as_typed) { dashed } else { cmd::resolve_alias(&lower) };
        let Some(spec) = find_command(&id) else {
            // A command defined in LISP: (defun c:NAME …).
            if !transparent && let Some(f) = self.lisp_command(&lower) {
                return self.start_lisp_command(&lower, f);
            }
            // A bare system variable name (ORTHOMODE, GRIDMODE…) acts as SETVAR on that variable. It takes
            // the `_` and `.` a command takes; a `-` asks for a command-line form, and a variable has none.
            let var = lower.to_ascii_uppercase();
            if !name.trim_start_matches(['_', '.']).starts_with('-') && sysvars::get(self, &var).is_some() {
                self.start_from(if transparent { "'setvar" } else { "setvar" }, origin)?;
                return self.input(Input::Text(var));
            }
            return Err(EngineError::UnknownCommand(typed.to_string()));
        };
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
        // Capture the active drawing before any cancellation or deferred-answer settling in the
        // barrier check, so a history start cannot act on another drawing if a LISP `*error*`
        // handler switches drawings during cancellation.
        let history_target = (!nested && matches!(spec.id, "u" | "undo" | "redo" | "mredo")).then(|| self.try_state().map(|st| st.uid)).flatten();
        // Check REFCLOSE Save barriers before cancelling the waiting command, so a refused U
        // leaves it (and any paused LISP routine) intact rather than refusing after cancel. UNDO
        // only opens its option prompt here: it cancels the waiting command as any command does,
        // and a count or Back chosen there is refused by the check in `run_undo`.
        if !nested
            && spec.id == "u"
            && self.running.is_some()
            && self.try_state().is_some_and(|st| st.undo_ctl.control != crate::undoctl::Control::None)
        {
            let refused = self.undo_barrier_before_cancel()?;
            if let Some(target) = history_target {
                self.require_history_target(target, spec.id)?;
            }
            if let Some(why) = refused {
                return Err(EngineError::Other(why));
            }
        }
        if !nested {
            // The command this one replaces is cancelled first: its cancellation can run a paused
            // LISP routine's `*error*` handler, and a handler that starts a command records that
            // command's Program origin. Origin and number go in after it, so they describe this
            // start and the factory below still sees the origin this command was started with.
            if self.running.is_some() {
                // The cancellation can run a handler that starts a paste of its own: that paste is
                // not the one the expectation was set for, so it neither takes nor is refused by it.
                let expects = self.paste_expects.take();
                self.cancel();
                self.paste_expects = expects;
            }
            if let Some(target) = history_target {
                self.require_history_target(target, spec.id)?;
            }
            // The drawing's startup LISP runs before the first command waits in it, not at an
            // expression typed at that command's prompt.
            self.lisp_autoload_before("command")?;
            self.commands_started = self.commands_started.wrapping_add(1);
            self.command_origin = origin;
        }
        (spec.enabled)(self).map_err(|m| EngineError::Disabled(spec.id.into(), m))?;
        if let Some(why) = cmd::blocks::bedit::refused_interactive_in_editor(self, spec.id) {
            return Err(EngineError::Disabled(spec.id.into(), why));
        }
        // Only a start that goes ahead counts, and not a transparent command (a toolbar's Zoom
        // Extents, 'ZOOM at a routine's prompt): that is the routine's own interlude.
        let counts = !nested && origin == Origin::Person && !spec.transparent;
        if nested {
            // The outer command stays the one Enter repeats.
            self.echo(format!(">>{}", spec.id.to_ascii_uppercase()));
        } else {
            self.last_command = Some(spec.id.to_string());
            self.repeat_lisp = None;
            self.last_command_number = self.commands_started;
            self.echo(format!("Command: {}", spec.id.to_ascii_uppercase()));
        }
        match spec.interactive {
            Some(factory) => {
                // A command can refuse here too (VERTEXEDIT with nothing selected).
                let machine = guard::Guarded::create(spec.id, factory, self)?;
                if counts {
                    self.count_person_start(spec.id);
                }
                let st = self.state()?;
                let before = st.doc.clone();
                let started = before.clone();
                let selection_before = st.selection.clone();
                let (doc_uid, drawing) = (st.uid, st.shown_drawing_id);
                if nested {
                    self.suspended = self.running.take();
                    self.suspended_input = self.take_pending_input(spec.id);
                } else {
                    self.lisp_command = self.program_input;
                }
                self.running = Some(Running {
                    id: spec.id.to_string(),
                    machine,
                    before,
                    started,
                    selection_before,
                    doc_uid,
                    drawing,
                    points_in: None,
                    mods_in: None,
                    used_undo: false,
                });
                self.pending_window = None;
                // Some commands complete immediately (e.g. ERASE with a pickfirst selection).
                self.feed(None)?;
                Ok(())
            }
            None => {
                // Counted before it runs, as such a command can itself end a waiting routine (a
                // drawing switch); one that is refused is uncounted again.
                let counted = (self.person_starts, self.person_last.clone());
                if counts {
                    self.count_person_start(spec.id);
                }
                let r = self.execute(spec.id, &Value::Null).inspect_err(|_| (self.person_starts, self.person_last) = counted)?;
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
        self.point_z = self.hit_z(&hit);
        let result = self.input(hit.input());
        self.point_z = None;
        self.picked_viewport = previous;
        result
    }

    /// The Z that comes with a pick. An object snap gives the Z of what it snapped to, as in
    /// AutoCAD: a survey point's level, a contour's elevation (OSNAPZ 1 uses the current elevation
    /// instead). A point picked through a layout viewport is on the sheet, at z = 0, also in a
    /// raised UCS. `None` for a plain pick, which names no Z ([`Self::point_z`]).
    pub(crate) fn hit_z(&self, hit: &snap::SnapHit) -> Option<PointHeight> {
        if hit.viewport.is_some() { Some(PointHeight::default()) } else { (hit.mode != 0).then(|| self.snap_z(hit)) }
    }

    /// The Z an object snap gives a point: the Z of the object it snapped to at that point (of
    /// the object found there, [`cmd::inquiry::z_at`], when the snap doesn't say), or ELEVATION
    /// above [`Self::plane_z`] with OSNAPZ on. When the object holds no readable Z, the numeric
    /// fallback is kept for other commands, and a relative point cannot use it to establish a height.
    pub(crate) fn snap_z(&self, hit: &snap::SnapHit) -> PointHeight {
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
        let own = if self.settings.osnapz { Some(self.plane_z() + elevation) } else { on_source() };
        // The object found at the point can be another one, or the reference that holds the source.
        let found = own.or_else(|| cmd::inquiry::found_z(self, hit.point));
        let z = found.unwrap_or(elevation);
        // A mirrored or tilted reference does not say where its objects are: its own Z is that of
        // its insertion point only.
        let of_reference = |src: snap::SnapSource| {
            src.leaf.is_none()
                && hit.mode & snap::mode::INS == 0
                && self.doc().ok().and_then(|d| d.entity(src.handle)).is_some_and(|e| matches!(e.kind, cadcraft_doc::EntityKind::Insert(_)))
        };
        let given = match hit.source {
            _ if self.settings.osnapz => true,
            Some(src) => own.is_some() && !of_reference(src),
            None => found.is_some(),
        };
        let given = given && z.is_finite();
        PointHeight { entered: EnteredZ { z: if z.is_finite() { z } else { 0.0 }, given }, snap_fallback: !given }
    }

    /// Make `p` LASTPOINT with the Z a typed `x,y` at a prompt has ([`Session::point_z`]): for a
    /// command that accepts a point without it being fed in (a default taken with Enter).
    pub fn set_last_point(&mut self, p: Vec2) {
        self.set_last_point_with_height(p, self.entered_height());
    }

    /// Run `f`, whose points a person did not give, and put LASTPOINT back as it was, its Z
    /// included.
    pub fn keeping_last_point<R>(&mut self, f: impl FnOnce(&mut Session) -> R) -> R {
        let (point, z, vec, segment) = (self.last_point, self.last_point_z, self.last_point_vec, self.last_segment);
        let r = f(self);
        (self.last_point, self.last_point_z, self.last_point_vec, self.last_segment) = (point, z, vec, segment);
        r
    }

    pub(crate) fn set_last_point_with_height(&mut self, p: Vec2, z: PointHeight) {
        self.last_point = p;
        self.last_point_z = (p, z);
    }

    /// LASTPOINT including the numeric Z of the last point, when available.
    pub fn last_point3(&self) -> Vec3 {
        self.last_point.to3(self.last_height().entered.z)
    }

    /// LASTPOINT's Z, and whether that point named one.
    pub(crate) fn last_height(&self) -> PointHeight {
        let (p, z) = self.last_point_z;
        if p == self.last_point { z } else { PointHeight::default() }
    }

    /// The Z of the point a command is being given ([`Input::Point`] carries only X and Y): the
    /// third number of a typed `x,y,z` or `@dx,dy,dz` (relative forms add to LASTPOINT's Z), 0
    /// for a picked point. Commands that build 3D geometry (3DPOLY) read it with the point.
    /// A point given without a Z is at [`Self::plane_z`].
    pub fn point_z(&self) -> f64 {
        self.entered_height().entered.z
    }

    /// The height of the point being given, for LASTPOINT and the point modifiers: one given
    /// without a Z is at [`Self::plane_z`] and names no height.
    pub(crate) fn entered_height(&self) -> PointHeight {
        self.point_z.unwrap_or_else(|| PointHeight { entered: EnteredZ { z: self.plane_z(), given: false }, snap_fallback: false })
    }

    /// [`Session::point_z`], or `None` for a point given without a height: picked in empty space,
    /// typed as `x,y`, or snapped to an object that holds none. A typed or snapped height of 0 is
    /// `Some(0.0)`.
    pub(crate) fn point_height(&self) -> Option<f64> {
        self.point_z.filter(|h| h.entered.given).map(|h| h.entered.z)
    }

    /// The Z of a point given without one: 0. While a LISP routine runs, and then until the
    /// command it left running ends, it is that of the current UCS's XY plane, where the routine's
    /// point lists are, so that the points of one command agree.
    pub(crate) fn plane_z(&self) -> f64 {
        if self.lisp_groups_undo() || self.lisp_command { self.input_ucs().origin.z } else { 0.0 }
    }

    /// The Z of the point being given as LISP sees it, measured from the current UCS's XY plane:
    /// a point given without a Z lies on that plane.
    pub(crate) fn lisp_point_z(&self, p: Vec2) -> f64 {
        self.point_z.map_or(0.0, |h| self.input_ucs().to_ucs3(p.to3(h.entered.z)).z)
    }

    /// Give an input to the running command. With no command running, `Enter` repeats the last
    /// command (as in AutoCAD) and points do nothing. A LISP routine waiting in a `get…`
    /// function takes the input instead; one paused in `command` carries on after it.
    pub fn input(&mut self, input: Input) -> Result<()> {
        self.input_with_quoted_name(input, None)
    }

    pub(super) fn input_with_quoted_name(&mut self, input: Input, quoted_prefix_len: Option<usize>) -> Result<()> {
        let typed = self.point_typed.take();
        self.lisp_settle_answer();
        self.inputs = self.inputs.wrapping_add(1);
        if self.lisp_input(input.clone()) {
            return Ok(());
        }
        // A routine that gave the interface a frame in the middle of `command` (a slow argument)
        // has the command it started running, and feeds it itself: a click or a typed token made
        // meanwhile is not one of its inputs. Esc is, and stops the routine.
        if self.lisp_busy() && self.running.is_some() && input != Input::Cancel {
            return Ok(());
        }
        // How a typed point was typed travels with it to the command that gets it, and no further:
        // not to a routine resumed afterwards, nor to a point a modifier builds from it.
        self.feed_typed = typed;
        let mut to = self.input_target();
        let (r, taken) = if self.running.is_some() && !self.point_mods.is_empty() {
            self.feed_typed = None;
            self.modifier_input(input)
        } else {
            let point = matches!(input, Input::Point(_) | Input::Deferred(_));
            let (r, fed) = self.input_to_command(input, quoted_prefix_len);
            to.corner = point && !fed && r.is_ok();
            (r, fed.then_some(0))
        };
        self.feed_typed = None;
        // `'CAL` worked out a value for the prompt it was typed at. Given as a typed input of its
        // own, it is also what a paused routine carries on after.
        if let Some(a) = self.cal_answer.take()
            && self.running.is_some()
        {
            let r = self.typed(&a);
            // CAL has ended, and a pause that began inside it is not for the next transparent command to answer.
            self.lisp_after_command_input(to, None);
            return r;
        }
        self.lisp_after_command_input(to, taken);
        r
    }

    /// Whether the selection at the prompt has a window, a polygon or a fence begun, whose next point it keeps or
    /// completes the selection with.
    pub(crate) fn awaits_corner(&self) -> bool {
        super::awaits_corner(self.select_mode.as_ref(), self.pending_window.as_ref())
    }

    /// Gives an input to the running command, and says whether the command got it (not when the selection handling
    /// kept it, or failed before it).
    fn input_to_command(&mut self, input: Input, quoted_prefix_len: Option<usize>) -> (Result<()>, bool) {
        if self.running.is_none() {
            if input == Input::Enter
                && let Some(routine) = self.repeat_routine().map(str::to_string)
            {
                return (self.start_lisp(&routine), true);
            }
            if input == Input::Enter
                && let Some(last) = self.repeat_command().map(str::to_string)
            {
                // Why: `pastetable` has no standalone `interactive` factory because its TSV
                // payload comes from the clipboard; repeat it with the last pasted payload.
                if last == "pastetable"
                    && let Some((tsv, th)) = self.last_paste_table.clone()
                {
                    return (self.start_paste_table(&tsv, th), true);
                }
                if last == "pasteimage"
                    && let Some(png) = self.last_paste_image.clone()
                {
                    return (self.start_paste_image(&png), true);
                }
                return (self.start(&last), true);
            }
            return (Ok(()), true);
        }
        // A deferred snap is only meaningful where the prompt resolves it; elsewhere it is the
        // point it was picked at.
        let input = match input {
            Input::Deferred(d) if !self.current_prompt().is_some_and(|p| p.deferred) => Input::Point(d.at),
            other => other,
        };
        // Generic selection handling during "Select objects:" prompts.
        let input = match self.preprocess_selection(input, quoted_prefix_len.is_some()) {
            Ok(i) => i,
            Err(e) => return (Err(e), false),
        };
        match input {
            Some(i) => {
                // SIngle: the first selection that finds objects also ends the prompt.
                let single = self.select_single && matches!(&i, Input::Pick(hs) if !hs.is_empty());
                // Selection modes may turn a quoted group name into a pick.
                let quoted_prefix_len = quoted_prefix_len.filter(|_| matches!(i, Input::Text(_)));
                if let Err(e) = self.feed_with_quoted_name(Some(i), quoted_prefix_len) {
                    return (Err(e), true);
                }
                if single {
                    self.select_single = false;
                    if self.current_prompt().is_some_and(|p| p.accept.select)
                        && let Err(e) = self.feed(Some(Input::Enter))
                    {
                        return (Err(e), true);
                    }
                }
                (Ok(()), true)
            }
            // A selection mode or a window corner the prompt keeps for itself: the command got no selection yet.
            None => (Ok(()), false),
        }
    }

    fn preprocess_selection(&mut self, input: Input, quoted_name: bool) -> Result<Option<Input>> {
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
        // `_L`, `_ALL`, `_W`: the English name of an unquoted selection keyword, as scripts write it.
        let input = match input {
            Input::Text(t) if !quoted_name => Input::Text(t.trim().strip_prefix('_').map(str::to_string).unwrap_or(t)),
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
        if quoted_name {
            return Ok(Some(input));
        }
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
                    let hs = self.drag_window_hits(pw.corner, p)?;
                    return Ok(Some(Input::Pick(cmd::groups::expand(self, hs))));
                }
                match select::pick_in(&*self.pick_doc()?, &space, self.viewport_frozen(), p, ap) {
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
                    "all" => store.map(|s| {
                        let shown = select::Shown::new(d, frozen);
                        s.iter().filter(|e| shown.selectable(&space, e)).map(|e| e.handle).collect()
                    }),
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
                    return Ok(mode.select_in(&*self.pick_doc()?, &self.space(), self.viewport_frozen()).map(Input::Pick));
                }
            }
            Input::Keyword(k) if k == "Undo" => {
                mode.pts.pop();
            }
            // Enter ends a fence or polygon; with too few points the mode is dropped.
            Input::Enter => return Ok(mode.select_in(&*self.pick_doc()?, &self.space(), self.viewport_frozen()).map(Input::Pick)),
            Input::Cancel | Input::Pick(_) => return Ok(Some(input)),
            _ => self.echo("Invalid point."),
        }
        self.select_mode = Some(mode);
        Ok(None)
    }

    /// The coordinates a point given now is in.
    fn points_in(&self) -> Option<crate::running::PointsIn> {
        let st = self.state().ok()?;
        Some((st.uid, st.shown_drawing_id, st.edit_space()))
    }

    /// Whether the running command has points from another space of the drawing shown: the layout
    /// tab, MSPACE or PSPACE, or the Block Editor changed it while the command waited.
    /// In a space that is gone, the command refuses its points itself.
    pub(crate) fn points_left_behind(&self) -> bool {
        let Some(run) = &self.running else { return false };
        let waiting = self.point_mods.iter().any(|f| f.has_point()) || self.tracking.has_temporary();
        let mut kept = run.points_in.iter().chain(run.mods_in.as_ref().filter(|_| waiting)).peekable();
        if kept.peek().is_none() {
            return false;
        }
        self.points_in().is_some_and(|now| self.doc().is_ok_and(|d| d.space(&now.2).is_some()) && kept.any(|was| now.0 == was.0 && now != *was))
    }

    /// A point modifier now keeps a point in the space shown for the running command.
    pub(crate) fn note_modifier_space(&mut self) {
        let mods_in = self.points_in();
        if let Some(run) = &mut self.running {
            run.mods_in = mods_in;
        }
    }

    /// End the running command, whose points lie in another space ([`Self::points_left_behind`]).
    pub(crate) fn end_left_behind(&mut self) -> Result<()> {
        self.clear_point_modifiers();
        self.echo("The space changed since the last point was given; the command ended.");
        let nested = self.suspended.is_some();
        let r = self.feed(Some(Input::Cancel));
        self.lisp_paused_command_ended(nested);
        r
    }

    pub(crate) fn feed(&mut self, input: Option<Input>) -> Result<()> {
        self.feed_with_quoted_name(input, None)
    }

    fn feed_with_quoted_name(&mut self, input: Option<Input>, quoted_prefix_len: Option<usize>) -> Result<()> {
        // A text being typed in place is kept: ending the command would lose it.
        if input.as_ref().is_some_and(|i| *i != Input::Cancel)
            && self.points_left_behind()
            && self.editing_mtext().is_none()
            && self.text_editor().is_none()
        {
            return self.end_left_behind();
        }
        let point = matches!(input, Some(Input::Point(_) | Input::Deferred(_)));
        // An object selected before the command, or at its prompt (picked, or by a keyword such as
        // All), lies in a space too. So do those that Enter ends the selection of.
        let select = matches!(input, None | Some(Input::Pick(_) | Input::Text(_) | Input::Keyword(_) | Input::Enter));
        let base = if matches!(input, Some(Input::Point(_))) { self.current_prompt().and_then(|p| p.base) } else { None };
        let Some(mut run) = self.running.take() else { return Ok(()) };
        // Some commands (e.g. PEDIT) also accept the Undo keyword as plain text.
        if let Some(Input::Keyword(k) | Input::Text(k)) = &input
            && (k.trim().eq_ignore_ascii_case("u") || k.trim().eq_ignore_ascii_case("undo"))
            && run.machine.prompt(self).keywords.iter().any(|k| k == "Undo")
        {
            run.used_undo = true;
        }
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
                        self.set_last_point_with_height(*p, self.entered_height());
                        if self.suspended.is_none() {
                            self.last_point_vec = typed.map(|(v, place)| (place, v));
                        }
                    }
                    if self.suspended.is_none()
                        && let Some(b) = base.filter(|b| b.is_finite() && p.is_finite() && b.dist(*p) > 1e-12)
                    {
                        self.last_segment = Some((b, *p));
                    }
                    // A temporary tracking point (TT) serves one point.
                    self.tracking.release_temporary();
                }
                let previous = std::mem::replace(&mut self.quoted_name_prefix_len, quoted_prefix_len);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.machine.input(self, i)));
                self.quoted_name_prefix_len = previous;
                match r {
                    Ok(r) => r,
                    Err(_) => Err(EngineError::Internal(run.id.clone(), "panic".into())),
                }
            }
            // A command starts with no modifiers pending.
            None => {
                self.clear_point_modifiers();
                if self.suspended.is_none() {
                    self.tracking.release_temporary();
                }
                run.machine.begin(self)
            }
        };
        // An internal error puts the drawing back, so no copies are left to report on.
        let left_out = std::mem::take(&mut self.groups_left_out);
        if !matches!(step, Err(EngineError::Internal(..)))
            && let Some(note) = cmd::groups::left_out_note(left_out)
        {
            self.echo(note);
        }
        // Redraw what the command has added so far (LINE adds a segment per point), not only when it ends.
        if let Ok(st) = self.state_mut()
            && !Arc::ptr_eq(&run.before, &st.doc)
        {
            st.revision += 1;
        }
        match step {
            Ok(Step::Continue) => {
                // A command that changes the space itself knows what its points mean there.
                let taken = point || (select && run.machine.holds_object());
                let held = (taken || run.points_in.is_some()) && run.machine.holds_point();
                run.points_in = if held { self.points_in() } else { None };
                self.running = Some(run);
                Ok(())
            }
            Ok(Step::Done) => {
                let seed = run.started.handseed;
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
                // Restore and end the command, on the drawing it started in.
                self.lisp_host_ends(self.suspended.is_some());
                if let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.doc_uid) {
                    st.restore_drawing(run.started.clone());
                }
                self.echo(format!("Internal error in {id}: {m}"));
                self.resume_suspended();
                Err(EngineError::Internal(id, m))
            }
            Err(e) => {
                // Invalid input: report and keep prompting (AutoCAD re-prompts).
                self.refuse(e.to_string());
                self.running = Some(run);
                Ok(())
            }
        }
    }

    /// End a command: every way out of one comes through here. The passes after a command
    /// (constraints, associativity, groups) can panic like the command itself; a panic restores
    /// the drawing as it was before the command, as a panic in its `input` does.
    fn finish(&mut self, run: Running, cancelled: bool) {
        let (id, started, selection, doc_uid) = (run.id.clone(), run.started.clone(), run.selection_before.clone(), run.doc_uid);
        if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.finish_guarded(run, cancelled))) {
            self.hatch_scale_xy = None;
            if let Some(st) = self.docs.iter_mut().find(|d| d.uid == doc_uid) {
                st.restore_drawing(started);
                st.selection = selection;
            }
            self.echo(format!("Internal error in {id}: {}", crate::guard::message(&*p)));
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
            && let Err(e) = self.refuse_non_finite_since(&run.started, &run.before, &run.selection_before, &run.id)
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
        // The Block Editor's drawing and the one behind it share handles, so a selection of the one
        // is not put back in the other.
        let left = self.docs.iter().any(|d| d.uid == run.doc_uid && d.shown_drawing_id != run.drawing);
        if cancelled
            && !left
            && let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.doc_uid)
        {
            let space = st.edit_space();
            let mut kept = run.selection_before.clone();
            kept.retain(|h| st.doc.space_of(*h).as_ref() == Some(&space));
            st.selection = kept;
        }
        // The Block Editor was opened or closed meanwhile: the drawing shown is not the one the
        // command changed, and has its own Undo and Redo.
        if cancelled && left {
            self.pending_window = None;
            if self.suspended.is_none()
                && (host || !self.lisp_groups_undo())
                && find_command(&run.id).is_some_and(|c| c.undoable)
                && let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.doc_uid)
            {
                let label = find_command(&run.id).map_or("Command", |c| c.label).to_string();
                st.push_host_undo(run.drawing, Snapshot { label, doc: run.before, selection: run.selection_before });
            }
            if host {
                self.lisp_rebase();
            }
            return;
        }
        // A command outside undo that changed the drawing (UNDO, which swapped it for an earlier
        // one) records no undo step, as in `execute`.
        if find_command(&run.id).is_some_and(|c| !c.undoable) && self.state().is_ok_and(|st| !Arc::ptr_eq(&run.started, &st.doc)) {
            self.pending_window = None;
            return;
        }
        self.pending_window = None;
        self.select_mode = None;
        let label = find_command(&run.id).map(|c| c.label).unwrap_or("Command");
        if let Some(m) = cmd::blocks::refedit::after_command(self, &run.started, &run.id) {
            self.echo(m);
        }
        self.after_command(Some(&run.started), Some(run.doc_uid), true, &run.id);
        // The passes above can leave what the command did not: a dimension's cached measurement
        // with DIMLFAC applied can overflow. As in `execute`, the check runs on the drawing the
        // command leaves behind (a no-op when the first check already put the drawing back). Both
        // checks look for the command's bad objects since the drawing it opened on, and go back to
        // the undo baseline, not to that drawing: an edit a program made meanwhile (`execute`
        // advances the baseline) is accepted work and stays, unless the baseline holds a bad object.
        if find_command(&run.id).is_some_and(|c| c.undoable)
            && let Err(e) = self.refuse_non_finite_since(&run.started, &run.before, &run.selection_before, &run.id)
        {
            self.echo(e.to_string());
        }
        // Commands whose internal Undo mutates the drawing back in place (LINE, PLINE, LENGTHEN,
        // TEXTEDIT, PEDIT, DIMCONTINUE/DIMBASELINE) leave a fresh Arc matching `run.before` apart
        // from handle-seed fields (the shared `handle_floor` stays raised). Put `run.before` back
        // so no phantom undo step is pushed, REDO survives and clean drawings stay clean.
        if run.used_undo
            && let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.doc_uid)
            && !Arc::ptr_eq(&run.before, &st.doc)
            && same_except_seed(&st.doc, &run.before)
        {
            if !Arc::ptr_eq(&st.doc, &st.saved) {
                // Only the allocation seeds differ, so existing INSERT record names still hold.
                st.doc = run.before.clone();
                st.follow_block_copies();
            }
            if host {
                self.lisp_rebase();
            }
            return;
        }
        // A transparent command's changes belong to the command it ran inside, and a command a
        // LISP routine ran belongs to the routine's single undo step (the routine keeps it for U
        // inside it).
        if self.suspended.is_some() || (self.lisp_groups_undo() && !host) {
            if self.state().is_ok_and(|st| st.uid == run.doc_uid)
                && let Ok(st) = self.state_mut()
                && !Arc::ptr_eq(&run.before, &st.doc)
            {
                st.revision += 1;
                if self.suspended.is_none() {
                    self.lisp_record_step(Snapshot { label: label.to_string(), doc: run.before, selection: run.selection_before });
                }
            }
            return;
        }
        if let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.doc_uid)
            && !Arc::ptr_eq(&run.before, &st.doc)
        {
            let dup = st.undo.last().is_some_and(|last| Arc::ptr_eq(&last.doc, &run.before) && last.selection == run.selection_before);
            if dup {
                st.redo.clear();
            } else {
                st.push_undo(Snapshot { label: label.to_string(), doc: run.before, selection: run.selection_before });
                st.revision += 1;
            }
        }
        // The routine's own undo step starts after the command it was started in.
        if host {
            self.lisp_rebase();
        }
    }

    /// The post-command passes, in order, run after every command — by [`Session::execute`] and
    /// when an interactive command finishes — so their edits land in the command's own undo step:
    /// group membership is pruned, constraints are inferred, purged and re-solved, and
    /// associative dimensions, hatches and room labels follow their sources. A new pass is added here, once.
    ///
    /// `before` is the drawing the command started from; `uid` (when known) is the document it
    /// started in, so associativity is not applied across a document switch; `ok` is false for a
    /// failed or non-undoable programmatic command, which skips the constraint pass; `id` is the
    /// command.
    pub(super) fn after_command(&mut self, before: Option<&Arc<Drawing>>, uid: Option<u64>, ok: bool, id: &str) {
        let scale_xy = self.hatch_scale_xy.take();
        #[cfg(test)]
        crate::guard::tests::panic_if_armed();
        if before.is_some_and(|b| self.state().is_ok_and(|st| only_lineweight_display_changed(b, &st.doc))) {
            return;
        }
        cmd::groups::after_command(self, before);
        cmd::constraints::after_command(self, before, ok);
        assoc::after_command_with_scale(self, before, uid, scale_xy.as_ref());
        cmd::blocks::roomtag::after_command(self, before, uid);
        // Last, so that what the passes above removed counts too.
        cmd::blocks::purge::after_command(self, before, uid, id);
    }

    fn resume_suspended(&mut self) {
        if let Some(outer) = self.suspended.take() {
            self.echo(format!("Resuming {} command.", outer.id.to_ascii_uppercase()));
            self.running = Some(outer);
            let mut pending = std::mem::take(&mut self.suspended_input);
            // Points given in another drawing or space do not come back; a typed selection mode
            // starts over. Neither does the point they were measured from, nor a `'CAL` value
            // meant to complete any of them (a window corner, the point of a modifier that still
            // waits for it, a modifier with no point yet): it would be taken as a pick of its own.
            if pending.space != self.pick_space() {
                if !pending.point_mods.is_empty() || pending.window.is_some() || pending.select_mode.is_some() {
                    self.cal_answer = None;
                }
                pending.point_mods.clear();
                pending.point_mod_fallbacks.clear();
                pending.window = None;
                if let Some(mode) = &mut pending.select_mode {
                    mode.pts.clear();
                }
            }
            self.restore_last_point(&pending);
            self.point_mods = pending.point_mods;
            self.point_mod_fallbacks = pending.point_mod_fallbacks;
            self.pending_window = pending.window;
            self.select_mode = pending.select_mode;
            self.select_single = pending.select_single;
        } else if self.running.is_none() {
            // Every way out of a command comes here; the one that ended may have started another.
            self.lisp_command = false;
        }
    }

    /// The points given to a transparent command are not what `@` is measured from after it, unless
    /// it leaves the drawing or space they were given in.
    fn restore_last_point(&mut self, pending: &PendingInput) {
        if let Some((p, z)) = pending.last_point
            && pending.space == self.pick_space()
        {
            self.last_point = p;
            self.last_point_z = z;
        }
    }

    /// Where a picked point lands: the document, the drawing the Block Editor has on show in it,
    /// its tab and the MSPACE viewport entered, and how many space switches have been made
    /// ([`Session::space_switches`]): a round trip to the same space is not the same stay in it.
    pub(crate) fn pick_space(&self) -> Option<(u64, u64, Space, Option<Handle>, u64)> {
        let st = self.state().ok()?;
        Some((st.uid, st.editor_epoch, st.space.clone(), st.active_viewport().map(|(h, _)| h), self.space_switches))
    }

    /// How many point modifiers are pending, with those of the command a transparent one runs inside.
    pub(crate) fn pending_mods(&self) -> usize {
        self.suspended_input.point_mods.len() + self.point_mods.len()
    }

    /// Take what is pending at the prompt, for the transparent command `id` to run inside it.
    fn take_pending_input(&mut self, id: &str) -> PendingInput {
        // ID and DIST leave a point for `@`; what is already pending still comes first.
        let sets_last_point = matches!(id, "id" | "dist");
        let has_points = self.pending_window.is_some() || self.select_mode.is_some() || self.point_mods.iter().any(|f| f.has_point());
        PendingInput {
            space: self.pick_space(),
            last_point: (has_points || !sets_last_point).then_some((self.last_point, self.last_point_z)),
            point_mods: std::mem::take(&mut self.point_mods),
            point_mod_fallbacks: std::mem::take(&mut self.point_mod_fallbacks),
            window: self.pending_window.take(),
            select_mode: self.select_mode.take(),
            select_single: std::mem::take(&mut self.select_single),
        }
    }

    /// Cancel the running command (Esc). With no command, clears the selection. Inside a
    /// transparent command, cancels it and the command it interrupted.
    pub fn cancel(&mut self) {
        self.clear_point_modifiers();
        // Esc stops a LISP routine waiting for input, and the command it paused in.
        if self.lisp_waiting() {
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
                let pending = std::mem::take(&mut self.suspended_input);
                self.restore_last_point(&pending);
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

    /// The settings dialog the running command waits on ([`Interactive::settings_dialog`]): the
    /// UI shows it, and answers Enter when it closes.
    pub fn settings_dialog(&self) -> Option<&'static str> {
        self.running.as_ref().and_then(|r| r.machine.settings_dialog())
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
            (None, Some(_)) if self.points_left_behind() => (Vec::new(), Vec::new()),
            (None, Some(r)) => (r.machine.preview(self, cursor), r.machine.preview_objects(self, cursor)),
            (None, None) => (Vec::new(), Vec::new()),
        };
        if !out.is_empty() {
            common.color = cadcraft_doc::color::Color::True(cadcraft_doc::color::Rgb(0x2f, 0x6b, 0xff));
        }
        out.extend(kinds.into_iter().map(|k| Entity { handle: Handle(0), common: common.clone(), kind: k }));
        self.preview_paper_lfac(&mut out);
        out
    }

    /// A preview has no stored handle, so the renderer measures it as in model space. In paper
    /// space, give a previewed dimension the factor a negative DIMLFAC applies there, as an
    /// override on the preview copy.
    fn preview_paper_lfac(&self, ents: &mut [Entity]) {
        let Ok(d) = self.doc() else { return };
        if !self.space().is_paper() {
            return;
        }
        for e in ents {
            let cadcraft_doc::EntityKind::Dimension(dm) = &mut e.kind else { continue };
            let st = d.dim_style(&dm.style).cloned().unwrap_or_default().with_overrides(&dm.overrides);
            if st.linear_factor < 0.0 {
                // Drop other spellings of DIMLFAC, so this one is the value applied.
                dm.overrides.retain(|k, _| cadcraft_doc::DimStyle::field_name(k) != Some("linearFactor"));
                dm.overrides.insert("linearFactor".into(), st.linear_factor_in(true).into());
            }
        }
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
        let parts = self.running.as_ref().filter(|_| !self.points_left_behind())?.machine.highlight_all(self, cursor)?;
        let d = self.doc().ok()?;
        Some(parts.into_iter().filter_map(|(h, k)| Some(Entity { handle: h, common: d.entity(h)?.common.clone(), kind: k })).collect())
    }

    /// What the drawing area shows in place of the drawing while a command runs (DVIEW's preview
    /// set, see [`Interactive::display_only`]), also while a transparent command interrupts it.
    /// `None`: the drawing.
    pub fn display_only(&self) -> Option<DisplayOnly> {
        [&self.running, &self.suspended].into_iter().flatten().find_map(|r| r.machine.display_only(self))
    }

    /// The drawing the drawing area shows: the one being edited, unless the running command shows
    /// another in its place ([`Interactive::shown_doc`]), also while a transparent command
    /// interrupts it.
    pub fn shown_doc(&self) -> Result<Arc<Drawing>> {
        match [&self.running, &self.suspended].into_iter().flatten().find_map(|r| r.machine.shown_doc(self)) {
            Some(d) => Ok(d),
            None => Ok(self.state()?.doc.clone()),
        }
    }

    /// The state of LAYWALK while it runs, for its window; `None` also while a transparent
    /// command interrupts it.
    pub fn layer_walk(&self) -> Option<crate::LayerWalk> {
        self.running.as_ref()?.machine.layer_walk(self)
    }

    /// Show `chosen` (lower-case layer names) and the `held` layers in the running LAYWALK.
    pub fn set_layer_walk(&mut self, chosen: Option<std::collections::HashSet<String>>, held: std::collections::HashSet<String>) {
        if let Some(mut r) = self.running.take() {
            r.machine.set_layer_walk(self, chosen, held);
            self.running = Some(r);
        }
    }

    /// Tell the waiting commands, the running one and the one a transparent command interrupts, that
    /// a program's edit changed the drawing ([`Interactive::doc_edited`]).
    /// `uid` is the drawing that was edited: only the commands of the drawing on show hear of it.
    pub(super) fn notify_doc_edited(&mut self, uid: u64) {
        if !self.state().is_ok_and(|st| st.uid == uid) {
            return;
        }
        if let Some(mut r) = self.running.take() {
            if r.doc_uid == uid {
                r.machine.doc_edited(self);
            }
            self.running = Some(r);
        }
        if let Some(mut r) = self.suspended.take() {
            if r.doc_uid == uid {
                r.machine.doc_edited(self);
            }
            self.suspended = Some(r);
        }
    }

    /// The active command's preview as a transform of existing objects (see
    /// [`Interactive::drag`]), with its extra rubber-band geometry as entities.
    pub fn drag(&self, cursor: Vec2) -> Option<(Drag, Vec<Entity>)> {
        let r = self.running.as_ref().filter(|_| !self.points_left_behind())?;
        let d = r.machine.drag(self, cursor)?;
        let common = self.current_common();
        let extra = d.extra.iter().map(|k| Entity { handle: Handle(0), common: common.clone(), kind: k.clone() }).collect();
        Some((d, extra))
    }
    /// The running IMAGEADJUST ([`Interactive::image_adjust`]), also while a transparent command
    /// (`'ZOOM`) holds it up.
    pub fn image_adjust(&self) -> Option<crate::ImageAdjust> {
        let mut a = [&self.running, &self.suspended].into_iter().flatten().find_map(|r| r.machine.image_adjust())?;
        // Another command can change the images meanwhile (a transparent one, the control channel).
        a.shared = crate::ImageSettings::common(self, &a.images).unwrap_or_default();
        Some(a)
    }

    /// Change what the running IMAGEADJUST has set; nothing without one.
    pub fn set_image_adjust(&mut self, set: crate::ImageSettings) {
        // As in the array window: the value the frames are working out comes first.
        self.lisp_settle_answer();
        if let Some(r) = self.running.as_mut() {
            r.machine.set_image_adjust(set);
        }
    }

    /// Finish the running IMAGEADJUST and keep its values: `Ok(true)` when the command ended,
    /// `Ok(false)` when there is none or it is still asking for images.
    pub fn commit_image_adjust(&mut self) -> Result<bool> {
        self.lisp_settle_answer();
        if !self.running.as_ref().and_then(|r| r.machine.image_adjust()).is_some_and(|a| !a.images.is_empty()) {
            return Ok(false);
        }
        self.feed(Some(Input::Keyword("eXit".into())))?;
        Ok(self.running.is_none())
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

/// Whether `a` and `b` are equal apart from handle allocation seeds (`handseed` and `passed_over`;
/// `handle_floor` is already ignored by [`Drawing`]'s `PartialEq`).
fn same_except_seed(a: &Drawing, b: &Drawing) -> bool {
    #[cfg(test)]
    REVERSAL_CHECKS.set(REVERSAL_CHECKS.get() + 1);
    if a.model.len() != b.model.len()
        || a.layouts.len() != b.layouts.len()
        || a.blocks.len() != b.blocks.len()
        || a.header != b.header
        || a.model != b.model
    {
        return false;
    }
    if a.handseed == b.handseed && a.passed_over == b.passed_over {
        return a == b;
    }
    let mut a = a.clone();
    a.handseed = b.handseed;
    a.passed_over = b.passed_over.clone();
    a == *b
}

#[cfg(test)]
thread_local! {
    static REVERSAL_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn ordinary_move_does_not_compare_the_drawing() {
    let mut s = Session::new();
    s.script("LINE 0,0 10,0\n\n").unwrap();
    let checks = REVERSAL_CHECKS.get();
    s.script("MOVE 5,0  D 0,1\n").unwrap();
    let cadcraft_doc::EntityKind::Line(line) = &s.doc().unwrap().model.iter().next().unwrap().kind else { panic!() };
    assert_eq!(line.a.y, 1.0);
    assert_eq!(REVERSAL_CHECKS.get(), checks);
}

/// Whether LWDISPLAY is all that differs. It only changes what is shown, so no pass after a command
/// may answer it by changing the drawing, such as by solving constraints that were loaded unmet.
fn only_lineweight_display_changed(before: &Drawing, after: &Drawing) -> bool {
    let was = before.header.vars.get("LWDISPLAY");
    if was == after.header.vars.get("LWDISPLAY") {
        return false;
    }
    let mut same = after.clone();
    match was {
        Some(v) => same.header.vars.insert("LWDISPLAY".into(), v.clone()),
        None => same.header.vars.remove("LWDISPLAY"),
    };
    same == *before
}
