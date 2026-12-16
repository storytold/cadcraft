use super::{EngineError, Input, Prompt, Result, Running, Session, Value, Vec2, Vec3, cmd, lisp, prompt, snap, units};

impl Session {
    /// Process one line typed at the command line (Enter pressed). Spaces separate inputs as in a
    /// script line (see [`Session::script`]), so `MOVE L  0,0 5,5` ends the selection with the
    /// second space and `ERASE L ` with the trailing one. Input after the command ends is ignored.
    pub fn cmdline(&mut self, text: &str) -> Result<()> {
        // The line is typed at the prompt that follows the value the frames are working out.
        self.lisp_settle_answer();
        let t = text.trim_end_matches(['\r', '\n']);
        // The command line types spaces literally at free-text prompts: the line is one input.
        if self.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point && !p.accept.number) {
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
        let accepts_lisp = match self.current_prompt() {
            None => self.lisp_prompt().is_none(),
            Some(p) => !p.accept.text && self.lisp_prompt().is_none() && !self.lisp_groups_undo(),
        };
        let rest = if self.running.is_none() { typed.trim_start() } else { typed };
        accepts_lisp && matches!(lisp_token_end(rest), Some(None))
    }

    /// One line of input: each space ends an input and an empty input (two spaces in a row, a
    /// trailing space, an empty line) is Enter, which at `Command:` repeats the last command. In a
    /// script, a free-text prompt (TEXT/MTEXT contents) takes the rest of the line, a prompt with
    /// keywords still splits so `I 15` reaches the keyword and the value, and the line goes on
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
                        self.echo(r.to_string());
                    }
                    return Ok(());
                }
            } else if script && self.current_prompt().is_some_and(|p| p.accept.text && !p.accept.point && !p.accept.number && p.keywords.is_empty()) {
                return self.typed(rest);
            }
            first = false;
            let (tok, more) = next_token(rest);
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
                // A refused answer fails the line: the rest of it would answer the same prompt.
                Some(more) if self.refused.is_none() => rest = more,
                _ => return Ok(()),
            }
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
                // The routine printed its error, and the prompt has no answer.
                Ok(Some(Err(e))) => {
                    self.fail_line(&format!("; error: {e}"));
                    return Ok(());
                }
                Ok(None) => return Ok(()),
                Err(e) => {
                    self.refuse(e.to_string());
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
        // ΣΟΛΙΔ is also the keys of Solid.
        let existing = if matches!(prompt.picker, Some(crate::Picker::HatchPattern(_))) {
            crate::keyboard::greek_fold(tt).and_then(|_| cmd::hatch::pattern_named(tt))
        } else if prompt.takes_block {
            self.greek_block_name(tt)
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
        if prompt.accept.point {
            self.note_tilted_ucs();
            if let Some(p) = self.parse_typed_point3(tt, self.last_point3()) {
                self.last_polar = prompt::parse_polar_text(tt, &self.angle_settings());
                self.point_z = p.z;
                let r = self.input(Input::Point(p.xy()));
                self.point_z = 0.0;
                return r;
            }
            // Direct distance entry along the tracking path the cursor is on, from the point it
            // comes from (an acquired or temporary tracking point needs no base point).
            if let Some(dist) = units::parse_distance(tt).filter(|_| !prompt.accept.number)
                && let Some((from, dir)) = self.tracking.last.as_ref().filter(|t| t.point.near(self.cursor, 1e-9)).and_then(|t| t.along())
            {
                return self.input(Input::Point(from + dir * dist));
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
                return self.input(Input::Point(base + dir * dist));
            }
        }
        self.input(Input::Text(tt.to_string()))
    }

    /// Answer the running command's prompt with the value of a LISP expression typed at it.
    pub(crate) fn lisp_answer(&mut self, v: lisp::value::Value) -> Result<()> {
        match v {
            lisp::value::Value::Nil => Ok(()),
            lisp::value::Value::Int(i) => self.typed_token(&i.to_string(), false),
            lisp::value::Value::Real(r) => self.typed_token(&format!("{r}"), false),
            lisp::value::Value::Str(s) => self.typed_token(&s, false),
            other => match other.as_point() {
                // A point from LISP is in the current UCS, as typed coordinates are, and a 3D
                // point keeps its Z, as a typed `x,y,z` does.
                Some(p) => {
                    let ucs = self.input_ucs();
                    let xy = ucs.to_wcs(Vec2::new(p[0], p[1]));
                    self.point_z = p.get(2).copied().filter(|z| z.is_finite()).map_or(0.0, |z| ucs.to_wcs3(Vec3::new(p[0], p[1], z)).z);
                    let r = self.input(Input::Point(xy));
                    self.point_z = 0.0;
                    r
                }
                None => {
                    self.refuse(format!("Invalid input: {}", lisp::value::to_text(&other, true)));
                    Ok(())
                }
            },
        }
    }

    /// Run a script, as AutoCAD reads one: a space or a line end ends an input, and an empty
    /// input (two spaces in a row, a space at the end of a line, an empty line) is Enter. At
    /// free-text prompts spaces are part of the text. Lines starting with `;` are comments.
    ///
    /// A script cannot run a script: the SCRIPT command (or another `cmd {json}` call) inside a
    /// running one is refused, so two files that run each other cannot recurse until the stack dies.
    pub fn script(&mut self, text: &str) -> Result<()> {
        if self.in_script {
            return Err(nested_script());
        }
        self.in_script = true;
        // A script that a LISP routine started (`(command "_.script" …)`) feeds its own lines: they
        // are not the routine's input, so a command they start answers as from a script.
        let program_input = std::mem::replace(&mut self.program_input, false);
        let r = self.run_script_lines(text);
        self.program_input = program_input;
        // The routine the last input started or answered runs on too: with no window, nothing
        // would carry it on once the script returns.
        self.lisp_run_until_input();
        self.in_script = false;
        r
    }

    fn run_script_lines(&mut self, text: &str) -> Result<()> {
        for (_, line) in script_lines(text) {
            self.input_line(line, true)?;
        }
        Ok(())
    }

    /// Run a script as [`Session::script`] does, but go on after a line that fails: every failure
    /// comes back with its 1-based line in the script, and an empty result means no line failed.
    /// One bad line costs that line, not the drawing (`cadcraft-cli run`, #1522).
    ///
    /// A failed line leaves nothing waiting for input. An answer its prompt refuses (`CIRCLE 5,5
    /// abc`) fails the line instead of being asked again, and the command, or the LISP routine,
    /// that asked is cancelled, so the next line starts afresh. The blank lines right after a
    /// failed line end that line and don't repeat the last command.
    ///
    /// What still waits for input when the script ends is cancelled, and reported at the line it
    /// started on. Only a command that had already drawn its part, as LINE has after its points,
    /// just ends.
    ///
    /// A LISP expression on a line of its own that ends in an error prints it and the script goes
    /// on, here as in [`Session::script`]: that is no failed line.
    pub fn script_report(&mut self, text: &str) -> Vec<(usize, EngineError)> {
        if self.in_script {
            return vec![(1, nested_script())];
        }
        self.in_script = true;
        let program_input = std::mem::replace(&mut self.program_input, false);
        let failures = self.report_script_lines(text);
        self.program_input = program_input;
        self.report_line = None;
        self.refused = None;
        self.in_script = false;
        failures
    }

    fn report_script_lines(&mut self, text: &str) -> Vec<(usize, EngineError)> {
        let mut failures = Vec::new();
        let mut failed = false;
        for (n, line) in script_lines(text) {
            if failed && line.trim().is_empty() {
                continue;
            }
            self.report_line = Some(n);
            self.refused = None;
            let ran = self.input_line(line, true);
            // As before the next input: what still waits after this, waits for one.
            self.lisp_run_until_input();
            let refused = self.refused.take().map(EngineError::Other);
            failed = ran.is_err() || refused.is_some();
            if let Some(e) = ran.err().or(refused) {
                failures.push((n, e));
                self.end_prompting();
            }
        }
        for (line, waiting) in self.unfinished() {
            failures.push((line, EngineError::Other(format!("the script ended while {waiting}; it was cancelled"))));
        }
        self.end_prompting();
        failures
    }

    /// What waits for input with its work not done, and the line it started on: a LISP routine, or
    /// a command that has not changed the drawing yet, also one that a transparent command
    /// interrupts. A system variable is no work done: TEXT keeps its height in one before it has
    /// any text.
    fn unfinished(&self) -> Vec<(usize, String)> {
        let waited = |what: &str, prompt: Option<Prompt>| {
            let asks = prompt.map(|p| p.message).filter(|m| !m.trim().is_empty());
            format!("{what} was waiting for input{}", asks.map_or(String::new(), |m| format!(" ({})", m.trim())))
        };
        if self.lisp_waiting() {
            return vec![(self.lisp_waiting_line().unwrap_or(1), waited("a LISP routine", self.current_prompt()))];
        }
        let idle = |run: &&Running| {
            self.state().is_ok_and(|st| {
                std::sync::Arc::ptr_eq(&run.before, &st.doc) || {
                    let mut before = (*run.before).clone();
                    before.header = st.doc.header.clone();
                    before == *st.doc
                }
            })
        };
        let commands = [&self.suspended, &self.running].into_iter().flatten().filter(idle);
        commands.map(|run| (run.line.unwrap_or(1), waited(&run.id.to_ascii_uppercase(), Some(run.machine.prompt(self))))).collect()
    }

    /// Cancel the command and the LISP routine waiting for input, if any, and what they interrupted.
    fn end_prompting(&mut self) {
        // Bounded: a cancelled routine's `*error*` handler can itself wait for input.
        for _ in 0..4 {
            if self.running.is_none() && !self.lisp_waiting() {
                return;
            }
            self.cancel();
            self.lisp_run_until_input();
        }
    }
}

fn nested_script() -> EngineError {
    EngineError::BadParams { cmd: "script".into(), msg: "a script is already running; nested scripts are not supported".into() }
}

/// The lines of a script that are input, with their 1-based numbers: without its byte order mark
/// and the comment lines.
fn script_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    (1..)
        .zip(text.lines())
        // Trailing spaces are inputs (Enter); other trailing whitespace (`\r`) is not.
        .map(|(n, line)| (n, line.trim_end_matches(|c: char| c.is_whitespace() && c != ' ')))
        .filter(|(_, line)| !line.trim_start().starts_with(';'))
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
}
