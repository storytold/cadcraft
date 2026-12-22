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
mod objects;
pub mod read;
mod startup;
mod system;
pub mod value;

use std::collections::HashMap;
use std::sync::Arc;

use cadcraft_doc::{Drawing, Handle};

use crate::{CommandSpec, Input, Prompt, Session, undoctl};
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
    pub deleted: HashMap<Handle, (cadcraft_doc::Space, Arc<cadcraft_doc::Entity>)>,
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
    /// The number of the routine running now, or of the last one: each start takes the next, so
    /// a command can tell the routine that started it from a later one ([`Session::lisp_routine`]).
    routine: u64,
    /// A routine's waiting `get…` prompt, set aside while a person's own command takes the input
    /// at a clean keyword wait ([`Session::lisp_takes_its_own_step`]); put back when it ends.
    held: Option<Need>,
    /// The running routine's own undo steps (also while its machine is out of `run`).
    steps: RoutineSteps,
    /// Files loaded by APPLOAD, by name, for `(load name)` where there is no file system.
    files: HashMap<String, String>,
    /// Where startup files are read from (see `startup.rs`).
    support_dir: Option<std::path::PathBuf>,
    /// Drawings that had their startup files.
    autoloaded: std::collections::HashSet<u64>,
    /// `acad.lsp` was loaded this session.
    acad_loaded: bool,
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
    /// Where the routine's undo step starts, when U or REDO inside it went on to the drawing's
    /// own steps; else where the routine started.
    base: Option<(Arc<Drawing>, Vec<Handle>)>,
    /// The commands the routine was started in that still run: the one an expression was typed
    /// at the prompt of, and the one that command interrupted when it is transparent. What they
    /// did is their own undo step, not the routine's ([`Session::lisp_host_ends`]).
    hosts: u8,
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

/// A routine on its way: the machine, what it waits for, and its undo step.
struct Run {
    machine: Machine,
    /// The drawing it runs in.
    uid: u64,
    waiting: Option<Need>,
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
    /// An expression typed at a command's prompt ([`Session::lisp_eval_answer`]): blocking, with
    /// [`ANSWER_CAP`] steps instead of [`BLOCKING_CAP`].
    answer: bool,
    /// An answer the frames carry on ([`Session::lisp_by_frames`]): its value goes to the prompt
    /// when it ends, since the call that started it has returned.
    deferred: bool,
    /// Steps taken, for the caps on blocking runs and on routines run on without frames.
    steps: u64,
    /// The `*error*` handler is the one running.
    handler: bool,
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

