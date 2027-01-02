use super::{EngineError, Input, Result, Session, Value, Vec2, Vec3, cmd, lisp, prompt, snap, units};
use crate::{EnteredZ, PointHeight};

impl Session {
    /// Process one line typed at the command line (Enter pressed). Spaces separate inputs as in a
    /// script line (see [`Session::script`]), so `MOVE L  0,0 5,5` ends the selection with the
    /// second space and `ERASE L ` with the trailing one. Input after the command ends is ignored.
    pub fn cmdline(&mut self, text: &str) -> Result<()> {
        // The line is typed at the prompt that follows the value the frames are working out.
        self.lisp_settle_answer();
        let t = text.trim_end_matches(['\r', '\n']);
        // At a free-text prompt, a closed quoted name can be followed by more answers.
        // Otherwise spaces are literal and the line is one input.
        if let Some(p) = self.current_prompt()
            && p.accept.text
            && !p.accept.point
            && !p.accept.number
        {
            if p.quoted_name && !self.program_input && quoted_name_has_answers(t.trim_start()) {
                return self.input_line(t.trim_start(), false);
            }
            return self.typed(t);
        }
        // At `Command:` leading blanks before a command name are not Enter (`" LINE"` from the
        // control channel starts LINE); a line of only blanks still is.
        let t = if self.running.is_none() && !t.trim().is_empty() { t.trim_start() } else { t };
        self.input_line(t, false)
    }

