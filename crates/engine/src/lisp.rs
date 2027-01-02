//! AutoLISP: load `.lsp` files, evaluate expressions typed at the command line, and run
//! commands defined with `(defun c:NAME …)`.
//!
//! The language runs on an explicit-stack machine ([`eval`]) that can stop for input
//! (`getpoint`, `pause`) and carry on later, so the interface keeps drawing while a routine
//! waits. Each drawing has its own symbols, as in AutoCAD. A run is one undo step.

/// A block-definition entity and its successor in the block, by handle.
pub type BlockSlots = HashMap<Handle, (Arc<cadcraft_doc::Entity>, Option<Handle>)>;

pub mod builtins;
mod curve;
mod drawing;
pub mod eval;
pub mod input;
mod macro_expr;
mod objects;
pub mod read;
mod startup;
mod system;
pub mod value;

use std::collections::HashMap;
use std::sync::Arc;

use cadcraft_doc::{Drawing, Handle};

use crate::{Input, Prompt, Session, undoctl};
use eval::{Ctx, Machine, Need, Outcome};
use value::{Sym, Value};

/// A LISP error: the message `*error*` receives (`bad argument type: numberp: nil`…).
#[derive(Clone, Debug)]
pub struct LispError {
    pub msg: String,
    /// `exit`/`quit`, or a cancelled input: not caught by `vl-catch-all-apply`.
    pub quit: bool,
}

impl LispError {
    pub fn new(msg: impl Into<String>) -> LispError {
        LispError { msg: msg.into(), quit: false }
    }
    pub fn bad_arg(pred: &str, v: &Value) -> LispError {
        LispError::new(format!("bad argument type: {pred}: {}", value::to_text(v, true)))
    }
    pub fn quit(msg: impl Into<String>) -> LispError {
        LispError { msg: msg.into(), quit: true }
    }
}

/// An object that a subsequent call to `entdel` can restore.
pub struct DeletedEntity {
    space: cadcraft_doc::Space,
    entity: Arc<cadcraft_doc::Entity>,
    label_definition: Option<Arc<cadcraft_doc::Block>>,
}

/// One drawing's LISP environment.
pub struct Env {
    pub globals: HashMap<Sym, Value>,
    /// Printed text not yet ended by a newline.
    pub out: String,
    /// `initget` settings for the next `get…` call.
    pub initget: Option<input::Initget>,
    pub next_pickset: u32,
    pub files: HashMap<u32, builtins::LispFile>,
    pub next_file: u32,
    /// Entities `entdel` deleted (it brings them back when called again), with their space.
    pub deleted: HashMap<Handle, DeletedEntity>,
    /// Every entity's handle in creation order (`entlast`, `entnext`), with clones of the spaces
    /// it was taken from (model space, then each layout): it is reused only while the drawing's
    /// spaces still share every chunk with them ([`cadcraft_doc::EntityStore::same_as`]).
    pub order: Option<(Vec<cadcraft_doc::EntityStore>, Arc<Vec<Handle>>)>,
    /// Each block-definition entity with its successor in its block (None for the last), for the drawing
    /// it was taken from: `entnext`'s indexed lookup, which also tells whether a handle is a block's.
    pub block_next: Option<(usize, Arc<BlockSlots>)>,
    /// `tblnext`'s place in each table.
    pub tblnext: HashMap<String, usize>,
    /// A block definition `entmake` has begun (a BLOCK list) and not yet ended (ENDBLK): the
    /// entities made meanwhile go into it, numbered when it ends.
    pub pending_block: Option<(cadcraft_doc::Block, Vec<cadcraft_doc::Entity>)>,
    /// Entity names of non-graphic objects (dictionaries, table records, layouts).
    pub(crate) objects: objects::Names,
    /// The command history's length after LISP last printed a line: when something else wrote since
    /// (a prompt, a command's echo), a leading newline only ends that line.
    pub printed_at: Option<usize>,
    /// Application names `regapp` registered (upper case). A drawing's APPID table is written
    /// from the xdata its objects carry, so this only makes `regapp` answer like AutoCAD's and
    /// shows the names in the APPID table `tblsearch` lists.
    pub regapps: std::collections::BTreeSet<String>,
}

impl Default for Env {
    fn default() -> Self {
        let mut e = Env {
            globals: HashMap::new(),
            out: String::new(),
            initget: None,
            next_pickset: 1,
            files: HashMap::new(),
            next_file: 1,
            deleted: HashMap::new(),
            order: None,
            block_next: None,
            tblnext: HashMap::new(),
            pending_block: None,
            objects: objects::Names::default(),
            printed_at: None,
            regapps: std::collections::BTreeSet::new(),
        };
        builtins::install(&mut e);
        e
    }
}

impl Env {
    /// Set a variable (nil unbinds it).
    pub fn set(&mut self, s: &Sym, v: Value) {
        if v.is_nil() {
            self.globals.remove(s);
        } else {
            self.globals.insert(s.clone(), v);
        }
    }
    pub fn get(&self, name: &str) -> Value {
        eval::lookup(self, &Sym::new(name))
    }
    /// Text printed by `princ` and friends.
    pub fn print(&mut self, text: &str) {
        self.out.push_str(text);
    }
}

/// The session's LISP: each drawing's environment and the routine running, if any.
#[derive(Default)]
pub struct LispState {
    envs: HashMap<u64, Env>,
    /// The names given to records without a handle of their own (an INSERT's ATTRIBs and SEQEND,
    /// #1660), by drawing. They are the session's, not a snapshot's, so the drawing's undo states
    /// and the Block Editor's drawing share them; each use checks what a name stands for against
    /// the drawing.
    pub(crate) records: HashMap<u64, drawing::RecordNames>,
    run: Option<Box<Run>>,
    /// A routine runs, from its start to its end (also while its machine is out of `run`).
    active: bool,
    /// The name a routine started by typing its `c:` command repeats as: once the routine ends, that
    /// is the last command again, whatever commands the routine ran, unless a person started one
    /// meanwhile (#4193).
    ///
    /// Only handed to the routine that starts next ([`Session::lisp_start`] moves it into the
    /// [`Run`]), so it lives and dies with that run.
    pub(crate) repeat_as: Option<String>,
    /// The running routine's own undo steps (also while its machine is out of `run`), for the
    /// drawing on screen.
    steps: RoutineSteps,
    /// The commands the routine was started in that still run: the one an expression was typed
    /// at the prompt of, and the one that command interrupted when it is transparent. What they
    /// did is their own undo step, not the routine's ([`Session::lisp_host_ends`]).
    hosts: u8,
    /// Files loaded by APPLOAD, by name, for `(load name)` where there is no file system.
    files: HashMap<String, String>,
    /// What `setenv` set under automation roots, by upper-case name: kept apart from the
    /// program's own table, and all `getenv` answers there.
    confined_env: HashMap<String, String>,
    /// Where startup files are read from (see `startup.rs`).
    support_dir: Option<std::path::PathBuf>,
    /// Drawings that had their startup files.
    autoloaded: std::collections::HashSet<u64>,
    /// `acad.lsp` was loaded this session.
    acad_loaded: bool,
    /// A drawing whose startup files wait ([`Session::hold_lisp_startup`]).
    startup_held: Option<u64>,
    /// Texts loaded under automation roots, by name: kept apart, and never read outside them.
    confined_files: HashMap<String, String>,
    /// Memory caps (lowered by tests).
    pub(crate) limits: Limits,
    /// The host draws frames and calls [`Session::lisp_tick`] in each ([`Session::lisp_by_frames`]).
    frames: bool,
}