    /// The number of the routine running now, if one runs: a later routine has another number.
    pub(crate) fn lisp_routine(&self) -> Option<u64> {
        self.lisp.active.then_some(self.lisp.routine)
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
        self.lisp.active = true;
        self.lisp.routine = self.lisp.routine.wrapping_add(1);
        let st = self.state()?;
        let before = Some((st.doc.clone(), st.selection.clone()));
        let uid = st.uid;
        let hosts = u8::from(self.running.is_some()) + u8::from(self.suspended.is_some());
        self.lisp.steps = RoutineSteps { uid, hosts, ..RoutineSteps::default() };
        // What an earlier routine left when it ended in a later frame or at a later input, where
        // no call was waiting for it, is not this one's.
        self.lisp_last = None;
        self.lisp.run = Some(Box::new(Run {
            machine,
            uid,
            waiting: None,
            print,
            label,
            before,
            inputs: inputs.into(),
            blocking,
            answer,
            deferred: false,
            steps: 0,
            handler: false,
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

    /// A routine owns the drawing: it takes the next input, and every change made while it runs is
    /// its single undo step. A script's lines and the commands the routine runs itself
    /// ([`Session::lisp_program_input`]) are the program's input, not someone else's, so they are
    /// not refused by it.
    pub fn lisp_owns_drawing(&self) -> bool {
        self.lisp_running() && !self.program_input && !self.in_script
    }

    /// Whether `spec`, run with `params`, must not run from outside the routine that owns the
    /// drawing: it would change the drawing, a viewport's stored view or the steps U takes, and so
    /// join the routine's undo step or take back what it holds
    /// ([`CommandSpec::changes_drawing`]). Asked at dispatch with the request's own parameters, so
    /// a view command is judged by the viewport that is active then and ZOOM by the mode it is
    /// asked for. A start that cannot know its parameters yet ([`Session::start`]) asks with none;
    /// a command whose later input decides its effect checks it again there (ZOOM's Previous before
    /// it pops the history). A person's own undoable command at a clean keyword wait takes its own
    /// step instead ([`Session::lisp_takes_its_own_step`]).
    pub fn lisp_owns_change(&self, spec: &CommandSpec, params: &serde_json::Value) -> bool {
        self.lisp_owns_drawing() && spec.changes_drawing(self, params)
    }

    /// Whether a command line that names `spec` must not be fed to the prompt the routine owns:
    /// the command could change the drawing or the steps U takes with the input the line carries
    /// ([`CommandSpec::may_change_drawing`]), as ZOOM's Previous would put back a twist. Judged
    /// from the name alone, before any of the line's tokens can answer the routine.
    pub fn lisp_owns_typed_command(&self, spec: &CommandSpec) -> bool {
        self.lisp_owns_drawing() && spec.may_change_drawing(self)
    }

    /// The routine owns the drawing's next input: it is running and waiting, and no person's own
    /// command has set its keyword prompt aside for the input
    /// ([`Session::lisp_takes_its_own_step`]). A script's lines and the commands the routine runs
    /// itself ([`Session::lisp_program_input`]) are the program's input, not someone else's, so
    /// they are not refused by it.
    pub fn lisp_owns_input(&self) -> bool {
        self.lisp_owns_drawing() && self.lisp.held.is_none()
    }

    /// Whether the routine's keyword prompt is set aside for a person's command.
    pub(crate) fn lisp_holds_prompt(&self) -> bool {
        self.lisp.held.is_some()
    }

    /// Whether live view navigation would write the drawing now: a routine owns the drawing and the
    /// active unlocked layout viewport keeps the view in its entity ([`Session::view_writes_drawing`]),
    /// so a pan or zoom would join the routine's undo step. Model space, paper space and a locked
    /// viewport keep the view in the session, so they stay free to move, as do the routine's own
    /// commands and its point input.
    pub fn lisp_owns_view(&self) -> bool {
        self.lisp_owns_drawing() && self.view_writes_drawing()
    }

    /// The routine waits at a keyword prompt that takes only its keywords (and Enter): no point,
    /// number, file name or free text. A command it paused in, a `*error*` handler, or a routine
    /// that already changed the drawing or its undo history owns its step and cannot be interrupted.
    /// Otherwise a person's own undoable command may run, with the prompt set aside and put back
    /// ([`Session::lisp_takes_its_own_step`]). A `getkword` that also takes any text (INITGET
    /// bit 128) is not this: the command line would answer it.
    pub fn lisp_keyword_wait(&self) -> bool {
        let Some(run) = self.lisp.run.as_ref() else { return false };
        let steps = &self.lisp.steps;
        if self.running.is_some() || run.handler || steps.base.is_some() || !steps.undo.is_empty() || !steps.redo.is_empty() {
            return false;
        }
        matches!(&run.waiting, Some(Need::Get(req)) if req.kind == input::GetKind::Kword && req.initget.bits & 128 == 0)
            && run.before.as_ref().is_some_and(|(before, _)| self.state().is_ok_and(|st| st.uid == run.uid && Arc::ptr_eq(before, &st.doc)))
    }

    /// Whether a person's own command `spec` may start at a clean keyword wait
    /// ([`Session::lisp_keyword_wait`]) and be a step of the drawing itself: it records an undo
    /// step (`spec.undoable`), so it neither joins the routine's single step nor takes anything
    /// back. Its input is its own: the routine's prompt is set aside until the command ends, then
    /// put back where it waited. A command with no step of its own (U, UNDO, REDO, a viewport's
    /// stored view, a block save) would change what the routine holds without one, and is still
    /// refused.
    pub fn lisp_takes_its_own_step(&self, spec: &CommandSpec) -> bool {
        self.lisp_owns_input() && spec.undoable && self.lisp_keyword_wait()
    }

    /// Set the routine's waiting `get…` prompt aside for a person's own command
    /// ([`Session::lisp_takes_its_own_step`]).
    pub(crate) fn lisp_hold_prompt(&mut self) {
        if self.lisp.held.is_some() {
            return;
        }
        let Some(run) = self.lisp.run.as_mut() else { return };
        self.lisp.held = run.waiting.take();
    }

    /// Put the routine's prompt back where it waited. A routine that ended meanwhile, or a handler
    /// that took over, keeps no prompt: the one it held is gone with it.
    pub(crate) fn lisp_release_prompt(&mut self) {
        let Some(need) = self.lisp.held.take() else { return };
        if let Some(run) = self.lisp.run.as_mut()
            && run.waiting.is_none()
        {
            // The command owns its separate step. The routine's step starts after it.
            if let Some(st) = self.docs.iter().find(|st| st.uid == run.uid) {
                run.before = Some((st.doc.clone(), st.selection.clone()));
            }
            run.waiting = Some(need);
        }
    }

    /// The routine is paused in a command (`pause`): the command takes the next input, and a
    /// person's own command may replace it after cancelling it. Any other waiting state, including
    /// a `get…` prompt while a command happens to run, is not a replacement.
    pub fn lisp_paused_in_command(&self) -> bool {
        self.running.is_some() && self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Pause)))
    }

    /// A value the frames are working out for the running command's prompt
    /// ([`Session::lisp_settle_answer`] answers it before the next input): ending that command is
    /// the value's own. A routine yielding on its own is not this.
    pub fn lisp_answers_prompt(&self) -> bool {
        self.running.is_some() && self.lisp.run.as_ref().is_some_and(|r| r.deferred && matches!(r.waiting, Some(Need::Yield)))
    }

    /// Whether the running command holds the routine that owns the drawing: the routine is paused
    /// in it (`pause`), or a value the frames are working out answers its prompt. The undo routes
    /// end that command first ([`CommandSpec::ends_running_command`]); a routine yielding on its
    /// own, or waiting for a `get…` prompt of its own, is not theirs to end.
    pub fn lisp_held_by_command(&self) -> bool {
        self.lisp_paused_in_command() || self.lisp_answers_prompt()
    }

    /// [`Session::lisp_held_by_command`] for the command taking an input now, which is out of
    /// `running` while it does: the routine paused for that input, or works out the value that
    /// answers it.
    pub(crate) fn lisp_held_by_fed_command(&self) -> bool {
        self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Pause)) || (r.deferred && matches!(r.waiting, Some(Need::Yield))))
    }

    /// Whether the prompt waiting now takes `text` as one input, as the command line reads one
    /// there: the routine's own `get…` prompt by its kind ([`input::GetRequest::takes`]), else the
    /// command it paused in by the keywords, points, distances and numbers that prompt accepts, or
    /// any word where it takes free text. A command line that names a drawing command must not be
    /// read as the answer of a prompt that does not take it; one it does take is still an answer,
    /// so a person can give the routine what it asks for. Non-mutating, so a refusal changes
    /// nothing. A keyword can answer by itself; it does not make the first word of a drawing
    /// command with arguments an answer.
    pub(crate) fn prompt_takes(&self, text: &str, allow_keyword: bool) -> bool {
        let t = text.trim();
        if let Some(Need::Get(req)) = self.lisp.run.as_ref().and_then(|r| r.waiting.as_ref()) {
            return req.takes(self, t, allow_keyword);
        }
        let Some(p) = self.current_prompt() else { return false };
        if t.is_empty() {
            return p.accept.enter;
        }
        if (allow_keyword && p.match_typed_keyword(t).is_some()) || (p.accept.select && Self::selection_word_takes_input(t, allow_keyword)) {
            return true;
        }
        if allow_keyword && p.takes_block && (self.doc().is_ok_and(|doc| doc.block(t).is_some()) || self.greek_block_name(t).is_some()) {
            return true;
        }
        if crate::pointmod::accepts(&p) && self.parse_modifier(&p, t).is_some() {
            return true;
        }
        if self.lisp_paused_in_command() && self.names_transparent_command(t) {
            return true;
        }
        if p.accept.point && self.parse_typed_point(t, self.last_point).is_some() {
            return true;
        }
        if self.direct_distance_point(&p, t).is_some() {
            return true;
        }
        if p.accept.number && crate::units::parse_distance(t).is_some() {
            return true;
        }
        p.accept.text && !p.accept.point && !p.accept.number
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

    /// Run the machine until it finishes or waits.
    fn lisp_drive(&mut self) {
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
            let outcome = {
                let machine = &mut run.machine;
                let mut ctx = Ctx { s: self, env: &mut env };
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| machine.run(&mut ctx, SLICE)))
            };
            self.program_input = program_input;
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
        // The prompt a command held for the routine is gone with the routine.
        self.lisp.held = None;
        let (deferred, handler) = (run.deferred, run.handler);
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
        let mut hatch_messages = Vec::new();
        if let Some((doc, sel)) = steps.base.or(run.before)
            && let Some(st) = self.docs.iter_mut().find(|d| d.uid == run.uid)
            && !Arc::ptr_eq(&doc, &st.doc)
        {
            // Direct erasures do not run the command's association pass. Keep their hatch edits
            // together with the routine's other changes in the same Undo step.
            if !env.deleted.is_empty() {
                hatch_messages = crate::cmd::hatch::refill_erased_boundaries(&mut st.doc, &doc, |handle| env.deleted.contains_key(&handle));
            }
            // Restoring drawing settings can change the Arc without leaving an edit to undo.
            if sel == st.selection && doc.model.content_token() == st.doc.model.content_token() && doc == st.doc {
                // Keep the saved Arc if the routine saved this drawing after restoring its settings.
                if !Arc::ptr_eq(&st.doc, &st.saved) {
                    st.doc = doc;
                }
            } else {
                st.push_undo(crate::Snapshot { label: run.label.clone(), doc, selection: sel });
                st.revision += 1;
            }
        }
        self.lisp_env_put(run.uid, env);
        for message in hatch_messages {
            self.echo(message);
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
        let Some(mut run) = self.lisp.run.take() else { return };
        // The routine fails from where it waits: no prompt is held for it any more.
        self.lisp.held = None;
        run.waiting = None;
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

    /// Stop the routine (Esc while it waits, its drawing closed) with `msg` as its error.
    pub fn lisp_abort(&mut self, msg: &str) {
        if self.lisp.run.is_some() {
            self.lisp_error(LispError::quit(msg));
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

    /// After the running command took an input: a routine paused for it carries on.
    pub(crate) fn lisp_after_command_input(&mut self) {
        if self.lisp.run.as_ref().is_some_and(|r| matches!(r.waiting, Some(Need::Pause))) {
            if let Some(r) = self.lisp.run.as_mut() {
                r.waiting = None;
                r.machine.resume(Value::Nil);
            }
            self.lisp_drive();
        }
    }

    /// Whether commands' undo steps go into a running routine's (one step per routine). While a
    /// person's own command holds the routine's keyword prompt
    /// ([`Session::lisp_takes_its_own_step`]), it records its own step instead.
    pub(crate) fn lisp_groups_undo(&self) -> bool {
        self.lisp.active && self.lisp.held.is_none()
    }

    /// A command ends, `nested` when it ran inside another. Whether the running routine was
    /// started in it (an expression typed at its prompt, or at the prompt of a transparent command
    /// inside it) rather than having started it: such a command began before the routine, so its
    /// undo step is its own.
    pub(crate) fn lisp_host_ends(&mut self, nested: bool) -> bool {
        let depth = 1 + u8::from(nested);
        if !self.lisp.active || depth > self.lisp.steps.hosts {
            return false;
        }
        self.lisp.steps.hosts = depth - 1;
        true
    }

    /// A command the running routine ran changed the drawing (`snap` holds it as it was): U inside
    /// the routine takes it back, as AutoCAD's does, while the routine stays one undo step. UNDO
    /// Control One keeps only the last, None none.
    pub(crate) fn lisp_record_step(&mut self, snap: crate::Snapshot) {
        let Some(uid) = self.routine_steps() else { return };
        let mut control = undoctl::Control::All;
        // A command ends what REDO could bring back, the drawing's own steps too.
        if let Some(st) = self.docs.iter_mut().find(|d| d.uid == uid) {
            st.redo.clear();
            control = st.undo_ctl.control;
        }
        let steps = &mut self.lisp.steps;
        steps.redo.clear();
        match control {
            undoctl::Control::None => steps.undo.clear(),
            undoctl::Control::One => {
                steps.undo.clear();
                steps.undo.push_back(snap);
            }
            // As many as the drawing keeps.
            undoctl::Control::All => {
                steps.undo.push_back(snap);
                if steps.undo.len() > undoctl::MAX_UNDO {
                    steps.undo.pop_front();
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
        let snap = self.lisp.steps.undo.back()?;
        crate::cmd::blocks::refedit::undo_barrier(&st.doc, &snap.doc)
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

pub(crate) use drawing::from_json as drawing_from_json;
pub(crate) use drawing::{load_source, support_file};

impl Session {
    /// A file APPLOAD loaded, by its name (with or without `.lsp`, any case).
    pub(crate) fn lisp_file(&self, name: &str) -> Option<String> {
        let key = file_key(name);
        self.lisp.files.get(&key).cloned()
    }

    /// Load a LISP file (APPLOAD, a dropped `.lsp` file): its forms run in the active drawing,
    /// and `(load name)` finds it later even where there is no file system. `blocking`: run to
    /// the end (programmatic calls).
    pub fn lisp_load(&mut self, name: &str, text: &str, blocking: bool) -> crate::Result<Option<std::result::Result<Value, String>>> {
        self.lisp.files.insert(file_key(name), text.to_string());
        let r = self.lisp_eval(text, false, blocking, Vec::new())?;
        if !matches!(r, Some(Err(_))) {
            let shown = std::path::Path::new(name).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(name).to_string();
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