    /// Whether Space with `typed` on the command line types a space instead of submitting: at a
    /// free-text prompt, or inside an unclosed parenthesised LISP expression where the command
    /// line evaluates one.
    pub fn space_is_text(&self, typed: &str) -> bool {
        if self.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point && !p.accept.number) {
            return true;
        }
        if self.takes_quoted_names() && typed_names(typed, false).open {
            return true;
        }
        if self.takes_quoted_name() && matches!(one_name(typed.trim_start()), OneName::Open) {
            return true;
        }
        let accepts_lisp = match self.current_prompt() {
            None => self.lisp_prompt().is_none(),
            Some(p) => !p.accept.text && self.lisp_prompt().is_none() && !self.lisp_groups_undo(),
        };
        let rest = if self.running.is_none() { typed.trim_start() } else { typed };
        accepts_lisp && matches!(lisp_token_end(rest), Some(None))
    }

    /// Whether the running command asks for names, which may be typed in double quotes.
    fn takes_quoted_names(&self) -> bool {
        self.current_prompt().is_some_and(|p| p.quoted_names)
    }

    /// Whether the running command asks for one name, which may be typed in double quotes.
    fn takes_quoted_name(&self) -> bool {
        self.current_prompt().is_some_and(|p| p.quoted_name)
    }

    /// One line of input: each space ends an input and an empty input (two spaces in a row, a
    /// trailing space, an empty line) is Enter, which at `Command:` repeats the last command. In a
    /// script, a free-text prompt (TEXT/MTEXT contents, a LISP `(getstring T)` or `getfiled`) takes
    /// the rest of the line, a prompt with keywords still splits so `I 15` reaches the keyword and the value, and the line goes on
    /// after its command ends; at the command line the rest after the command ends is ignored.
    fn input_line(&mut self, line: &str, script: bool) -> Result<()> {
        let mut rest = line;
        let mut first = true;
        loop {
            // A script's next input goes to what the routine an earlier one started waits for, or
            // comes after that routine: carry it on first, as the window's frames would.
            if script {
                self.lisp_run_until_input();
            } else {
                self.lisp_settle_answer();
            }
            // A script line that answers a LISP prompt for a whole line of text (`(getstring T)`)
            // is that text, as at a CAD prompt for free text and as the command line takes it.
            if script && self.lisp_takes_line() {
                return self.typed(rest);
            }
            if self.running.is_none() {
                if !script && !first {
                    return Ok(());
                }
                // `cmd {json}`: programmatic call with parameters.
                if let Some((name, json)) = rest.trim().split_once(' ')
                    && json.trim_start().starts_with('{')
                {
                    let params: Value =
                        serde_json::from_str(json.trim()).map_err(|e| EngineError::BadParams { cmd: name.into(), msg: e.to_string() })?;
                    let id = cmd::resolve_alias(&name.to_ascii_lowercase());
                    let r = self.execute(&id, &params)?;
                    if !r.is_null() {
                        self.echo_result(&id, r);
                    }
                    return Ok(());
                }
            } else if script
                && self
                    .current_prompt()
                    .is_some_and(|p| p.accept.text && !p.accept.point && !p.accept.number && (p.keywords.is_empty() || p.whole_line))
                // A name in quotes ends at its closing quote: more after it is the next input. Trailing
                // blanks alone are not, as after a name without quotes.
                && !(self.takes_quoted_name() && quoted_name_has_answers(rest))
            {
                return self.typed(rest);
            }
            first = false;
            let (tok, more) = if self.takes_quoted_names() {
                next_name(rest)
            } else if self.takes_quoted_name() {
                next_one_name(rest)
            } else {
                next_token(rest)
            };
            if self.running.is_some() || self.lisp_prompt().is_some() {
                self.typed(tok)?;
            } else if tok.trim().is_empty() {
                self.input(Input::Enter)?;
            } else if lisp_expression(tok) {
                // `(expression)` or `!variable` at Command: evaluates LISP and shows the value.
                let src = tok.trim().strip_prefix('!').unwrap_or(tok.trim()).to_string();
                if let Err(e) = self.lisp_eval(&src, true, false, Vec::new()) {
                    self.echo(e.to_string());
                }
            } else {
                self.start(tok)?;
            }
            match more {
                Some(more) => rest = more,
                None => return Ok(()),
            }
        }
    }

    /// Echo what a typed `cmd {json}` call of command `id` returned. With no file system a
    /// plotted or exported file comes back as base64 `data`, which a person can't use: the
    /// history leaves it out and says how to get a download instead (#134).
    fn echo_result(&mut self, id: &str, mut r: Value) {
        let file = self.no_file_system && matches!(id, "plot" | "-plot" | "exportpdf" | "publish" | "pdfbook" | "export");
        let hidden = file && leave_out_data(&mut r);
        self.echo(r.to_string());
        if hidden {
            self.echo("The file is not shown here. To get it as a file, add \"path\" with a file name.".to_string());
        }
    }

    /// One token typed while a command runs.
    pub(crate) fn typed(&mut self, t: &str) -> Result<()> {
        self.typed_token(t, true)
    }

    /// One token typed while a command runs; `lisp` evaluates a LISP expression first. The value
    /// of that expression is the answer, so it comes back with `lisp` off: re-evaluating it would
    /// let `(setq q "!q")` evaluate itself forever and overflow the stack (#1920).
    fn typed_token(&mut self, t: &str, lisp: bool) -> Result<()> {
        let Some(prompt) = self.current_prompt() else { return Ok(()) };
        let tt = t.trim();
        if tt.is_empty() {
            return self.input(Input::Enter);
        }
        // A name in quotes is literal. Keep the outside prefix separate for commands that use it.
        if prompt.quoted_name
            && lisp
            && !self.program_input
            && let OneName::Closed { prefix, name, end } = one_name(tt)
            && end == tt.len()
        {
            return self.input_with_quoted_name(Input::Text(format!("{prefix}{name}")), Some(prefix.len()));
        }
        // FROM, M2P, point filters, `<a` (before `'`: `'_from` is a modifier).
        if let Some(r) = self.typed_modifier(&prompt, tt) {
            return r;
        }
        // Transparent command.
        if tt.starts_with('\'') {
            return self.start(tt);
        }
        // A LISP expression typed at a command's prompt: its value is the answer, so it runs to
        // the end first, with a short allowance (the interface waits for it).
        // Not at a free-text prompt: there the text is the answer (CAL takes "(3+4)*2").
        if lisp && lisp_expression(tt) && !prompt.accept.text && self.lisp_prompt().is_none() && !self.lisp_groups_undo() {
            let src = tt.strip_prefix('!').unwrap_or(tt).to_string();
            let v = match self.lisp_eval_answer(&src) {
                Ok(Some(Ok(v))) => v,
                Ok(_) => return Ok(()),
                Err(e) => {
                    self.echo(e.to_string());
                    return Ok(());
                }
            };
            return self.lisp_answer(v);
        }
        // At "Select objects" prompts the selection modes (Previous, Last, ALL) win over a command
        // keyword sharing the letter (HATCH's "picK internal point" against `P`). A word typed with
        // the Greek keyboard layout active is read by its keys there too: Λ is Last at COUNT's prompt,
        // not List.
        let selection_mode = prompt.accept.select && {
            let word = tt.strip_prefix('_').unwrap_or(tt);
            let keys = crate::keyboard::latin_keys(word).unwrap_or_else(|| word.to_ascii_lowercase());
            matches!(keys.as_str(), "all" | "l" | "last" | "p" | "previous")
        };
        // A Greek word that is an existing name at a prompt that takes one is that name, in any case:
        // ΣΟΛΙΔ is also the keys of Solid. So is a word with the Turkish İ or ı: SOLİD is a pattern
        // of that name, loaded or carried by a hatch in the drawing, before it is Solid.
        let existing = if matches!(prompt.picker, Some(crate::Picker::HatchPattern(_))) {
            crate::keyboard::greek_fold(tt)
                .and_then(|_| cmd::hatch::pattern_named(tt))
                .or_else(|| self.doc().ok().and_then(|d| cmd::hatch::turkish_pattern_named(d, tt)))
        } else if prompt.takes_block && self.running.as_ref().is_some_and(|r| r.id == "roomtag") {
            self.try_doc().and_then(|d| cmd::blocks::block_entry(d, tt)).map(|(key, _)| key.clone()).or_else(|| self.greek_block_name(tt))
        } else if prompt.takes_block {
            self.layout_block_name(tt)
        } else {
            None
        };
        if let Some(name) = existing {
            return self.input(Input::Text(name));
        }
        // A leading underscore asks for a keyword by its English name, whatever the interface
        // language (`_M`, `_Yes`): scripts and LISP routines write them that way. (Snap
        // overrides such as `_cen` were taken above.)
        if !selection_mode
            && let Some(k) = prompt.match_keyword(tt).or_else(|| tt.strip_prefix('_').and_then(|r| prompt.match_keyword(r)))
            && !(prompt.accept.number && tt.parse::<f64>().is_ok())
        {
            return self.input(Input::Keyword(k));
        }
        // A name in quotes is that name, never a keyword or a point. Quotes that don't hold one are
        // read as typed, as without this: that uses the prompt up, so what follows on the line does
        // not answer it (a blank would take the default, which is every name at PURGE).
        if prompt.quoted_names
            && let Some(names) = quoted_names(tt)
        {
            return self.input(Input::Text(names));
        }
        if prompt.accept.point {
            self.note_tilted_ucs();
            // `x,y` names no Z. A relative point has the last point's and `*x,y` is on the world's
            // plane, also when that Z is 0.
            let has_z = tt.trim_start().starts_with(['@', '*']) || tt.split(',').count() == 3;
            // A displacement is typed as the vector, not as a place the UCS origin is added to.
            if prompt.displacement
                && self.point_mods.is_empty()
                && let Some(v) = self.parse_typed_displacement(tt)
            {
                let at = self.parse_typed_point3(tt, self.last_point3());
                self.point_typed = Some((v, at.map_or(v, Vec3::xy)));
                self.point_z = at.filter(|p| has_z || p.z != 0.0).map(|p| typed_z(tt, p.z, self.last_height()));
                let r = self.input(Input::Point(v));
                self.point_z = None;
                self.point_typed = None;
                return r;
            }
            let mut last = self.last_point3();
            // An offset to the second point of `getdist` is level with the first, which isn't LASTPOINT.
            // `@` alone is no offset: it is LASTPOINT itself, with its own Z.
            let offset = tt.chars().any(|c| !matches!(c, '@' | '*') && !c.is_whitespace());
            if let Some(z) = self.lisp_dist_z().filter(|_| offset) {
                last.z = z;
            }
            if let Some(p) = self.parse_typed_point3(tt, last) {
                self.last_polar = prompt::parse_polar_text(tt, &self.angle_settings());
                self.point_z = (has_z || p.z != 0.0).then(|| typed_z(tt, p.z, self.last_height()));
                self.point_typed = self.parse_typed_displacement(tt).map(|v| (v, p.xy()));
                let r = self.input(Input::Point(p.xy()));
                self.point_z = None;
                self.point_typed = None;
                return r;
            }
            // Direct distance entry along the tracking path the cursor is on, from the point it
            // comes from (an acquired or temporary tracking point needs no base point).
            if let Some(dist) = units::parse_distance(tt).filter(|_| !prompt.accept.number)
                && let Some((from, dir)) = self.tracking.last.as_ref().filter(|t| t.point.near(self.cursor, 1e-9)).and_then(|t| t.along())
            {
                return self.input_distance_point(from + dir * dist);
            }
            // Direct distance entry along the rubber band.
            if let (Some(base), Some(dist)) = (prompt.base, units::parse_distance(tt))
                && !prompt.accept.number
            {
                let mut c = self.cursor;
                if self.settings.orthomode && !prompt.corner {
                    c = snap::iso::constrain(&self.drafting_settings(), base, c);
                }
                let dir = (c - base).normalized();
                let dir = if dir == Vec2::ZERO { Vec2::X } else { dir };
                return self.input_distance_point(base + dir * dist);
            }
        }
        self.input(Input::Text(tt.to_string()))
    }

    /// An ordinary distance input can answer a LISP prompt while TK waits underneath it.
    fn input_distance_point(&mut self, p: Vec2) -> Result<()> {
        let input = Input::Point(p);
        if self.lisp_prompt().is_some() {
            return self.input(input);
        }
        self.with_tracking_distance_height(|s| s.input(input))
    }

    /// Answer the running command's prompt with the value of a LISP expression typed at it.
    pub(crate) fn lisp_answer(&mut self, v: lisp::value::Value) -> Result<()> {
        match v {
            lisp::value::Value::Nil => Ok(()),
            lisp::value::Value::Int(i) => self.typed_token(&i.to_string(), false),
            lisp::value::Value::Real(r) => self.typed_token(&format!("{r}"), false),
            lisp::value::Value::Str(s) => self.typed_token(&s, false),
            other => match other.as_point() {
                Some(point) => self.input_lisp_point(point, other.iter().nth(2).is_some()),
                None => {
                    self.echo(format!("Invalid input: {}", lisp::value::to_text(&other, true)));
                    Ok(())
                }
            },
        }
    }

    /// Give the running command a point from LISP. It is in the current UCS, as typed coordinates
    /// are, and keeps its Z, as a typed `x,y,z` does. `as_point` fills in zero for a list of two
    /// numbers, so the caller says whether the list had a third (`has_z`): without it the point is
    /// on the UCS plane but names no height ([`Session::point_height`] is `None`).
    pub(crate) fn input_lisp_point(&mut self, [x, y, z]: [f64; 3], has_z: bool) -> Result<()> {
        let (ucs, _) = self.typing_ucs();
        let z = Some(ucs.to_wcs3(Vec3::new(x, y, z)).z).filter(|z| z.is_finite());
        self.point_z = z.map(|z| PointHeight { entered: EnteredZ { z, given: has_z }, snap_fallback: false });
        let r = self.input(Input::Point(ucs.to_wcs(Vec2::new(x, y))));
        self.point_z = None;
        r
    }

    /// Run a script, as AutoCAD reads one: a space or a line end ends an input, and an empty
    /// input (two spaces in a row, a space at the end of a line, an empty line) is Enter. At
    /// free-text prompts spaces are part of the text. Lines starting with `;` are comments.
    ///
    /// A script cannot run a script: the SCRIPT command (or another `cmd {json}` call) inside a
    /// running one is refused, so two files that run each other cannot recurse until the stack dies.
    pub fn script(&mut self, text: &str) -> Result<()> {
        if self.in_script {
            return Err(EngineError::BadParams { cmd: "script".into(), msg: "a script is already running; nested scripts are not supported".into() });
        }
        self.in_script = true;
        // A script that a LISP routine started (`(command "_.script" …)`) feeds its own lines: they
        // are not the routine's input, so a command they start answers as from a script.
        let program_input = std::mem::replace(&mut self.program_input, false);
        let r = self.script_lines(text);
        self.program_input = program_input;
        // The routine the last input started or answered runs on too: with no window, nothing
        // would carry it on once the script returns.
        self.lisp_run_until_input();
        self.in_script = false;
        r
    }

    fn script_lines(&mut self, text: &str) -> Result<()> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for line in text.lines() {
            // Trailing spaces are inputs (Enter); other trailing whitespace (`\r`) is not.
            let line = line.trim_end_matches(|c: char| c.is_whitespace() && c != ' ');
            if line.trim_start().starts_with(';') {
                continue;
            }
            self.script_line_starts_new_command(line)?;
            self.input_line(line, true)?;
        }
        Ok(())
    }

    /// A script line whose first word names a command ends the LINE or PLINE the line before
    /// it left waiting at its next-point prompt (#2711): the command would otherwise eat the
    /// `circle …` line as more points. Only those prompts are answered this way — at them Enter
    /// only finishes geometry already entered, never takes a default or a selection — and only
    /// when the word cannot answer the prompt: a prompt keyword, a point and a number still go
    /// to the running command. A LISP routine that owns the input finishes first, as
    /// `input_line` would run it on before dispatching the line itself.
    fn script_line_starts_new_command(&mut self, line: &str) -> Result<()> {
        // A line starting with a blank already carries its own Enter in a script.
        if line.starts_with([' ', '\t']) {
            return Ok(());
        }
        self.lisp_run_until_input();
        if self.running.is_none() || self.lisp_prompt().is_some() || self.lisp_waiting() {
            return Ok(());
        }
        // A pending point modifier (TK tracking, FROM, a snap override, …) owns the next input:
        // an injected Enter would go to it — committing a tracked point as geometry, say —
        // instead of to LINE/PLINE, so leave the line to it exactly as at the prompt.
        if !self.point_mods.is_empty() {
            return Ok(());
        }
        let was = self.running.as_ref().map(|r| r.id.clone()).unwrap_or_default();
        if !matches!(was.as_str(), "line" | "pline") {
            return Ok(());
        }
        let Some(prompt) = self.current_prompt() else { return Ok(()) };
        if !prompt.accept.point
            || prompt.accept.select
            || prompt.accept.text
            || prompt.default.is_some()
            || prompt.picker.is_some()
            || prompt.takes_block
        {
            return Ok(());
        }
        let word = line.trim_start().split([' ', '\t']).next().unwrap_or("");
        if word.is_empty() || word.starts_with('\'') || lisp_expression(word) {
            return Ok(());
        }
        let name = word.trim_start_matches(['_', '.', '-']);
        if prompt.match_keyword(word).is_some() || prompt.match_keyword(name).is_some() {
            return Ok(());
        }
        // A snap override word answers the point prompt (`typed_modifier` takes it there), even
        // where the word is also a command (INSERT, CEN, END…): dispatching it as a command
        // would steal a point answer the running command is waiting for.
        if crate::pointmod::parse_snap(word).is_some() {
            return Ok(());
        }
        // Option words that are also commands (LINE's Close, prompts' Undo) stay answers to the
        // running command even where it does not offer them yet; they must not close the drawing
        // or undo in the middle of a script. `C` is Close's own letter at these prompts, and
        // `U` is Undo's command id, not only the word `undo`.
        let lower = name.to_ascii_lowercase();
        if lower == "c" || matches!(cmd::resolve_alias(&lower).as_str(), "u" | "undo" | "close" | "exit" | "quit") {
            return Ok(());
        }
        if self.parse_typed_point3(word, self.last_point3()).is_some() || word.parse::<f64>().is_ok() {
            return Ok(());
        }
        // A LISP-defined command (`c:NAME`) and a bare system variable name start a command at
        // the idle prompt too (`start_from` dispatches both), so they end LINE/PLINE here as well
        // instead of being typed into the open line as invalid points.
        let is_sysvar = !word.starts_with(['_', '.', '-']) && crate::sysvars::get(self, &name.to_ascii_uppercase()).is_some();
        if cmd::find_command(&cmd::resolve_alias(name)).is_none() && self.lisp_command(&lower).is_none() && !is_sysvar {
            return Ok(());
        }
        self.input(Input::Enter)?;
        // Enter ends LINE/PLINE here; cancel only the command just examined, never a successor
        // another command (a resumed routine) may have started in its place.
        if self.running.as_ref().is_some_and(|r| r.id == was) {
            self.cancel();
        }
        Ok(())
    }
}