/// What U and REDO inside the running routine take back: the commands it ran, each as the drawing
/// was before it, last last. The routine is still one undo step once it ends.
#[derive(Default)]
struct RoutineSteps {
    /// The drawing the routine runs in.
    uid: u64,
    undo: std::collections::VecDeque<crate::Snapshot>,
    redo: std::collections::VecDeque<crate::Snapshot>,
    /// A REFCLOSE Save snapshot evicted from `undo` (by UNDO Control One or past `MAX_UNDO`),
    /// deeper than every remaining `undo` step. U (`lisp_undo_barrier`) and cancel
    /// (`lisp_cancel_undo_barrier`) still stop at it, and `lisp_end` puts it back on the
    /// drawing's undo stack.
    barrier: Option<crate::Snapshot>,
    /// Where the routine's undo step starts, when U or REDO inside it went on to the drawing's
    /// own steps; else where the routine started.
    base: Option<(Arc<Drawing>, Vec<Handle>)>,
    /// The steps of the drawing behind the Block Editor, kept while the editor is on screen
    /// ([`Session::lisp_follow_drawing`]).
    behind: Option<Box<RoutineSteps>>,
    /// The drawing as it was when it last came on screen: what a command that began in the other
    /// one, and ends in this one, takes U back to.
    arrived: Option<(Arc<Drawing>, Vec<Handle>)>,
}

/// The running routine's U and REDO steps, as [`Session::checkpoint`] keeps them.
pub(crate) struct KeptSteps {
    uid: u64,
    undo: std::collections::VecDeque<crate::Snapshot>,
    redo: std::collections::VecDeque<crate::Snapshot>,
}

/// What a run may use (see [`value`]'s memory notes).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    /// Live cons cells (all sessions).
    pub cells: usize,
    /// Bytes of strings, printed text and files read per run.
    pub string_bytes: u64,
    /// Steps a routine run on without frames ([`Session::lisp_run_until_input`]) may take in all.
    pub frameless_steps: u64,
}

impl Default for Limits {
    /// Provide finite cons-cell, string-byte and step limits for a LISP run.
    fn default() -> Self {
        Limits { cells: value::MAX_CELLS, string_bytes: value::STRING_BUDGET, frameless_steps: BLOCKING_CAP }
    }
}

impl std::fmt::Debug for LispState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LispState {{ drawings: {}, running: {} }}", self.envs.len(), self.run.is_some())
    }
}

/// Where an input goes, as a paused routine counts it: noted before the input is fed, as a transparent command may
/// end with it.
#[derive(Clone, Copy)]
pub(crate) struct InputTarget {
    /// It is for a transparent command.
    nested: bool,
    /// [`Session::refusals`] before it.
    refusals: u64,
    /// The selection at the prompt kept it as a corner (of a window, a polygon or a fence).
    pub(crate) corner: bool,
}

/// A routine on its way: the machine, what it waits for, and its undo step.
struct Run {
    machine: Machine,
    /// The drawing it runs in.
    uid: u64,
    waiting: Option<Need>,
    /// How many point modifiers were pending when the `pause` it waits at began.
    pause_mods: usize,
    /// Whether the `pause` it waits at began inside a transparent command.
    pause_nested: bool,
    /// Whether the `pause` it waits at began with a selection waiting for a corner (`"_W" pause pause`).
    pause_corner: bool,
    /// A command-line expression: its value is printed at the end.
    print: bool,
    /// Undo label: the command (`c:` function) or "LISP".
    label: String,
    /// The drawing and selection before the run (one undo step for the whole run).
    before: Option<(Arc<Drawing>, Vec<Handle>)>,
    /// Inputs given up front (`lisp {code, inputs}`): what `get…` calls answer.
    inputs: std::collections::VecDeque<Value>,
    /// Run to the end without waiting (programmatic calls): `get…` without an input gets nil.
    blocking: bool,
    /// The automation roots it is held to ([`Session::lisp_held`]).
    roots: Option<Arc<crate::file_access::AutomationRoots>>,
    /// An expression typed at a command's prompt ([`Session::lisp_eval_answer`]): blocking, with
    /// [`ANSWER_CAP`] steps instead of [`BLOCKING_CAP`].
    answer: bool,
    /// An answer the frames carry on ([`Session::lisp_by_frames`]): its value goes to the prompt
    /// when it ends, since the call that started it has returned.
    deferred: bool,
    /// Steps taken, for the caps on blocking runs and on routines run on without frames.
    steps: u64,
    /// The command name this run repeats as when it ends (a `c:` command typed at the command line).
    repeat_as: Option<(String, u64)>,
    /// The commands a person had started when this run began (`Session::person_starts`).
    person_starts: u64,
    /// The `*error*` handler is the one running.
    handler: bool,
    /// A file loaded by [`Session::lisp_load`] that was still waiting when the load call returned:
    /// the name its "successfully loaded" line shows once the run ends without an error.
    load: Option<String>,
    /// The machine the handler replaced, stopped (Esc, a step cap) with its calls' bindings in
    /// place: `*error*` runs in their scope, and they are given back when the run ends
    /// ([`Session::lisp_end`]). An error raised inside the machine has none left to give back:
    /// the machine unwound them before `lisp_error` ran.
    stopped: Option<Machine>,
    /// Bytes of strings and printed text the run has made ([`value::charge_bytes`]).
    string_bytes: u64,
    /// Cons cells alive when the run started: cells the drawing's variables already hold don't
    /// stop a run (it can still set them to nil) unless it adds more.
    cells_at_start: usize,
}

/// Steps per slice before the interface gets a frame.
const SLICE: u64 = 400_000;
/// Steps a blocking run (a programmatic call) may take before it is stopped.
const BLOCKING_CAP: u64 = 500_000_000;
/// Steps an expression typed at a command's prompt may take, the callbacks it runs included. Its
/// value is the prompt's answer, so every input but Esc waits for it. Without frames it runs
/// blocking; with them ([`Session::lisp_by_frames`]) it runs a slice per frame, as a routine at
/// `Command:` does, so Esc stops it. A function that `vl-sort` or a like built-in calls runs as
/// steps of the expression too, so Esc reaches it there as well.
const ANSWER_CAP: u64 = 20_000_000;

/// The routine's undo step in the drawing `st`, from where `steps` say it started there, else
/// from `before`, where the routine started.
fn record_step(
    st: &mut crate::DocState,
    steps: RoutineSteps,
    before: Option<(Arc<Drawing>, Vec<Handle>)>,
    label: &str,
    env: &Env,
    messages: &mut Vec<String>,
) {
    let Some((doc, sel)) = steps.base.or(before) else { return };
    if Arc::ptr_eq(&doc, &st.doc) {
        return;
    }
    // Direct erasures do not run the command's association pass. Keep their hatch edits
    // together with the routine's other changes in the same Undo step.
    if !env.deleted.is_empty() {
        messages.extend(crate::cmd::hatch::refill_erased_boundaries(&mut st.doc, &doc, |handle| env.deleted.contains_key(&handle)));
    }
    messages.extend(crate::cmd::blocks::roomtag::refresh(&mut st.doc).notes());
    // If the routine ran REFCLOSE Save, keep the barrier snapshot instead of folding back
    // to the pre-REFEDIT base so UNDO cannot roll past the saved xref file.
    let barrier = steps.undo.into_iter().rev().chain(steps.barrier).find(|s| crate::cmd::blocks::refedit::undo_barrier(&st.doc, &s.doc).is_some());
    if let Some(barrier) = barrier {
        st.push_undo(barrier);
        st.revision += 1;
    } else if sel == st.selection && doc.model.content_token() == st.doc.model.content_token() && doc == st.doc {
        // Restoring drawing settings can change the Arc without leaving an edit to undo.
        // Keep the saved Arc if the routine saved this drawing after restoring its settings.
        if !Arc::ptr_eq(&st.doc, &st.saved) {
            st.doc = doc;
        }
    } else {
        st.push_undo(crate::Snapshot { label: label.to_string(), doc, selection: sel });
        st.revision += 1;
    }
}

