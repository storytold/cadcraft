use super::{EngineError, Input, Result, Session, Value, Vec2, Vec3, cmd, lisp, prompt, snap, units};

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
                Some(more) => rest = more,
                None => return Ok(()),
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
        if prompt.accept.point {
            self.note_tilted_ucs();
            // A displacement is typed as the vector, not as a place the UCS origin is added to.
            if prompt.displacement
                && self.point_mods.is_empty()
                && let Some(v) = self.parse_typed_displacement(tt)
            {
                let at = self.parse_typed_point3(tt, self.last_point3());
                self.point_typed = Some((v, at.map_or(v, Vec3::xy)));
                self.point_z = at.map_or(0.0, |p| p.z);
                let r = self.input(Input::Point(v));
                self.point_z = 0.0;
                self.point_typed = None;
                return r;
            }
            if let Some(p) = self.parse_typed_point3(tt, self.last_point3()) {
                self.last_polar = prompt::parse_polar_text(tt, &self.angle_settings());
                self.point_z = p.z;
                self.point_typed = self.parse_typed_displacement(tt).map(|v| (v, p.xy()));
                let r = self.input(Input::Point(p.xy()));
                self.point_z = 0.0;
                self.point_typed = None;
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
                    self.echo(format!("Invalid input: {}", lisp::value::to_text(&other, true)));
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