/// Remove the base64 `data` of a file result: the result's own, and each sheet's or book's
/// (PUBLISH, PDFBOOK). True when there was any.
fn leave_out_data(r: &mut Value) -> bool {
    let take = |v: &mut Value| v.as_object_mut().is_some_and(|o| o.remove("data").is_some());
    let mut any = take(r);
    for key in ["sheets", "books"] {
        for one in r.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
            any |= take(one);
        }
    }
    any
}

/// Typed text that is LISP: `(expression)` or `!variable`.
fn lisp_expression(t: &str) -> bool {
    let t = t.trim();
    t.starts_with('(') || (t.starts_with('!') && t.len() > 1)
}

/// The next command-line input in `rest` and what follows it: up to a space or tab, except that
/// a LISP expression runs to its closing parenthesis (spaces, quoted strings and comments
/// inside it).
fn next_token(rest: &str) -> (&str, Option<&str>) {
    match lisp_token_end(rest) {
        Some(Some(end)) => {
            // As after any input, a space ends it and a trailing one is Enter.
            let more = rest.get(end..).filter(|m| !m.is_empty()).map(|m| m.strip_prefix([' ', '\t']).unwrap_or(m));
            (&rest[..end], more)
        }
        // Unbalanced: all of it (the reader reports the error).
        Some(None) => (rest, None),
        None => match rest.split_once([' ', '\t']) {
            Some((tok, more)) => (tok, Some(more)),
            None => (rest, None),
        },
    }
}