impl Session {
    /// The LISP environment of the active drawing.
    fn lisp_env_take(&mut self) -> Env {
        let uid = self.state().map(|s| s.uid).unwrap_or(0);
        self.lisp.envs.remove(&uid).unwrap_or_default()
    }

    /// Put a drawing's environment back, unless the drawing was closed meanwhile (a routine
    /// cancelled by CLOSE ends after its drawing went away).
    fn lisp_env_put(&mut self, uid: u64, env: Env) {
        if uid == 0 || self.docs.iter().any(|d| d.uid == uid) {
            self.lisp.envs.insert(uid, env);
        }
    }

    /// Drop the environments of drawings no longer open: one holds clones of its drawing's
    /// entity stores ([`Env::order`]), which would otherwise outlive the drawing.
    pub(crate) fn lisp_forget_closed(&mut self) {
        let docs = &self.docs;
        self.lisp.envs.retain(|uid, _| *uid == 0 || docs.iter().any(|d| d.uid == *uid));
        self.lisp.records.retain(|uid, _| *uid == 0 || docs.iter().any(|d| d.uid == *uid));
    }

    /// The active drawing's names of an INSERT's records (#1660), made on first use.
    pub(crate) fn record_names(&mut self) -> Option<&mut drawing::RecordNames> {
        let uid = self.state().ok()?.uid;
        Some(self.lisp.records.entry(uid).or_default())
    }

    /// A routine is running (possibly waiting for input).
    pub fn lisp_running(&self) -> bool {
        self.lisp.active
    }

    /// The person's command count when the run on its way began.
    pub(crate) fn lisp_person_starts(&self) -> Option<u64> {
        self.lisp.run.as_ref().map(|r| r.person_starts)
    }

    /// A prompt waits for input: a command's, or a LISP routine's `get…` function. Clicks and
    /// typing answer it; with none, the interface is idle (clicks select, Delete erases).
    pub fn prompting(&self) -> bool {
        self.running.is_some() || self.lisp_prompt().is_some()
    }

    /// A routine is stopped, waiting for input or for a frame.
    pub(crate) fn lisp_waiting(&self) -> bool {
        self.lisp.run.is_some()
    }

    /// The value of a LISP variable in the active drawing (nil when unbound).
    pub fn lisp_var(&self, name: &str) -> Value {
        let uid = self.state().map(|s| s.uid).unwrap_or(0);
        self.lisp.envs.get(&uid).map(|e| e.get(name)).unwrap_or_default()
    }

    /// Evaluate LISP source (a command-line expression or a file's contents). `print`: show the
    /// value on the command line. `blocking`: run to the end, answering `get…` calls from
    /// `inputs` (nil when they run out), as programmatic calls must; otherwise the routine may
    /// wait for the user.
    pub fn lisp_eval(
        &mut self,
        src: &str,
        print: bool,
        blocking: bool,
        inputs: Vec<Value>,
    ) -> crate::Result<Option<std::result::Result<Value, String>>> {
        let forms = read::read_all(src).map_err(|e| crate::EngineError::Other(format!("; error: {}", e.msg)))?;
        self.lisp_start(Machine::forms(forms), print, blocking, inputs, "LISP".into(), false)
    }

    /// Evaluate an expression typed at a command's prompt, whose value is the answer: it runs to
    /// the end as a programmatic call does, within [`ANSWER_CAP`] steps. Where the host draws
    /// frames ([`Session::lisp_by_frames`]) and the first slice doesn't end it, this returns
    /// `None` and the frames carry it on; its value then answers the prompt by itself.
    pub(crate) fn lisp_eval_answer(&mut self, src: &str) -> crate::Result<Option<std::result::Result<Value, String>>> {
        let forms = read::read_all(src).map_err(|e| crate::EngineError::Other(format!("; error: {}", e.msg)))?;
        self.lisp_start(Machine::forms(forms), false, true, Vec::new(), "LISP".into(), true)
    }

    /// Call a LISP function (`c:` commands typed at the command line).
    fn lisp_call(&mut self, f: Value, label: String) -> crate::Result<Option<std::result::Result<Value, String>>> {
        self.lisp_start(Machine::calling(f, Vec::new()), false, false, Vec::new(), label, false)
    }

    fn lisp_start(
        &mut self,
        machine: Machine,
        print: bool,
        blocking: bool,
        inputs: Vec<Value>,
        label: String,
        answer: bool,
    ) -> crate::Result<Option<std::result::Result<Value, String>>> {
        if self.lisp.active {
            return Err(crate::EngineError::Other("a LISP routine is already running".into()));
        }
        // The drawing is asked for before anything else: a refusal must not leave a routine
        // "running" (#4526).
        if self.state().is_err() {
            return Err(crate::EngineError::Other("no drawing is open: open or create one to run AutoLISP".into()));
        }
        // The drawing's startup LISP comes before any other code in it. Where it has to wait (for a
        // command, or for the file a blank drawing stands in for), the person's code goes ahead;
        // code under automation roots does not, or the startup step would run what it defines.
        self.lisp_autoload_before("expression")?;
        if crate::file_access::current().is_some() && self.lisp_startup_waits() {
            return Err(crate::EngineError::Other(
                "startup LISP has not run in this drawing yet: finish the waiting command, or wait until the drawing being read is open".into(),
            ));
        }
        let st = self.state()?;
        let before = Some((st.doc.clone(), st.selection.clone()));
        let uid = st.uid;
        self.lisp.active = true;
        let hosts = u8::from(self.running.is_some()) + u8::from(self.suspended.is_some());
        self.lisp.steps = RoutineSteps { uid, base: before.clone(), ..RoutineSteps::default() };
        self.lisp.hosts = hosts;
        // What an earlier routine left when it ended in a later frame or at a later input, where
        // no call was waiting for it, is not this one's.
        self.lisp_last = None;
        self.lisp.run = Some(Box::new(Run {
            machine,
            uid,
            waiting: None,
            pause_mods: 0,
            pause_nested: false,
            pause_corner: false,
            print,
            label,
            before,
            inputs: inputs.into(),
            blocking,
            roots: crate::file_access::current(),
            answer,
            deferred: false,
            steps: 0,
            repeat_as: self.lisp.repeat_as.take().map(|name| (name, self.person_starts)),
            person_starts: self.person_starts,
            handler: false,
            load: None,
            stopped: None,
            string_bytes: 0,
            cells_at_start: value::live_cells(),
        }));
        self.lisp_drive();
        if blocking {
            // A blocking run that waits for a command's input (`pause`) can't get it: cancel.
            // An answer the frames carry on is not waiting for input.
            if self.lisp.run.as_ref().is_some_and(|r| !r.deferred) {
                self.lisp_abort("Function cancelled");
            }
        }
        Ok(self.lisp_last.take())
    }

