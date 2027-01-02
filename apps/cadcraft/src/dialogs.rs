//! Non-blocking native file dialogs through `craft-dialogs` on Windows and macOS.
//!
//! [`FileDialogs::start_pick`] queues a [`craft_dialogs::FileDialog`] on the UI thread.
//! [`FileDialogs::show_pending`] starts the next queued dialog at the end of the frame
//! with the window as its parent, and
//! [`FileDialogs::deliver_answers`] forwards completed answers back to `CadApp` on a later frame.
//!
//! On Windows, `craft-dialogs` runs the dialog via `rfd::AsyncFileDialog` owned by the window on a
//! worker thread so the window keeps repainting while the dialog is open. On macOS, Open shows as a
//! free-standing panel and Save shows as a sheet with a Format menu. Linux and the BSDs use
//! the threaded `rfd` picker in `main.rs` to preserve the full suggested file name.

use std::cell::RefCell;
use std::rc::Rc;

use cadcraft_ui_egui::{Pick, StartPick, i18n};
use craft_dialogs::{Answer, Dialogs, FileDialog, Wake};
use eframe::egui_wgpu::wgpu::rwh::{HasDisplayHandle, HasWindowHandle};

type Done = Box<dyn FnOnce(Option<String>) + Send>;

/// Desktop file-dialog queue shared between `Services::start_pick` and the eframe `App` loop.
pub(crate) struct FileDialogs {
    dialogs: Rc<RefCell<Dialogs<Done>>>,
    wake: egui::Context,
}

impl FileDialogs {
    /// Creates a dialog queue that wakes `ui` whenever a dialog answers or stops.
    pub(crate) fn new(ui: egui::Context) -> Self {
        let wake = ui.clone();
        let dialogs = Dialogs::new(Wake::new(move || ui.request_repaint()));
        Self { dialogs: Rc::new(RefCell::new(dialogs)), wake }
    }

    /// `Services::start_pick` backed by this queue.
    pub(crate) fn start_pick(&self) -> StartPick {
        let dialogs = Rc::clone(&self.dialogs);
        Box::new(move |pick, done| {
            // Built here on the UI thread, not in a worker: `i18n::t` reads this thread's active
            // interface language (`i18n::with_language`), and filter labels are translated.
            let dialog = file_dialog(&pick);
            dialogs.borrow_mut().ask(dialog, done);
        })
    }

    /// Bring a free-standing Open panel back in front when a second request is refused.
    pub(crate) fn raise_pick(&self) -> Box<dyn Fn()> {
        let dialogs = Rc::clone(&self.dialogs);
        Box::new(move || dialogs.borrow().raise())
    }

    /// Hands every completed answer to its waiting `CadApp` continuation.
    pub(crate) fn deliver_answers(&mut self) {
        let answers = self.dialogs.borrow_mut().take_answers();
        if answers.is_empty() {
            return;
        }
        for (done, answer) in answers {
            deliver(done, answer);
        }
        self.wake.request_repaint();
    }

    /// Shows the next queued dialog (with `parent` as its owner window) and delivers any immediate
    /// answers (such as an unavailable dialog or a test override).
    pub(crate) fn show_pending<W: HasWindowHandle + HasDisplayHandle>(&mut self, parent: Option<&W>) {
        self.dialogs.borrow_mut().show_pending(parent);
        self.deliver_answers();
    }

    /// Tests: replace native dialogs with `answer_with`.
    #[cfg(test)]
    pub(crate) fn set_override(&mut self, answer_with: Option<craft_dialogs::Override>) {
        self.dialogs.borrow_mut().set_override(answer_with);
    }
}

/// Translates CADCraft's [`Pick`] into a [`craft_dialogs::FileDialog`], preserving filters,
/// suggested file name, starting folder, and translated labels.
pub(crate) fn file_dialog(pick: &Pick) -> FileDialog {
    let mut dialog = match pick {
        Pick::Save(name) | Pick::SaveAs(name) | Pick::PlotStyleSave(name) | Pick::ProfileSave(name) => {
            FileDialog::save().file_name(name).format_label(i18n::t(craft_dialogs::FORMAT_LABEL))
        }
        Pick::Lisp(dir) | Pick::Pgp(dir) => {
            let dialog = FileDialog::open();
            if dir.is_empty() { dialog } else { dialog.directory(dir) }
        }
        Pick::Open | Pick::Pdf | Pick::PlotStyleOpen | Pick::ProfileOpen | Pick::Image => FileDialog::open(),
    };
    for (label, exts) in crate::filters(pick) {
        dialog = dialog.filter(label, &exts);
    }
    dialog
}