/// A list of names as typed at a prompt that asks for names ([`crate::Prompt::quoted_names`]).
#[derive(Default)]
struct TypedNames {
    /// The names without the quotes around them.
    text: String,
    /// Whether any name was in quotes.
    quoted: bool,
    /// Whether the last quote is still open.
    open: bool,
    /// Whether some pair of quotes holds nothing, a comma (the commands split a list at its
    /// commas, so it would name other objects), a space at either end (the commands trim a name,
    /// so it would name another one) or is followed by text that is not a comma.
    bad: bool,
    /// Whether some pair of quotes holds a comma: the part of `bad` that splitting the list would
    /// turn into other names.
    comma: bool,
    /// Where the input ended: the first space outside quotes.
    end: Option<usize>,
}

/// Reads names separated by commas, each of which may be in double quotes, up to the first space
/// outside them (`to_space`) or to the end. A quote inside a name (`3"pipe`) is part of it.
fn typed_names(typed: &str, to_space: bool) -> TypedNames {
    let mut out = TypedNames::default();
    let mut name_starts = true;
    // Where in `out.text` the name in the quotes last opened starts.
    let mut start = 0;
    // Whether the character before is the closing quote of a name.
    let mut closed = false;
    for (i, c) in typed.char_indices() {
        match c {
            '"' if out.open => {
                let name = &out.text[start..];
                out.open = false;
                closed = true;
                out.bad |= name.is_empty() || name.trim() != name;
            }
            _ if out.open => {
                out.comma |= c == ',';
                out.bad |= c == ',';
                out.text.push(c);
            }
            '"' if name_starts => {
                (out.open, out.quoted, name_starts) = (true, true, false);
                start = out.text.len();
            }
            ' ' | '\t' if to_space => {
                out.end = Some(i);
                break;
            }
            _ => {
                out.bad |= closed && c != ',';
                closed = false;
                name_starts = c == ',' || (name_starts && c.is_whitespace());
                out.text.push(c);
            }
        }
    }
    out
}