    /// Call once per frame: loads the startup files into a drawing seen for the first time, and
    /// carries on a routine that gave the interface a frame.
    pub fn lisp_tick(&mut self) {
        // Called every frame, outside any command: a panic in it ends the routine with an error
        // instead of taking down the app.
        if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.lisp_tick_unguarded())) {
            self.lisp_internal_error(&crate::guard::message(&*p));
        }
    }

    fn lisp_tick_unguarded(&mut self) {
        // A drawing seen for the first time gets its startup files.
        self.lisp_autoload();
        if self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Yield))) {
            if let Some(r) = self.lisp.run.as_mut() {
                r.waiting = None;
            }
            self.lisp_drive();
        }
    }

    /// Say whether the host draws frames and calls [`Session::lisp_tick`] in each. Where it does,
    /// an expression typed at a command's prompt runs a slice per frame, so Esc
    /// ([`Session::cancel`]) stops it; elsewhere it runs to its end before the call returns.
    pub fn lisp_by_frames(&mut self, on: bool) {
        self.lisp.frames = on;
    }

    /// An input other than Esc comes after the answer the frames are working out, as it did when
    /// the answer ran blocking: run the expression to its end first, within its allowance. The
    /// input entry points call this themselves; a host calls it before it reads the command's
    /// state ([`Session::prompting`]) to choose where an input goes, so the choice is the one it
    /// would make with the answer in.
    pub fn lisp_settle_answer(&mut self) {
        if self.lisp.run.as_ref().is_some_and(|r| r.deferred && matches!(r.waiting, Some(Need::Yield))) {
            self.lisp_run_until_input();
        }
    }

    /// Whether the routine needs ticks ([`Session::lisp_tick`]) to go on.
    pub fn lisp_busy(&self) -> bool {
        self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Yield)))
    }

    /// Carry on a routine that gave the interface a frame ([`Session::lisp_busy`]) until it ends or
    /// waits for input, where nothing else would: a script calls this before each input it gives,
    /// which belongs to what the routine waits for or comes after it, and once it ends; a host
    /// with no window calls it after each line it types. No one can stop the routine by hand
    /// meanwhile, so past `limits.frameless_steps` steps, as many as a programmatic call may take,
    /// it stops with the error such a call gets.
    pub fn lisp_run_until_input(&mut self) {
        while self.lisp_busy() {
            let cap = self.lisp.limits.frameless_steps;
            if self.lisp.run.as_ref().is_some_and(|r| r.steps > cap) {
                // `*error*` gets the message and runs on the same count: an endless one stops at
                // the next pass.
                self.lisp_error(LispError::quit(format!("routine stopped after {cap} steps")));
                continue;
            }
            if let Some(r) = self.lisp.run.as_mut() {
                r.waiting = None;
            }
            self.lisp_drive();
        }
    }

    /// Run `f`, which carries the routine in hand on or ends it, under the automation roots the
    /// routine is held to: those in force now, else those it was last carried on under. What
    /// arrives outside a host's guard (an input, a cancel, a switch of drawing) must not lift
    /// them, from its `*error*` or from the answer it gives a command.
    fn lisp_held(&mut self, f: impl FnOnce(&mut Self)) {
        let Some(run) = self.lisp.run.as_mut() else { return f(self) };
        if let Some(now) = crate::file_access::current() {
            run.roots = Some(now);
        }
        let (roots, uid) = (run.roots.clone(), run.uid);
        // The person's routine, carried on under roots in a drawing whose startup files still wait:
        // from here on its definitions may be automation's, which the startup step must not call.
        if roots.is_some() && self.lisp_startup_pending(uid) {
            self.lisp.autoloaded.insert(uid);
            self.echo("startup LISP is not loaded in this drawing: an agent carried on a LISP routine here first");
        }
        crate::file_access::confine(roots.as_ref(), || f(self));
    }

    /// Run the machine until it finishes or waits.
    fn lisp_drive(&mut self) {
        self.lisp_held(Self::lisp_slices);
    }

    fn lisp_slices(&mut self) {
        loop {
            let Some(mut run) = self.lisp.run.take() else { return };
            if run.waiting.is_some() {
                self.lisp.run = Some(run);
                return;
            }
            // The routine belongs to its drawing; another one became active: stop it.
            if self.state().map(|s| s.uid).ok() != Some(run.uid) {
                self.lisp.run = Some(run);
                self.lisp_abort("Function cancelled");
                return;
            }
            let mut env = self.lisp_env_take();
            value::set_string_budget(run.string_bytes, self.lisp.limits.string_bytes);
            value::set_cell_limit(self.lisp.limits.cells.max(run.cells_at_start));
            // What the routine feeds the command line is the program's input: the command it
            // starts, even when another one is running and the token reaches
            // [`Session::typed`] first, never opens a dialog. Restored after the slice, a panic
            // in it included, so a person's later command keeps its own origin.
            let program_input = std::mem::replace(&mut self.program_input, true);
            // The routine may carry on inside the input that answered it: that point's Z is not
            // the Z of the points the routine gives next.
            let point_z = self.point_z.take();
            let outcome = {
                let machine = &mut run.machine;
                let mut ctx = Ctx { s: self, env: &mut env };
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| machine.run(&mut ctx, SLICE)))
            };
            self.program_input = program_input;
            self.point_z = point_z;
            run.string_bytes = value::string_bytes_used();
            let outcome = match outcome {
                Ok(o) => o,
                Err(p) => {
                    // A panic inside a built-in: put the drawing back as the routine found it.
                    if let Some((doc, sel)) = self.lisp.steps.base.as_ref().or(run.before.as_ref())
                        && let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.uid)
                    {
                        st.restore_drawing(doc.clone());
                        st.selection = sel.clone();
                    }
                    run.handler = true;
                    Outcome::Error(LispError::quit(format!("internal error: {}", crate::guard::message(&*p))))
                }
            };
            let uid = run.uid;
            self.lisp_flush(&mut env, false);
            self.lisp_env_put(uid, env);
            // The work the slice did, which one step can take far past the slice. After a panic
            // `used` is still the previous slice's; the run ends with the error anyway.
            run.steps = run.steps.saturating_add(run.machine.used);
            let cap = if run.answer { ANSWER_CAP } else { BLOCKING_CAP };
            let past_cap = run.steps > cap && matches!(outcome, Outcome::Wait(_));
            if run.blocking && past_cap {
                let msg = if run.answer {
                    format!("expression at a prompt stopped after {ANSWER_CAP} steps; run long routines at Command:, where Esc stops them")
                } else {
                    format!("routine stopped after {BLOCKING_CAP} steps")
                };
                self.lisp.run = Some(run);
                self.lisp_error(LispError::quit(msg));
                return;
            }
            match outcome {
                Outcome::Done(v) => {
                    self.lisp.run = Some(run);
                    self.lisp_end(Ok(v));
                    return;
                }
                Outcome::Error(e) => {
                    self.lisp.run = Some(run);
                    self.lisp_error(e);
                    return;
                }
                Outcome::Wait(Need::Yield) => {
                    // An answer gives the interface a frame where there is one, so Esc reaches
                    // it. A script's line is answered before its next one, so it runs on.
                    let by_frames = run.answer && self.lisp.frames && !self.in_script;
                    if run.blocking && !by_frames {
                        self.lisp.run = Some(run);
                        continue;
                    }
                    run.deferred |= by_frames;
                    run.waiting = Some(Need::Yield);
                    self.lisp.run = Some(run);
                    return;
                }
                Outcome::Wait(Need::Pause) => {
                    // The command `command` left running takes the next input; with none
                    // running there is nothing to wait for.
                    if self.running.is_none() || run.blocking {
                        run.machine.resume(Value::Nil);
                        if run.blocking && self.running.is_some() {
                            self.cancel();
                        }
                        self.lisp.run = Some(run);
                        continue;
                    }
                    run.waiting = Some(Need::Pause);
                    run.pause_mods = self.pending_mods();
                    run.pause_nested = self.suspended.is_some();
                    // (the corner a transparent command of the routine's works out is for the selection it put aside)
                    run.pause_corner = self.awaits_corner() || self.suspended_input.awaits_corner();
                    self.lisp.run = Some(run);
                    return;
                }
                Outcome::Wait(Need::Get(req)) => {
                    let (req, given) = self.lisp_supplied(&mut run.inputs, req);
                    if let Some(v) = given {
                        run.machine.resume(v);
                        self.lisp.run = Some(run);
                        continue;
                    }
                    if run.blocking {
                        run.machine.resume(Value::Nil);
                        self.lisp.run = Some(run);
                        continue;
                    }
                    run.waiting = Some(Need::Get(req));
                    self.lisp.run = Some(run);
                    return;
                }
            }
        }
    }

    /// The value a `get…` call takes from the inputs given up front, `None` when they ran out, and
    /// the request as it then stands. `getangle` and `getorient` read each input as the prompt
    /// would ([`input::GetRequest::supplied`]): one the prompt refuses is echoed with the reason
    /// and the next one is taken, and the first of two points makes the request ask for the
    /// second. The other calls take the input as their value.
    fn lisp_supplied(&mut self, inputs: &mut std::collections::VecDeque<Value>, mut req: input::GetRequest) -> (input::GetRequest, Option<Value>) {
        if !req.reads_supplied() {
            return (req, inputs.pop_front());
        }
        while let Some(v) = inputs.pop_front() {
            match req.supplied(self, &v) {
                input::Answer::Value(v) => return (req, Some(v)),
                input::Answer::Again(msg) => self.echo(msg),
                input::Answer::Second(p) => req = input::with_first(&req, p),
                input::Answer::Ask(next) => req = *next,
            }
        }
        (req, None)
    }

    /// Move printed text to the command history: complete lines, and with `all` the rest too.
    fn lisp_flush(&mut self, env: &mut Env, all: bool) {
        // One pass over the buffer, dropping the printed lines once at the end: draining each line
        // from the front shifted the rest every time, quadratic in newline-dense output.
        let mut done = 0;
        while let Some(i) = env.out.get(done..).and_then(|rest| rest.find('\n')) {
            let line = env.out.get(done..done + i).unwrap_or_default().trim_end_matches('\r').to_string();
            done += i + 1;
            // `(princ "\nText")` after a prompt or a command's echo ends that line instead of
            // leaving an empty one; after LISP's own line it does print an empty line.
            if line.is_empty() && env.printed_at != Some(self.log.len()) {
                env.printed_at = Some(self.log.len());
                continue;
            }
            self.echo(line);
            env.printed_at = Some(self.log.len());
        }
        env.out.drain(..done);
        if all && !env.out.is_empty() {
            let line = std::mem::take(&mut env.out);
            self.echo(line);
            env.printed_at = Some(self.log.len());
        }
    }

    /// The routine finished: print its value (command-line expressions), record its undo step.
    fn lisp_end(&mut self, result: std::result::Result<Value, String>) {
        let Some(mut run) = self.lisp.run.take() else { return };
        // A command a person started while the routine waited is the newer one: it stays.
        if let Some((name, starts)) = run.repeat_as.take() {
            if starts == self.person_starts {
                self.last_command = Some(name.clone());
                self.repeat_lisp = Some((name, run.uid));
            } else if let Some((last, number)) = self.person_last.clone() {
                // The routine's own commands ran after it: the person's command is the repeat.
                self.last_command = Some(last);
                self.repeat_lisp = None;
                self.last_command_number = number;
            }
        }
        let (deferred, handler) = (run.deferred, run.handler);
        let loaded = run.load.take();
        self.lisp.active = false;
        let steps = std::mem::take(&mut self.lisp.steps);
        let mut env = self.lisp.envs.remove(&run.uid).unwrap_or_default();
        // A routine stopped from outside (Esc, a step cap, a panic) leaves its calls on the machine's
        // stack: they give back the values they hid, the handler's calls first, and the stopped
        // routine's after. A routine that finished, or failed inside the machine, has none left.
        run.machine.unbind_all(&mut env);
        if let Some(mut stopped) = run.stopped.take() {
            stopped.unbind_all(&mut env);
        }
        self.lisp_flush(&mut env, true);
        if let (Ok(v), true) = (&result, run.print) {
            let text = value::to_text(v, true);
            if !builtins::is_null_symbol(v) {
                self.echo(text);
            }
        }
        let mut messages = Vec::new();
        let mut steps = steps;
        if let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.uid) {
            // Each drawing gets the step from its own baseline: the one behind the Block Editor
            // too, when the routine ends in the editor it opened.
            if let Some(behind) = steps.behind.take()
                && let Some(be) = &mut st.block_edit
            {
                record_step(&mut be.host, *behind, run.before.clone(), &run.label, &env, &mut messages);
            }
            record_step(st, steps, run.before.take(), &run.label, &env, &mut messages);
        }
        self.lisp_env_put(run.uid, env);
        for message in messages {
            self.echo(message);
        }
        // A file whose load waited for input is loaded when its last form has run, not before: an
        // error, Esc or a stop ends it without the line, and so does a run an `*error*` handler ended.
        if let (Some(shown), Ok(_), false) = (loaded, &result, handler) {
            self.echo(format!("{shown} successfully loaded."));
        }
        self.lisp_last = Some(result);
        // The call that started an answer the frames carried on has returned: nothing reads how
        // it ended, and its value answers the prompt here. A failed answer's `*error*` handler
        // returns no answer.
        if deferred
            && let Some(Ok(v)) = self.lisp_last.take()
            && !handler
            && let Err(e) = self.lisp_answer(v)
        {
            self.echo(e.to_string());
        }
    }

    /// A LISP error: run `*error*` when the routine defined one, else print it.
    fn lisp_error(&mut self, e: LispError) {
        self.lisp_held(|s| s.lisp_fail(e));
    }

    fn lisp_fail(&mut self, e: LispError) {
        let Some(mut run) = self.lisp.run.take() else { return };
        // A block definition the failed routine began is dropped: a later routine's entities
        // would otherwise go into it instead of the drawing (#1662). A definition still spans
        // runs that end normally.
        if let Some(env) = self.lisp.envs.get_mut(&run.uid) {
            env.pending_block = None;
        }
        // The command a failed routine left running is cancelled.
        if self.running.is_some() {
            self.cancel();
        }
        let handler = self.lisp.envs.get(&run.uid).map(|env| env.get("*ERROR*")).unwrap_or_default();
        if !run.handler && matches!(handler, Value::Func(_) | Value::Subr(_)) {
            run.handler = true;
            run.waiting = None;
            run.print = false;
            let mut stopped = std::mem::replace(&mut run.machine, Machine::calling(handler, vec![Value::str(&e.msg)]));
            stopped.keep_bindings();
            run.stopped = Some(stopped);
            self.lisp.run = Some(run);
            self.lisp_drive();
            // The routine failed whatever its handler returned.
            if let Some(Ok(_)) = &self.lisp_last {
                self.lisp_last = Some(Err(e.msg));
            }
            return;
        }
        self.lisp.run = Some(run);
        let mut env = self.lisp_env_take();
        self.lisp_flush(&mut env, true);
        let uid = self.state().map(|s| s.uid).unwrap_or(0);
        self.lisp_env_put(uid, env);
        self.echo(format!("; error: {}", e.msg));
        self.lisp_end(Err(e.msg));
    }

    /// A panic escaped the LISP machinery outside a routine's steps: end the routine, if any,
    /// with an error, so the session stays usable.
    fn lisp_internal_error(&mut self, msg: &str) {
        let msg = format!("internal error: {msg}");
        if self.lisp.run.is_some() {
            if let Some(r) = self.lisp.run.as_mut() {
                // Don't run the routine's own `*error*` after an internal failure.
                r.handler = true;
            }
            self.lisp_error(LispError::quit(msg));
        } else if self.lisp.active {
            self.lisp.active = false;
            self.lisp.steps = RoutineSteps::default();
            self.echo(format!("; error: {msg}"));
            self.lisp_last = Some(Err(msg));
        } else {
            self.echo(format!("; error: {msg}"));
        }
    }

    /// The Block Editor opened or closed in the running routine's drawing: the drawing on screen
    /// is another one, with its own Undo and Redo. Its steps start from it as it is now, and
    /// those of the drawing behind the editor wait for it to come back.
    pub(crate) fn lisp_follow_drawing(&mut self) {
        let Some(uid) = self.routine_steps() else { return };
        let Some(st) = self.docs.iter().find(|d| d.uid == uid) else { return };
        let mut left = std::mem::take(&mut self.lisp.steps);
        let here = Some((st.doc.clone(), st.selection.clone()));
        let mut next = match left.behind.take() {
            Some(behind) => *behind,
            None => RoutineSteps { uid, base: here.clone(), ..RoutineSteps::default() },
        };
        next.arrived = here;
        if st.block_edit.is_some() {
            next.behind = Some(Box::new(left));
        }
        self.lisp.steps = next;
    }

    /// The Block Editor is about to open over the running routine's drawing, and takes a copy of
    /// it that a save puts back: what the routine deleted with `entdel` leaves its hatches now,
    /// as at the routine's end.
    pub(crate) fn lisp_before_editor(&mut self) {
        let Some(uid) = self.routine_steps() else { return };
        let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        let Some((base, _)) = &self.lisp.steps.base else { return };
        // (deleted: there when the step began and gone now; ERASE has unlinked its own already)
        let notes = crate::cmd::hatch::refill_erased_boundaries(&mut st.doc, base, |handle| base.entity(handle).is_some());
        for note in notes {
            self.echo(note);
        }
    }

    /// A save wrote a block into the drawing behind the Block Editor. What the routine did there
    /// before is a step under the save's, and its own steps there from before the save are gone:
    /// U or REDO of one would take the save back with it.
    pub(crate) fn lisp_after_save(&mut self) {
        let Some(uid) = self.routine_steps() else { return };
        let Some(be) = self.docs.iter_mut().find(|d| d.uid == uid).and_then(|d| d.block_edit.as_mut()) else { return };
        let Some(behind) = self.lisp.steps.behind.as_mut() else { return };
        let host = &mut be.host;
        let Some(save) = host.undo.pop() else { return };
        // As at the routine's end, a REFCLOSE Save's barrier stands in for where the routine
        // started, so that Undo cannot go past the saved xref file.
        let evicted = behind.barrier.take();
        let barrier = behind.undo.drain(..).rev().chain(evicted).find(|s| crate::cmd::blocks::refedit::undo_barrier(&save.doc, &s.doc).is_some());
        let base = behind.base.replace((host.doc.clone(), host.selection.clone()));
        // (the drawing before the save holds what the routine did there)
        let step = barrier.or_else(|| {
            let (doc, selection) = base.filter(|(doc, _)| *doc != save.doc)?;
            Some(crate::Snapshot { label: "AutoLISP".into(), doc, selection })
        });
        if let Some(step) = step {
            host.push_undo(step);
        }
        host.push_undo(save);
        behind.redo.clear();
    }

    /// Stop the routine (Esc while it waits, its drawing closed) with `msg` as its error.
    pub fn lisp_abort(&mut self, msg: &str) {
        if self.lisp.run.is_some() {
            self.lisp_error(LispError::quit(msg));
        }
    }

    /// The space change ended the running command, `nested` when it ran inside another. A routine
    /// paused for an input of it stops, as with Esc: its next forms count on that command.
    pub(crate) fn lisp_paused_command_ended(&mut self, nested: bool) {
        if self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Pause)) && (!nested || r.pause_nested)) {
            self.lisp_abort("Function cancelled");
        }
    }

    /// Whether the routine waits for text that takes the whole line a script gives it, spaces
    /// included: `getstring` with its first argument non-nil, or `getfiled` (a file name may have
    /// spaces) except while it asks whether to replace a file (Yes/No). The same holds for a CAD
    /// prompt that takes free text. `getstring` without that argument stops at the first space, so
    /// a script splits its line there as before, and a prompt with keywords still reads a word at
    /// a time.
    pub(crate) fn lisp_takes_line(&self) -> bool {
        let Some(Need::Get(req)) = self.lisp.run.as_ref().and_then(|r| r.waiting.as_ref()) else { return false };
        req.initget.keywords.is_empty()
            && match req.kind {
                input::GetKind::String { spaces } => spaces,
                input::GetKind::File { .. } => req.file.replace.is_none(),
                _ => false,
            }
    }

    /// A routine waits for the user's answer to a `get…` function: its prompt.
    pub(crate) fn lisp_prompt(&self) -> Option<Prompt> {
        match self.lisp.run.as_ref()?.waiting.as_ref()? {
            Need::Get(req) => Some(req.prompt(&self.input_ucs())),
            _ => None,
        }
    }

    /// The rubber band of a waiting `get…` function: a rectangle from `getcorner`'s corner, a
    /// line from the base point of the others. `None` when no routine waits for input.
    pub(crate) fn lisp_preview(&self, cursor: cadcraft_geom::Vec2) -> Option<Vec<cadcraft_doc::EntityKind>> {
        let Need::Get(req) = self.lisp.run.as_ref()?.waiting.as_ref()? else { return None };
        let line =
            |a: cadcraft_geom::Vec2, b: cadcraft_geom::Vec2| cadcraft_doc::EntityKind::Line(cadcraft_doc::Line { a: a.to3(0.0), b: b.to3(0.0) });
        // The base is a UCS point (as the routine gave it); the preview is drawn in world space.
        let ucs = self.input_ucs();
        let Some(bu) = req.first.or(req.base).map(|p| cadcraft_geom::Vec2::new(p[0], p[1])) else { return Some(Vec::new()) };
        let b = ucs.to_wcs(bu);
        Some(match req.kind {
            input::GetKind::Corner => {
                // The rectangle runs along the UCS axes, as the corner it returns is measured.
                let cu = ucs.to_ucs(cursor);
                let (c1, c2) = (ucs.to_wcs(cadcraft_geom::Vec2::new(cu.x, bu.y)), ucs.to_wcs(cadcraft_geom::Vec2::new(bu.x, cu.y)));
                vec![line(b, c1), line(c1, cursor), line(cursor, c2), line(c2, b)]
            }
            input::GetKind::Point | input::GetKind::Dist | input::GetKind::Angle { .. } => vec![line(b, cursor)],
            _ => Vec::new(),
        })
    }

    /// The world Z of the point a waiting `getdist` measures from, once it has one.
    pub(crate) fn lisp_dist_z(&self) -> Option<f64> {
        let Need::Get(req) = self.lisp.run.as_ref()?.waiting.as_ref()? else { return None };
        let [x, y, z] = req.first.or(req.base).filter(|_| matches!(req.kind, input::GetKind::Dist))?;
        Some(self.input_ucs().to_wcs3(cadcraft_geom::Vec3::new(x, y, z)).z)
    }

    /// Give an input to a waiting routine. `true` when the routine took it.
    pub(crate) fn lisp_input(&mut self, input: Input) -> bool {
        let Some(req) = self.lisp.run.as_ref().and_then(|r| match &r.waiting {
            Some(Need::Get(req)) => Some(req.clone()),
            _ => None,
        }) else {
            return false;
        };
        if input == Input::Cancel {
            self.echo("*Cancel*");
            self.lisp_abort("Function cancelled");
            return true;
        }
        match req.answer(self, input) {
            input::Answer::Value(v) => {
                if let Some(r) = self.lisp.run.as_mut() {
                    r.waiting = None;
                    r.machine.resume(v);
                }
                self.lisp_drive();
            }
            // Not an answer this prompt takes: say why and ask again.
            input::Answer::Again(msg) => self.echo(msg),
            // The first of two points: the prompt asks for the second.
            input::Answer::Second(p) => {
                if let Some(r) = self.lisp.run.as_mut() {
                    r.waiting = Some(Need::Get(input::with_first(&req, p)));
                }
            }
            // The prompt goes on as another request (`getfiled`: replace the file, or a name again).
            input::Answer::Ask(next) => {
                if let Some(r) = self.lisp.run.as_mut() {
                    r.waiting = Some(Need::Get(*next));
                }
            }
        }
        true
    }

    /// Where an input is about to go, for [`Self::lisp_after_command_input`].
    pub(crate) fn input_target(&self) -> InputTarget {
        InputTarget { nested: self.suspended.is_some(), refusals: self.refusals, corner: false }
    }

    /// After an input at the running command: a routine paused for it carries on. `to` is where the input went
    /// ([`Self::input_target`], taken before it) and `taken` is what took it ([`Self::modifier_input`]). The pause
    /// goes on waiting after an input the command refused, and after one for a transparent command started during the
    /// pause. A point modifier the routine gave itself (`"_from" pause`) is what the pause waits for; one the user
    /// added at the pause only helps to make its point, so it goes on waiting then too. In the same way a corner
    /// answers a pause for a window the routine began, and not one for a whole selection.
    pub(crate) fn lisp_after_command_input(&mut self, to: InputTarget, taken: Option<usize>) {
        let pending = self.pending_mods();
        let nested = self.suspended.is_some();
        let refused = self.refusals != to.refusals;
        let awaits_corner = self.awaits_corner();
        let Some(r) = self.lisp.run.as_mut().filter(|r| matches!(r.waiting, Some(Need::Pause))) else { return };
        let awaited = !to.nested || r.pause_nested;
        let given = taken.is_some_and(|depth| depth <= r.pause_mods) || (to.corner && r.pause_corner);
        if !refused && awaited && given {
            r.waiting = None;
            r.machine.resume(Value::Nil);
            self.lisp_drive();
        } else {
            // A modifier or a transparent command of the routine's own that is gone (a snap that found nothing,
            // CAL ending with a value) is no longer waited for.
            r.pause_mods = r.pause_mods.min(pending);
            r.pause_nested &= nested;
            // (inside a transparent command the selection is put aside, and comes back when that ends)
            r.pause_corner &= nested || awaits_corner;
        }
    }

    /// Whether commands' undo steps go into a running routine's (one step per routine).
    pub(crate) fn lisp_groups_undo(&self) -> bool {
        self.lisp.active
    }

    /// A command ends, `nested` when it ran inside another. Whether the running routine was
    /// started in it (an expression typed at its prompt, or at the prompt of a transparent command
    /// inside it) rather than having started it: such a command began before the routine, so its
    /// undo step is its own.
    pub(crate) fn lisp_host_ends(&mut self, nested: bool) -> bool {
        let depth = 1 + u8::from(nested);
        if !self.lisp.active || depth > self.lisp.hosts {
            return false;
        }
        self.lisp.hosts = depth - 1;
        true
    }

    /// A command ended inside the running routine, begun in the drawing `drawing`. One that began
    /// before the Block Editor opened or closed has a `snap` of another drawing than the one on
    /// screen: here its step starts from this drawing as it last came on screen.
    pub(crate) fn lisp_record_command(&mut self, drawing: u64, snap: crate::Snapshot) {
        let Ok(st) = self.state() else { return };
        let snap = if st.shown_drawing_id == drawing {
            Some(snap)
        } else {
            let arrived = self.lisp.steps.arrived.as_ref().filter(|(doc, _)| !Arc::ptr_eq(doc, &st.doc));
            arrived.map(|(doc, selection)| crate::Snapshot { doc: doc.clone(), selection: selection.clone(), ..snap })
        };
        if let Some(snap) = snap {
            self.lisp_record_step(snap);
        }
    }

    /// A command the running routine ran changed the drawing (`snap` holds it as it was): U inside
    /// the routine takes it back, as AutoCAD's does, while the routine stays one undo step. UNDO
    /// Control One keeps only the last, None none.
    pub(crate) fn lisp_record_step(&mut self, snap: crate::Snapshot) {
        let Some(uid) = self.routine_steps() else { return };
        let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        // A command ends what REDO could bring back, the drawing's own steps too.
        st.redo.clear();
        let control = st.undo_ctl.control;
        let doc = &st.doc;
        let steps = &mut self.lisp.steps;
        steps.redo.clear();
        let keep_barrier = |slot: &mut Option<crate::Snapshot>, evicted: crate::Snapshot| {
            if crate::cmd::blocks::refedit::undo_barrier(doc, &evicted.doc).is_some() {
                *slot = Some(evicted);
            }
        };
        match control {
            undoctl::Control::None => {
                steps.undo.clear();
                steps.barrier = None;
            }
            undoctl::Control::One => {
                for evicted in steps.undo.drain(..) {
                    keep_barrier(&mut steps.barrier, evicted);
                }
                steps.undo.push_back(snap);
            }
            // As many as the drawing keeps.
            undoctl::Control::All => {
                steps.undo.push_back(snap);
                while steps.undo.len() > undoctl::MAX_UNDO {
                    if let Some(evicted) = steps.undo.pop_front() {
                        keep_barrier(&mut steps.barrier, evicted);
                    }
                }
            }
        }
    }

    /// U (or with `redo`, REDO) inside the running routine: take its last command back (or bring
    /// back what U took). None when it has none left, and the drawing's own steps go on from there.
    pub(crate) fn lisp_take_back(&mut self, redo: bool) -> Option<String> {
        let uid = self.routine_steps()?;
        let st = self.docs.iter_mut().find(|d| d.uid == uid)?;
        let steps = &mut self.lisp.steps;
        let (from, to) = if redo { (&mut steps.redo, &mut steps.undo) } else { (&mut steps.undo, &mut steps.redo) };
        let cur = st.swap_in(from.pop_back()?);
        let label = cur.label.clone();
        to.push_back(cur);
        Some(label)
    }

    /// Why U may not take back the running routine's last step: it would undo a REFCLOSE Save
    /// that already wrote an xref's file ([`crate::cmd::blocks::refedit::undo_barrier`]).
    pub(crate) fn lisp_undo_barrier(&self) -> Option<String> {
        let uid = self.routine_steps()?;
        let st = self.docs.iter().find(|d| d.uid == uid)?;
        let steps = &self.lisp.steps;
        // A barrier evicted from `undo` sits below every step still in it; U reaches it only once
        // those steps are gone.
        let snap = steps.undo.back().or(steps.barrier.as_ref())?;
        crate::cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc)
    }

    /// The drawing before each step U would take back of the running routine, last first; empty when
    /// none runs in the active drawing.
    pub(crate) fn lisp_steps_back(&self) -> Vec<&Drawing> {
        if self.routine_steps().is_none() {
            return Vec::new();
        }
        let steps = &self.lisp.steps;
        steps.undo.iter().rev().chain(&steps.barrier).map(|s| &*s.doc).collect()
    }

    /// Whether the running routine has an undo step of its own that `U` would take back before
    /// reaching the drawing's undo stack.
    pub(crate) fn lisp_has_undo_step(&self) -> bool {
        self.routine_steps().is_some() && (!self.lisp.steps.undo.is_empty() || self.lisp.steps.barrier.is_some())
    }

    /// Whether the running routine was started inside a host command that is still running.
    pub(crate) fn lisp_has_host_command(&self) -> bool {
        self.lisp.active && self.lisp.hosts > 0
    }

    /// Why aborting the waiting LISP routine and undoing its folded step would cross a REFCLOSE
    /// Save that already wrote an xref's file: either one of the routine's recorded steps or its
    /// starting snapshot holds that xref edit before the save.
    pub(crate) fn lisp_cancel_undo_barrier(&self) -> Option<String> {
        let uid = self.routine_steps()?;
        let st = self.docs.iter().find(|d| d.uid == uid)?;
        for snap in self.lisp.steps.undo.iter().rev().chain(self.lisp.steps.barrier.iter()) {
            if let Some(why) = crate::cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc) {
                return Some(why);
            }
        }
        let base = self.lisp.steps.base.as_ref().or_else(|| self.lisp.run.as_ref()?.before.as_ref())?;
        crate::cmd::blocks::refedit::undo_barrier(&st.doc, &base.0)
    }

    /// Whether aborting the waiting LISP routine will push a folded undo step onto the active
    /// drawing's undo stack.
    pub(crate) fn lisp_cancel_records_step(&self) -> bool {
        let Some(uid) = self.routine_steps() else { return false };
        let Some(st) = self.docs.iter().find(|d| d.uid == uid) else { return false };
        if st.undo_ctl.control == undoctl::Control::None {
            return false;
        }
        let Some((doc, _)) = self.lisp.steps.base.as_ref().or_else(|| self.lisp.run.as_ref()?.before.as_ref()) else {
            return false;
        };
        !(Arc::ptr_eq(doc, &st.doc) || (doc.model.content_token() == st.doc.model.content_token() && *doc == st.doc))
    }

    /// U or REDO inside the running routine went on to the drawing's steps before it: the
    /// routine's own undo step starts from the drawing as that left it, and REDO brings back that
    /// step before what U took back of the routine's.
    pub(crate) fn lisp_rebase(&mut self) {
        if self.routine_steps().is_none() {
            return;
        }
        if let Ok(st) = self.state() {
            self.lisp.steps.base = Some((st.doc.clone(), st.selection.clone()));
            self.lisp.steps.redo.clear();
        }
    }

    /// The steps of the routine running in the active drawing, to put back with
    /// [`Self::lisp_restore_steps`] when an edit that recorded one is refused after all.
    pub(crate) fn lisp_keep_steps(&self) -> Option<KeptSteps> {
        let uid = self.routine_steps()?;
        Some(KeptSteps { uid, undo: self.lisp.steps.undo.clone(), redo: self.lisp.steps.redo.clone() })
    }

    /// Put back what [`Self::lisp_keep_steps`] kept, if that routine still runs.
    pub(crate) fn lisp_restore_steps(&mut self, kept: KeptSteps) {
        if self.lisp.active && self.lisp.steps.uid == kept.uid {
            self.lisp.steps.undo = kept.undo;
            self.lisp.steps.redo = kept.redo;
        }
    }

    /// The active drawing's uid when a routine runs in it.
    fn routine_steps(&self) -> Option<u64> {
        let uid = self.state().ok()?.uid;
        (self.lisp.active && self.lisp.steps.uid == uid).then_some(uid)
    }

    /// The commands the active drawing's LISP defines (`c:` functions), uppercase and sorted.
    pub fn lisp_commands(&self) -> Vec<String> {
        let Ok(uid) = self.state().map(|s| s.uid) else { return Vec::new() };
        let Some(env) = self.lisp.envs.get(&uid) else { return Vec::new() };
        let mut names: Vec<String> = env
            .globals
            .iter()
            .filter(|(name, f)| name.name().starts_with("C:") && matches!(f, Value::Func(_) | Value::Subr(_)))
            .filter_map(|(name, _)| name.name().strip_prefix("C:").filter(|n| !n.is_empty()).map(str::to_string))
            .collect();
        names.sort();
        names
    }

    /// A `c:` function for a command name typed at the command line.
    pub(crate) fn lisp_command(&self, name: &str) -> Option<Value> {
        if self.lisp.active {
            return None;
        }
        let uid = self.state().ok()?.uid;
        let f = self.lisp.envs.get(&uid)?.get(&format!("C:{name}"));
        matches!(f, Value::Func(_) | Value::Subr(_)).then_some(f)
    }

    /// Run a `c:` command.
    pub(crate) fn lisp_run_command(&mut self, name: &str, f: Value) -> crate::Result<()> {
        self.lisp_call(f, name.to_ascii_uppercase()).map(|_| ())
    }
}

