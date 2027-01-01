//! LISP loaded at startup, from CADCraft's support folder (the app sets it: `<settings>/support`):
//!
//! - `acad.lsp` once per session, in the first drawing (every drawing with ACADLSPASDOC on);
//! - `acaddoc.lsp` in every drawing opened or created;
//! - then `S::STARTUP`, when they define it.
//!
//! Never from a drawing's own folder: an `acaddoc.lsp` that came along with a downloaded drawing
//! would run on opening it, the way LISP viruses spread.

use std::path::PathBuf;

use super::value::Value;
use crate::Session;

/// The startup files, in load order: (name, once per session unless ACADLSPASDOC).
const FILES: [(&str, bool); 2] = [("acad.lsp", true), ("acaddoc.lsp", false)];

impl Session {
    /// The folder startup LISP files are read from (`None`: no startup files, the default; the
    /// app sets it).
    pub fn set_lisp_support_dir(&mut self, dir: Option<PathBuf>) {
        self.lisp.support_dir = dir;
    }

    /// The folder startup LISP files are read from.
    pub fn lisp_support_dir(&self) -> Option<&std::path::Path> {
        self.lisp.support_dir.as_deref()
    }

    /// Make the startup files wait for the drawing `uid` (`None`: for none). A host holds them
    /// for a blank drawing that stands in while a file is read, so that they load into the
    /// drawing that stays.
    pub fn hold_lisp_startup(&mut self, uid: Option<u64>) {
        self.lisp.startup_held = uid;
    }

    /// Whether LISP has run in the drawing `uid`, which then has an environment of its own.
    pub fn lisp_ran_in(&self, uid: u64) -> bool {
        self.lisp.envs.contains_key(&uid)
    }

    /// Whether the drawing `uid` still has its startup files to come: they wait while it is held or
    /// a command runs ([`Session::lisp_tick`]). A host keeps back what has to follow them.
    pub fn lisp_startup_pending(&self, uid: u64) -> bool {
        self.lisp.support_dir.is_some() && !self.lisp.autoloaded.contains(&uid)
    }

    /// Load the startup files into the active drawing, once, before a command waits in it and before
    /// any other LISP in it, but for the person's where they have to wait. They are the person's:
    /// they run outside any automation roots, whoever's request or frame brought the drawing in.
    pub(crate) fn lisp_autoload(&mut self) {
        crate::file_access::confine(None, || self.run_startup());
    }

    /// The startup step ahead of what a caller asks for (`asked`), which belongs to the drawing
    /// it was asked in: refused where the step made another one current. A command the step left
    /// waiting is cancelled, not overwritten or answered by what follows.
    pub(crate) fn lisp_autoload_before(&mut self, asked: &str) -> crate::Result<()> {
        let target = self.state().ok().map(|s| s.uid);
        let idle = self.running.is_none();
        self.lisp_autoload();
        if idle && self.running.is_some() {
            self.cancel();
        }
        if self.state().ok().map(|s| s.uid) != target {
            return Err(crate::EngineError::Other(format!("startup LISP made another drawing current: enter the {asked} again")));
        }
        Ok(())
    }

    /// The active drawing still waits for its startup step.
    pub(crate) fn lisp_startup_waits(&self) -> bool {
        self.state().is_ok_and(|s| self.lisp_startup_pending(s.uid))
    }

    fn run_startup(&mut self) {
        let Some(dir) = self.lisp.support_dir.clone() else { return };
        // A running or suspended command would take what a startup file types with
        // `(command …)` as its answers: wait for it.
        if self.lisp.active || self.running.is_some() || self.suspended.is_some() {
            return;
        }
        let Ok(uid) = self.state().map(|s| s.uid) else { return };
        if self.lisp.startup_held == Some(uid) || !self.lisp.autoloaded.insert(uid) {
            return;
        }
        // A file that made another drawing current ends the step: what follows would run among
        // that drawing's definitions, and nest where ACADLSPASDOC is on.
        let elsewhere = |s: &Session| !s.state().is_ok_and(|d| d.uid == uid);
        let per_drawing = self.settings.acadlspasdoc;
        for (name, once) in FILES {
            if elsewhere(self) {
                return;
            }
            if once && self.lisp.acad_loaded && !per_drawing {
                continue;
            }
            let Some(text) = super::builtins::read_text_file(dir.join(name)) else { continue };
            if once {
                self.lisp.acad_loaded = true;
            }
            self.lisp.files.insert(name.trim_end_matches(".lsp").to_string(), text.clone());
            // Startup files don't ask for input: they run to the end. Errors are shown.
            if let Err(e) = self.lisp_eval(&text, false, true, Vec::new()) {
                self.echo(format!("{name}: {e}"));
            }
        }
        if !elsewhere(self) && matches!(self.lisp_var("S::STARTUP"), Value::Func(_) | Value::Subr(_)) {
            let _ = self.lisp_eval("(S::STARTUP)", false, true, Vec::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;

    #[test]
    fn startup_files_wait_while_held_for_a_stand_in() {
        let dir = crate::temp_dir::TempDir::new("stand-in-startup");
        dir.file("acaddoc.lsp", "(setq ran 1)");
        let mut s = Session::empty();
        s.new_drawing(true);
        let uid = s.state().unwrap().uid;
        s.set_lisp_support_dir(Some(dir.to_path_buf()));
        s.hold_lisp_startup(Some(uid));
        s.lisp_tick();
        assert!(!s.lisp_ran_in(uid));
        // A command started meanwhile goes on undisturbed; the files follow it.
        s.start("line").unwrap();
        s.hold_lisp_startup(None);
        s.lisp_tick();
        assert!(!s.lisp_ran_in(uid));
        s.cancel();
        s.lisp_tick();
        assert!(s.lisp_ran_in(uid));
    }
}
