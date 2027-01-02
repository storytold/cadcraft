//! Last-resort panic guard around interactive commands. `Session::execute` and interactive input
//! already catch a panicking command; this wrapper does the same for the rest of a command
//! machine: its factory, `begin` (the first step of `Session::start`), `prompt` and `preview`
//! (called by the UI every frame). A panic ends the command with an internal error instead of
//! taking down the app: from `begin` or `input` at once (the session restores the drawing), from
//! `prompt` or `preview` (which can't end the command) at the next input, with a fallback prompt
//! and no preview until then.

use std::any::Any;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};

use cadcraft_doc::{Drawing, EntityKind};
use cadcraft_geom::Vec2;

use crate::cmd::Factory;
use crate::{Accept, EngineError, Input, Interactive, Prompt, Result, Session, Step};

pub(crate) struct Guarded {
    inner: Box<dyn Interactive>,
    /// What panicked in `prompt` or `preview`; the command ends at the next input.
    broken: Cell<Option<&'static str>>,
}

pub(crate) fn message(p: &(dyn Any + Send)) -> String {
    p.downcast_ref::<&str>().map(ToString::to_string).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "panic".into())
}

impl Guarded {
    /// Create the machine of command `id` and wrap it.
    pub(crate) fn create(id: &str, factory: Factory, s: &Session) -> Result<Box<dyn Interactive>> {
        let inner = catch_unwind(AssertUnwindSafe(|| factory(s))).map_err(|p| EngineError::Internal(id.into(), message(&*p)))??;
        Ok(Box::new(Guarded { inner, broken: Cell::new(None) }))
    }

    /// Wrap a machine created by other means (the hot-grip edit).
    pub(crate) fn wrap(inner: Box<dyn Interactive>) -> Box<dyn Interactive> {
        Box::new(Guarded { inner, broken: Cell::new(None) })
    }

    fn internal(&self, p: &(dyn Any + Send)) -> EngineError {
        EngineError::Internal(self.inner.name().to_ascii_lowercase(), message(p))
    }
}