impl LispState {
    /// The texts loaded by name, those of automation roots (`confined`) or the person's.
    fn texts(&mut self, confined: bool) -> &mut HashMap<String, String> {
        if confined { &mut self.confined_files } else { &mut self.files }
    }
}

pub(crate) use drawing::from_json as drawing_from_json;
pub(crate) use drawing::{load_source, support_file};

impl Session {
    /// A file APPLOAD loaded, by its name (with or without `.lsp`, any case).
    pub(crate) fn lisp_file(&self, name: &str) -> Option<String> {
        let key = file_key(name);
        let confined = crate::file_access::current().and_then(|_| self.lisp.confined_files.get(&key));
        confined.or_else(|| self.lisp.files.get(&key)).cloned()
    }

    /// Load a LISP file (APPLOAD, a dropped `.lsp` file): its forms run in the active drawing,
    /// and `(load name)` finds it later even where there is no file system. `blocking`: run to
    /// the end (programmatic calls).
    pub fn lisp_load(&mut self, name: &str, text: &str, blocking: bool) -> crate::Result<Option<std::result::Result<Value, String>>> {
        let key = file_key(name);
        let confined = crate::file_access::current().is_some();
        let before = self.lisp.texts(confined).insert(key.clone(), text.to_string());
        // A load the start refuses (a routine is running, the text does not read) leaves what was
        // registered under the name as it was; the file's own forms still find their source by name.
        let r = match self.lisp_eval(text, false, blocking, Vec::new()) {
            Ok(r) => r,
            Err(e) => {
                match before {
                    Some(old) => self.lisp.texts(confined).insert(key, old),
                    None => self.lisp.texts(confined).remove(&key),
                };
                return Err(e);
            }
        };
        let shown = std::path::Path::new(name).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(name).to_string();
        // A file still waiting for input has not loaded: `lisp_end` says so when it has.
        if r.is_none()
            && let Some(run) = self.lisp.run.as_mut()
        {
            run.load = Some(shown);
        } else if !matches!(r, Some(Err(_))) {
            self.echo(format!("{shown} successfully loaded."));
        }
        Ok(r)
    }
}

fn file_key(name: &str) -> String {
    let base = std::path::Path::new(&name.replace('\\', "/")).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(name).to_ascii_lowercase();
    base.strip_suffix(".lsp").map(str::to_string).unwrap_or(base)
}

#[cfg(test)]
mod curve_props;
#[cfg(test)]
mod curve_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ucs_tests;

#[cfg(test)]
mod block_tests;