/// The names in `typed` without their quotes; `None` when none is in quotes, a quote is not
/// closed, or some quotes do not hold a name (see [`TypedNames::bad`]).
fn quoted_names(typed: &str) -> Option<String> {
    let names = typed_names(typed, false);
    (names.quoted && !names.open && !names.bad).then_some(names.text)
}

/// [`next_token`] where names are asked for: a space inside quotes belongs to the name. Quotes
/// that are never closed or hold a comma are ordinary characters, so a space in them ends the
/// input: kept together, `"a b,*"` would be a list with every name in it. Quotes that hold no name for another reason (a space at an end,
/// text right after them) stay together too, so that no part of them answers a prompt that is
/// still open after refusing the whole; the command gets them as typed.
fn next_name(rest: &str) -> (&str, Option<&str>) {
    let names = typed_names(rest, true);
    match names.end {
        _ if !names.quoted || names.open || names.comma => next_token(rest),
        Some(i) => (&rest[..i], rest.get(i + 1..)),
        None => (rest, None),
    }
}

/// One name in double quotes at the start of an input, as a prompt that takes one reads it
/// ([`crate::Prompt::quoted_name`]).
enum OneName<'a> {
    /// Not a name in quotes: read as typed.
    No,
    /// The quote is still open.
    Open,
    /// The prefix outside quotes, the literal name, and the byte offset past the closing quote.
    Closed { prefix: &'a str, name: &'a str, end: usize },
}