impl Interactive for Guarded {
    fn vertex_markers(&self, s: &Session) -> Vec<(Vec2, bool)> {
        if self.broken.get().is_some() {
            return Vec::new();
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.vertex_markers(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in vertex markers"));
            Vec::new()
        })
    }
    /// Whether the pending point identifies a vertex directly under the pointer.
    fn picks_raw_vertex(&self) -> bool {
        self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.picks_raw_vertex())).unwrap_or(false)
    }

    fn exclusive_undo_batch(&self) -> bool {
        if self.broken.get().is_some() {
            return true;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.exclusive_undo_batch())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in undo batch"));
            true
        })
    }

    fn holds_point(&self) -> bool {
        self.broken.get().is_some() || catch_unwind(AssertUnwindSafe(|| self.inner.holds_point())).unwrap_or(true)
    }

    fn holds_object(&self) -> bool {
        self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.holds_object())).unwrap_or(false)
    }

    fn group_named(&mut self, old: &str, new: Option<&str>) {
        if self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.group_named(old, new))).is_err() {
            self.broken.set(Some("panic in group name"));
        }
    }

    fn parameter_named(&mut self, was: &Drawing, old: &str, new: &str) {
        if self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.parameter_named(was, old, new))).is_err() {
            self.broken.set(Some("panic in parameter name"));
        }
    }

    fn name(&self) -> &'static str {
        self.inner.name()
    }
    fn prompt(&self, s: &Session) -> Prompt {
        if self.broken.get().is_none() {
            match catch_unwind(AssertUnwindSafe(|| self.inner.prompt(s))) {
                // Pending point modifiers (FROM, M2P…) ask for their points in its place.
                Ok(p) => return s.overlay_prompt(p),
                Err(_) => self.broken.set(Some("panic in prompt")),
            }
        }
        Prompt::new("Internal error; press Enter to end the command", Accept::TEXT)
    }
    fn input(&mut self, s: &mut Session, i: Input) -> Result<Step> {
        if let Some(m) = self.broken.get() {
            return Err(EngineError::Internal(self.inner.name().to_ascii_lowercase(), m.into()));
        }
        catch_unwind(AssertUnwindSafe(|| {
            self.inner.before_input(s);
            let step = self.inner.input(s, i);
            self.inner.after_input(s);
            step
        }))
        .unwrap_or_else(|p| Err(self.internal(&*p)))
    }
    fn begin(&mut self, s: &mut Session) -> Result<Step> {
        catch_unwind(AssertUnwindSafe(|| self.inner.begin(s))).unwrap_or_else(|p| Err(self.internal(&*p)))
    }
    fn adopt_clipboard(&mut self, s: &Session) -> bool {
        self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.adopt_clipboard(s))).unwrap_or(false)
    }
    fn cancelled(&mut self, s: &mut Session) {
        if self.broken.get().is_none()
            && let Err(p) = catch_unwind(AssertUnwindSafe(|| self.inner.cancelled(s)))
        {
            let e = self.internal(&*p);
            s.echo(e.to_string());
        }
    }
    fn modifiers_dropped(&mut self, s: &mut Session) {
        if self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.modifiers_dropped(s))).is_err() {
            self.broken.set(Some("panic in dropped modifiers"));
        }
    }
    fn preview(&self, s: &Session, cursor: Vec2) -> Vec<EntityKind> {
        if self.broken.get().is_some() {
            return Vec::new();
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.preview(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            Vec::new()
        })
    }
    fn preview_objects(&self, s: &Session, cursor: Vec2) -> Vec<cadcraft_doc::Entity> {
        if self.broken.get().is_some() {
            return Vec::new();
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.preview_objects(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            Vec::new()
        })
    }
    fn live_value(&self, s: &Session, cursor: Vec2) -> Option<String> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.live_value(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn live_factor(&self, s: &Session, cursor: Vec2) -> Option<f64> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.live_factor(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn highlight(&self, s: &Session, h: cadcraft_doc::Handle, cursor: Vec2) -> Option<Vec<EntityKind>> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.highlight(s, h, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn highlight_all(&self, s: &Session, cursor: Vec2) -> Option<Vec<(cadcraft_doc::Handle, EntityKind)>> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.highlight_all(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn drag(&self, s: &Session, cursor: Vec2) -> Option<crate::prompt::Drag> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.drag(s, cursor))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn editing_mtext(&self) -> Option<cadcraft_doc::MText> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.editing_mtext())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn text_editor(&self) -> Option<crate::TextEditor> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.text_editor())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn display_only(&self, s: &Session) -> Option<crate::prompt::DisplayOnly> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.display_only(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn shown_doc(&self, s: &Session) -> Option<std::sync::Arc<cadcraft_doc::Drawing>> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.shown_doc(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in preview"));
            None
        })
    }
    fn layer_walk(&self, s: &Session) -> Option<crate::LayerWalk> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.layer_walk(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn set_layer_walk(&mut self, s: &mut Session, chosen: Option<std::collections::HashSet<String>>, held: std::collections::HashSet<String>) {
        if self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.set_layer_walk(s, chosen, held))).is_err() {
            self.broken.set(Some("panic in prompt"));
        }
    }
    fn doc_edited(&mut self, s: &mut Session) {
        if self.broken.get().is_none() && catch_unwind(AssertUnwindSafe(|| self.inner.doc_edited(s))).is_err() {
            self.broken.set(Some("panic in prompt"));
        }
    }
    fn attribute_entry(&self) -> Option<crate::prompt::AttribEntry> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.attribute_entry())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn settings_dialog(&self) -> Option<&'static str> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.settings_dialog())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn image_adjust(&self) -> Option<crate::ImageAdjust> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.image_adjust())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn set_image_adjust(&mut self, set: crate::ImageSettings) {
        if self.broken.get().is_some() {
            return;
        }
        if catch_unwind(AssertUnwindSafe(|| self.inner.set_image_adjust(set))).is_err() {
            self.broken.set(Some("panic in prompt"));
        }
    }
    fn array_live(&self) -> Option<crate::ArrayLive> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.array_live())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn array_live_in(&self, s: &Session) -> Option<crate::ArrayLive> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.array_live_in(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
    fn array_alive(&self, s: &Session) -> bool {
        if self.broken.get().is_some() {
            return false;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.array_alive(s))).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            false
        })
    }
    fn set_array_live(&mut self, s: &mut Session, v: &crate::ArrayLive) -> Result<()> {
        if let Some(m) = self.broken.get() {
            return Err(EngineError::Internal(self.inner.name().to_ascii_lowercase(), m.into()));
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.set_array_live(s, v))).unwrap_or_else(|p| Err(self.internal(&*p)))
    }
    fn array_set_main(&mut self) -> bool {
        if self.broken.get().is_some() {
            return false;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.array_set_main())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            false
        })
    }
    fn array_pick_center(&mut self) -> bool {
        if self.broken.get().is_some() {
            return false;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.array_pick_center())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            false
        })
    }
    fn viewport_edit_target(&self) -> Option<cadcraft_doc::Handle> {
        if self.broken.get().is_some() {
            return None;
        }
        catch_unwind(AssertUnwindSafe(|| self.inner.viewport_edit_target())).unwrap_or_else(|_| {
            self.broken.set(Some("panic in prompt"));
            None
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Running;

    thread_local! {
        static PANIC_AFTER_COMMAND: Cell<bool> = const { Cell::new(false) };
    }

    /// Called at the start of the passes after a command, which nothing can make panic on demand.
    pub(crate) fn panic_if_armed() {
        assert!(!PANIC_AFTER_COMMAND.get(), "a pass after the command panicked");
    }

    /// A panic in the passes after a JSON command: an error, and the drawing as it was.
    #[test]
    fn a_panic_after_a_command_restores_the_drawing() {
        let mut s = Session::new();
        s.execute("line", &serde_json::json!({"points": [[0, 0], [1, 0]]})).unwrap();
        let undo = s.state().unwrap().undo.len();
        PANIC_AFTER_COMMAND.set(true);
        let r = s.execute("circle", &serde_json::json!({"center": [0, 0], "radius": 1}));
        PANIC_AFTER_COMMAND.set(false);
        assert!(matches!(&r, Err(EngineError::Internal(id, m)) if id == "circle" && m.contains("after the command")), "{r:?}");
        assert_eq!(points(&s), 1, "the circle is gone with the failed command");
        assert_eq!(s.state().unwrap().undo.len(), undo, "no undo step for it");
        s.execute("circle", &serde_json::json!({"center": [0, 0], "radius": 1})).unwrap();
        assert_eq!(points(&s), 2, "the session still works");
    }

    /// The same at the end of an interactive command, where nothing returns the error to a caller.
    #[test]
    fn a_panic_after_an_interactive_command_restores_the_drawing() {
        let mut s = Session::new();
        s.cmdline("line 0,0 1,0").unwrap();
        PANIC_AFTER_COMMAND.set(true);
        let r = s.input(Input::Enter);
        PANIC_AFTER_COMMAND.set(false);
        assert!(r.is_ok(), "{r:?}");
        assert!(s.running.is_none());
        assert_eq!(points(&s), 0, "the drawing is restored");
        assert!(s.log.iter().any(|l| l.contains("Internal error in line")), "{:?}", s.log);
        s.cmdline("line 0,0 1,0").unwrap();
        assert!(s.running.is_some(), "the session still works");
    }

    fn dot(p: Vec2) -> EntityKind {
        EntityKind::Point(cadcraft_doc::Point { p: p.to3(0.0), angle: 0.0 })
    }

    /// Panics in the step named by `at` ("factory", "begin", "prompt", "preview" or "input").
    struct PanicM(&'static str);

    impl Interactive for PanicM {
        fn name(&self) -> &'static str {
            "PANICTEST"
        }
        fn prompt(&self, _s: &Session) -> Prompt {
            assert_ne!(self.0, "prompt", "prompt panicked");
            Prompt::new("Specify a point", Accept::POINT)
        }
        fn input(&mut self, s: &mut Session, _i: Input) -> Result<Step> {
            s.add_entity(dot(Vec2::ZERO))?;
            assert_ne!(self.0, "input", "input panicked");
            Ok(Step::Continue)
        }
        fn begin(&mut self, s: &mut Session) -> Result<Step> {
            s.add_entity(dot(Vec2::ZERO))?;
            assert_ne!(self.0, "begin", "begin panicked");
            Ok(Step::Continue)
        }
        fn preview(&self, _s: &Session, cursor: Vec2) -> Vec<EntityKind> {
            assert_ne!(self.0, "preview", "preview panicked");
            vec![dot(cursor)]
        }
    }

    /// Start a PanicM the way `Session::start` starts an interactive command.
    fn start(s: &mut Session, at: &'static str) -> Result<()> {
        fn factory_panics(_: &Session) -> Result<Box<dyn Interactive>> {
            panic!("factory panicked")
        }
        let factory: Factory = match at {
            "factory" => factory_panics,
            "begin" => |_| Ok(Box::new(PanicM("begin"))),
            "prompt" => |_| Ok(Box::new(PanicM("prompt"))),
            "preview" => |_| Ok(Box::new(PanicM("preview"))),
            _ => |_| Ok(Box::new(PanicM("input"))),
        };
        let machine = Guarded::create("panictest", factory, s)?;
        let st = s.state()?;
        let (before, selection_before) = (st.doc.clone(), st.selection.clone());
        let started = before.clone();
        s.running = Some(Running {
            id: "panictest".into(),
            machine,
            before,
            started,
            selection_before,
            doc_uid: st.uid,
            drawing: st.shown_drawing_id,
            points_in: None,
            mods_in: None,
        });
        s.feed(None)
    }

    fn points(s: &Session) -> usize {
        s.doc().unwrap().model.iter().count()
    }

    #[test]
    fn panics_in_a_command_machine_end_the_command_not_the_app() {
        // Factory and begin: an internal error, nothing running, the drawing as it was.
        for at in ["factory", "begin"] {
            let mut s = Session::new();
            let e = start(&mut s, at).unwrap_err();
            assert!(matches!(&e, EngineError::Internal(_, m) if m.contains("panicked")), "{at}: {e}");
            assert!(s.running.is_none() && s.current_prompt().is_none(), "{at}");
            assert_eq!(points(&s), 0, "{at}: the drawing is restored");
            s.cmdline("line 0,0 1,0").unwrap();
            assert!(s.running.is_some(), "{at}: the session still works");
        }

        // Prompt and preview: a fallback prompt and no preview from then on; the next input ends
        // the command and restores the drawing.
        let at = Vec2::new(1.0, 1.0);
        let mut s = Session::new();
        start(&mut s, "prompt").unwrap();
        assert_eq!(points(&s), 1, "begin ran");
        assert_eq!(s.preview(at).len(), 1, "the preview works until the prompt panics");
        assert!(s.current_prompt().unwrap().message.contains("Internal error"));
        assert!(s.prompt_text().starts_with("PANICTEST Internal error"), "{}", s.prompt_text());
        assert!(s.preview(at).is_empty());
        assert!(matches!(s.input(Input::Enter), Err(EngineError::Internal(_, m)) if m == "panic in prompt"));
        assert!(s.running.is_none());
        assert_eq!(points(&s), 0, "the drawing is restored");

        let mut s = Session::new();
        start(&mut s, "preview").unwrap();
        assert!(s.preview(at).is_empty());
        assert!(s.preview(at).is_empty(), "not called again");
        assert!(s.current_prompt().unwrap().message.contains("Internal error"));
        assert!(matches!(s.input(Input::Point(at)), Err(EngineError::Internal(_, m)) if m == "panic in preview"));
        assert!(s.running.is_none());
        assert_eq!(points(&s), 0, "the drawing is restored");

        // Input (already guarded by the session; the wrapper agrees).
        let mut s = Session::new();
        start(&mut s, "input").unwrap();
        assert!(matches!(s.input(Input::Point(Vec2::ZERO)), Err(EngineError::Internal(..))));
        assert!(s.running.is_none());
        assert_eq!(points(&s), 0);
    }
}