/// Forwards a `craft-dialogs` [`Answer`] to `CadApp`'s `StartPick` continuation.
///
/// `Answer::Unavailable` drops `done` unanswered so `CadApp::finish_pick` reports that the dialog
/// could not be shown instead of mistaking the failure for a user cancel.
fn deliver(done: Done, answer: Answer) {
    match answer {
        Answer::Paths(paths) => done(paths.into_iter().next().map(|p| p.to_string_lossy().into_owned())),
        Answer::Saved { path, .. } => done(Some(path.to_string_lossy().into_owned())),
        Answer::Cancelled => done(None),
        Answer::Unavailable(why) => {
            log::warn!("file dialog: {why}");
        }
        Answer::Message(_) => {
            log::warn!("file dialog: unexpected message answer");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use cadcraft_engine::Session;
    use cadcraft_ui_egui::{CadApp, Pick};
    use craft_dialogs::{Answer, Filter, Kind, Request};
    use eframe::egui_wgpu::wgpu::rwh::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

    use super::*;

    struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    #[test]
    fn pick_variants_preserve_kind_filters_default_folder_and_file_name() {
        let open = file_dialog(&Pick::Open);
        assert_eq!(open.kind, Kind::Open { multiple: false });
        assert_eq!(open.directory, None);
        assert_eq!(open.file_name, None);
        assert_eq!(
            open.filters,
            vec![
                Filter::new("Drawings (DWG, DXF)", &["dwg", "dxf", "dwt"]),
                Filter::new("SVG drawings (SVG, SVGZ)", &["svg", "svgz"]),
                Filter::new("PDF files (PDF)", &["pdf"]),
                Filter::new("All files", &["*"]),
            ]
        );

        let save = file_dialog(&Pick::Save("plan.dwg".into()));
        assert_eq!(save.kind, Kind::Save);
        assert_eq!(save.file_name.as_deref(), Some("plan.dwg"));
        assert_eq!(save.format_label.as_deref(), Some(craft_dialogs::FORMAT_LABEL));
        assert_eq!(save.filters.first().map(|f| f.extensions.as_slice()), Some(&["dwg".to_string()][..]));

        let plot_save = file_dialog(&Pick::PlotStyleSave("mono.json".into()));
        assert_eq!(plot_save.kind, Kind::Save);
        assert_eq!(plot_save.file_name.as_deref(), Some("mono.json"));
        assert_eq!(plot_save.filters.len(), 2);

        let profile_save = file_dialog(&Pick::ProfileSave("Site profile.json".into()));
        assert_eq!(profile_save.kind, Kind::Save);
        assert_eq!(profile_save.file_name.as_deref(), Some("Site profile.json"));
        let profile_open = file_dialog(&Pick::ProfileOpen);
        assert_eq!(profile_open.kind, Kind::Open { multiple: false });
        assert_eq!(profile_open.filters, profile_save.filters);

        let lisp_with_dir = file_dialog(&Pick::Lisp("/support".into()));
        assert_eq!(lisp_with_dir.kind, Kind::Open { multiple: false });
        assert_eq!(lisp_with_dir.directory, Some(PathBuf::from("/support")));

        let lisp_empty = file_dialog(&Pick::Lisp(String::new()));
        assert_eq!(lisp_empty.directory, None);

        let pgp_with_dir = file_dialog(&Pick::Pgp("/aliases".into()));
        assert_eq!(pgp_with_dir.directory, Some(PathBuf::from("/aliases")));
        assert_eq!(pgp_with_dir.filters, vec![Filter::new("Alias files (PGP)", &["pgp"])]);

        let pdf = file_dialog(&Pick::Pdf);
        assert_eq!(pdf.kind, Kind::Open { multiple: false });
        assert_eq!(pdf.filters.first().map(|f| f.extensions.as_slice()), Some(&["pdf".to_string()][..]));

        let image = file_dialog(&Pick::Image);
        assert_eq!(image.kind, Kind::Open { multiple: false });
        assert_eq!(image.filters.last().map(|f| f.extensions.as_slice()), Some(&["*".to_string()][..]));
    }

    #[test]
    fn save_as_offers_only_the_chosen_format_while_other_saves_keep_their_choices() {
        let dialogs = FileDialogs::new(egui::Context::default());
        let mut services = crate::services(&dialogs);
        let filters = Rc::new(RefCell::new(Vec::new()));
        let seen = filters.clone();
        services.start_pick = Some(Box::new(move |pick, done| {
            *seen.borrow_mut() = file_dialog(&pick).filters;
            done(None);
        }));
        let mut app = CadApp::new(Session::new(), services);
        cadcraft_ui_egui::saveas::open(&mut app);
        app.saveas.as_mut().unwrap().file_type = cadcraft_ui_egui::saveas::FileType::Dwg;
        assert_eq!(cadcraft_ui_egui::saveas::save(&mut app), Some(true));
        assert_eq!(*filters.borrow(), [Filter::new("Drawing (DWG)", &["dwg"])]);
        assert!(file_dialog(&Pick::Save("plan.dwg".into())).filters.len() > 1);
    }

    #[test]
    fn desktop_services_queue_file_dialogs_without_blocking_and_deliver_answers() {
        let ctx = egui::Context::default();
        let mut dialogs = FileDialogs::new(ctx.clone());
        let seen: Rc<RefCell<Vec<Request>>> = Rc::new(RefCell::new(Vec::new()));
        let seen_override = Rc::clone(&seen);
        dialogs.set_override(Some(Box::new(move |req| {
            seen_override.borrow_mut().push(req.clone());
            match req {
                Request::File(d) if d.kind == Kind::Save => Answer::Saved { path: PathBuf::from("saved.dxf"), filter: Some(0) },
                _ => Answer::Paths(vec![PathBuf::from("opened.dxf")]),
            }
        })));

        let services = crate::services(&dialogs);
        assert!(services.start_pick.is_some(), "the queue must accept deferred picks");
        let mut app = CadApp::new(Session::new(), services);

        let picked_open: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let slot = Rc::clone(&picked_open);
        let result = app.pick_then_open(Pick::Open, move |_, path| {
            *slot.borrow_mut() = Some(path);
            Ok(serde_json::Value::Null)
        });
        assert!(matches!(result, Some(Ok(_))), "start_pick returns immediately without blocking");
        assert!(picked_open.borrow().is_none(), "dialog has not been shown yet");
        // Even before the first frame shows the panel, raising it must leave the request intact.
        let second = app.pick_then_open(Pick::Open, |_, _| Ok(serde_json::Value::Null));
        assert!(matches!(second, Some(Err(_))));

        dialogs.show_pending(None::<&NoWindow>);
        app.logic(&ctx);
        assert_eq!(picked_open.borrow().as_deref(), Some("opened.dxf"));

        let picked_save: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let slot = Rc::clone(&picked_save);
        let result = app.pick_then(Pick::Save("plan.dxf".into()), move |_, path| {
            *slot.borrow_mut() = Some(path);
            Ok(serde_json::Value::Null)
        });
        assert!(matches!(result, Some(Ok(_))));

        dialogs.show_pending(None::<&NoWindow>);
        app.logic(&ctx);
        assert_eq!(picked_save.borrow().as_deref(), Some("saved.dxf"));
        assert_eq!(seen.borrow().len(), 2);
    }

    #[test]
    fn cancel_is_silent_and_unavailable_reports_an_error() {
        let ctx = egui::Context::default();
        let mut dialogs = FileDialogs::new(ctx.clone());
        let services = crate::services(&dialogs);
        let mut app = CadApp::new(Session::new(), services);

        dialogs.set_override(Some(Box::new(|_| Answer::Cancelled)));
        let ran = Rc::new(RefCell::new(false));
        let flag = Rc::clone(&ran);
        let _ = app.pick_then_open(Pick::Open, move |_, _| {
            *flag.borrow_mut() = true;
            Ok(serde_json::Value::Null)
        });
        dialogs.show_pending(None::<&NoWindow>);
        app.logic(&ctx);
        assert!(!*ran.borrow(), "cancel must not run the continuation");
        assert!(app.status.is_none(), "cancel stays silent");

        dialogs.set_override(Some(Box::new(|_| Answer::Unavailable("portal closed".into()))));
        let _ = app.pick_then_open(Pick::Open, move |_, _| Ok(serde_json::Value::Null));
        dialogs.show_pending(None::<&NoWindow>);
        app.logic(&ctx);
        assert!(app.status.as_ref().is_some_and(|(s, _)| s.contains("could not be shown")), "status: {:?}", app.status);
    }
}