/// Reads the quoted name `typed` starts with, if it does: the quote comes first, or after `*` or
/// `name=`, and the next quote closes it at the end or before a space or tab. Spaces, commas and
/// backslashes between them belong to the name. An empty name, or one with a space at an end, is
/// read as typed.
fn one_name(typed: &str) -> OneName<'_> {
    let Some((before, after)) = typed.split_once('"') else { return OneName::No };
    let prefix = before.strip_prefix('*').unwrap_or(before);
    let names_it = prefix.strip_suffix('=').is_some_and(|n| !n.is_empty() && !n.contains([' ', '\t', '=']));
    if !(prefix.is_empty() || names_it) {
        return OneName::No;
    }
    let Some((name, rest)) = after.split_once('"') else { return OneName::Open };
    if name.is_empty() || name.trim() != name || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
        return OneName::No;
    }
    OneName::Closed { prefix: before, name, end: typed.len() - rest.len() }
}

/// Blanks after a quoted name are significant here only if another answer follows them.
fn quoted_name_has_answers(input: &str) -> bool {
    matches!(one_name(input), OneName::Closed { end, .. } if !input[end..].trim().is_empty())
}

/// [`next_token`] where one name is asked for: a name in quotes is one input, spaces and all.
fn next_one_name(input: &str) -> (&str, Option<&str>) {
    let OneName::Closed { end, .. } = one_name(input) else { return next_token(input) };
    let (token, rest) = input.split_at_checked(end).unwrap_or((input, ""));
    // As after any input, a space ends it and a trailing one is Enter.
    (token, (!rest.is_empty()).then(|| rest.get(1..).unwrap_or_default()))
}

/// For `rest` starting a parenthesised LISP form (`(…` or `!(…`), the byte offset past its
/// matching `)`, or `Some(None)` while it is still open; `None` when `rest` is not one.
fn lisp_token_end(rest: &str) -> Option<Option<usize>> {
    let lead = rest.len() - rest.trim_start_matches('!').len();
    let body = rest.get(lead..)?;
    if !body.starts_with('(') {
        return None;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut chars = body.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if in_str {
            match c {
                '\\' => {
                    chars.next();
                }
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            ';' if chars.peek().is_some_and(|(_, n)| *n == '|') => {
                chars.next();
                while let Some((_, bc)) = chars.next() {
                    if bc == '|' && chars.peek().is_some_and(|(_, n)| *n == ';') {
                        chars.next();
                        break;
                    }
                }
            }
            ';' => {
                for (_, lc) in chars.by_ref() {
                    if lc == '\n' {
                        break;
                    }
                }
            }
            '"' => in_str = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(Some(lead + i + 1));
                }
            }
            _ => {}
        }
    }
    Some(None)
}

/// The Z `z` a point typed as `text` was read with, `last` being LASTPOINT's. The point names it
/// with a third number. A relative one has a height when LASTPOINT has one, or when it steps up
/// or down from a base other than a snap with unknown height.
fn typed_z(text: &str, z: f64, last: PointHeight) -> PointHeight {
    let relative = text.trim_start().trim_start_matches('*').trim_start().starts_with('@');
    let snap_fallback = relative && last.snap_fallback;
    let given =
        if relative { !snap_fallback && (last.entered.given || z != last.entered.z) } else { z != 0.0 || text.splitn(3, ',').nth(2).is_some() };
    PointHeight { entered: EnteredZ { z, given }, snap_fallback }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_lisp_forms_treat_space_as_text_only_where_lisp_evaluates() {
        let mut s = Session::new();
        assert!(s.space_is_text("(+ 1"));
        assert!(s.space_is_text("  (+ 1"));
        assert!(s.space_is_text("!(+ 1"));
        assert!(s.space_is_text("(princ \"a ) b\""));
        assert!(s.space_is_text("(princ ;| ) |; 1"));
        assert!(s.space_is_text("(+ 1 ; )"));
        assert!(!s.space_is_text("(+ 1 ; )\n 2)"));
        assert!(!s.space_is_text("(+ 1 2)"));
        assert!(!s.space_is_text("!x"));
        assert!(!s.space_is_text("line"));
        assert_eq!(next_token("(+ 1 ;| ) |; 2) rest"), ("(+ 1 ;| ) |; 2)", Some("rest")));
        assert_eq!(next_token("(+ 1 ; )\n 2) rest"), ("(+ 1 ; )\n 2)", Some("rest")));

        s.cmdline("circle").unwrap();
        assert!(s.space_is_text("(list 1"));
        assert!(!s.space_is_text("(list 1 2)"));
        s.cancel();

        // Prompts inside a waiting LISP routine (`getpoint`) do not evaluate LISP expressions.
        s.cmdline("(getpoint)").unwrap();
        assert!(!s.space_is_text("(+ 1"));
        s.cancel();
    }

    /// SOLİD is the keys of Solid at HATCH's pattern prompt, which takes no scale; once a loaded
    /// pattern has that name, typing it chooses that pattern, which asks its scale. So does a
    /// pattern that only a hatch in the drawing still carries.
    #[test]
    fn a_loaded_pattern_named_like_the_turkish_keys_of_solid_is_that_pattern_at_the_pattern_prompt() {
        fn asked(s: &mut Session) -> String {
            s.start("hatch").unwrap();
            s.input(Input::Keyword("Pattern".into())).unwrap();
            s.cmdline("SOLİD").unwrap();
            let asked = s.prompt_text();
            s.cancel();
            asked
        }
        let mut s = Session::new();
        s.execute("rectang", &serde_json::json!({ "p1": [0, 0], "p2": [10, 10] })).unwrap();
        let solid = asked(&mut s);
        assert!(!solid.contains("scale"), "Solid: {solid}");
        s.execute("hatch.patterns", &serde_json::json!({ "text": "*SOLİD, test\n0,0,0,0,1\n" })).unwrap();
        let loaded = asked(&mut s);
        assert!(loaded.contains("scale"), "the loaded pattern: {loaded}");
        // A hatch drawn with it carries the definition, which stays when the loaded patterns go.
        s.execute("hatch", &serde_json::json!({ "points": [[5, 5]], "pattern": "SOLİD" })).unwrap();
        s.execute("hatch.patterns", &serde_json::json!({ "clear": true })).unwrap();
        let carried = asked(&mut s);
        assert!(carried.contains("scale"), "the pattern the drawing carries: {carried}");
    }
}
