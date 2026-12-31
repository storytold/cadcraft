//! The Load Application dialog (`APPLOAD` / `AP` / Tools ▸ Load Application...): loads a `.lsp`
//! AutoLISP file into the active drawing and manages the persistent Startup Suite list loaded into
//! every drawing on startup.

use std::collections::HashSet;
use std::path::Path;

use egui::RichText;
use serde_json::Value;

use crate::theme::Tokens;
use crate::{CadApp, Pick};

/// State of the Load Application dialog while open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApploadDlgState {
    /// Path entered or picked in the Load field.
    pub path: String,
    /// Selected entry in the Startup Suite list.
    pub selected: Option<String>,
    /// Last inline error message.
    pub error: Option<String>,
    /// Last inline confirmation message.
    pub notice: Option<String>,
    /// Monotonic token of the command or LISP prompt already active when the dialog opened, so
    /// Load cancels that prior command while refusing to cancel any new command started meanwhile.
    prior_prompt: Option<u64>,
    /// Cached entries currently missing on disk (refreshed on open and list changes, never per frame).
    missing: HashSet<String>,
    /// `APPLOAD` invoked again while open: bring the window to the front on the next frame.
    pub raise: bool,
}

impl ApploadDlgState {
    fn refresh_missing(&mut self, suite: &[String]) {
        self.missing.clear();
        #[cfg(not(target_arch = "wasm32"))]
        for entry in suite {
            if !Path::new(entry).is_file() {
                self.missing.insert(entry.clone());
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = suite;
    }
}

/// Open (or raise) the Load Application dialog.
pub(crate) fn open(app: &mut CadApp) {
    if app.ui.dialog.as_deref() == Some("appload")
        && let Some(st) = app.appload_dlg.as_mut()
    {
        st.raise = true;
        return;
    }
    let mut st = ApploadDlgState { prior_prompt: app.session.prompt_token(), ..ApploadDlgState::default() };
    if let Ok(visible) = app.session.lisp_startup_suite_visible() {
        st.refresh_missing(&visible);
    }
    app.appload_dlg = Some(st);
    app.ui.dialog = Some("appload".into());
}

fn remember_dir(app: &mut CadApp, path: &str) {
    if let Some(dir) = Path::new(path).parent().and_then(Path::to_str).filter(|d| !d.is_empty()) {
        app.ui.last_lisp_dir = Some(dir.to_string());
    }
}

/// Load `path` interactively (preserving `getpoint`/`pause` waits) while reporting invalid,
/// missing, or unparseable files as inline errors before closing the dialog.
fn load_interactive(app: &mut CadApp, path: &str, prior_prompt: &mut Option<u64>) -> Result<(), String> {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.is_empty() {
        return Err("Enter or browse for a .lsp file first.".to_string());
    }
    if !Path::new(trimmed).extension().is_some_and(|e| e.eq_ignore_ascii_case("lsp")) {
        let is_compiled =
            Path::new(trimmed).extension().is_some_and(|e| ["fas", "vlx", "arx", "dll", "dvb", "dbx"].iter().any(|ext| e.eq_ignore_ascii_case(ext)));
        return Err(if is_compiled {
            format!("{trimmed}: compiled add-ons (.fas, .vlx, .arx, .dll) are not supported; APPLOAD loads plain-text .lsp AutoLISP files")
        } else {
            format!("{trimmed}: not an AutoLISP file (APPLOAD loads .lsp files)")
        });
    }
    if app.session.state().is_err() {
        return Err("Open a drawing before loading a LISP file.".to_string());
    }
    let text = cadcraft_engine::lisp::builtins::read_text_file(trimmed).ok_or_else(|| format!("{trimmed}: can't read the file"))?;
    // Cancel only the exact command that was already running before the dialog opened (matching
    // main's APPLOAD), refusing to cancel any new command started while the dialog was open.
    if app.session.prompting() {
        let now = app.session.prompt_token();
        if prior_prompt.is_none() || now != *prior_prompt {
            let msg = "APPLOAD: another command started while the dialog was open; finish it and run APPLOAD again.".to_string();
            app.set_status(msg.clone());
            return Err(msg);
        }
        app.session.cancel();
        *prior_prompt = None;
    }
    remember_dir(app, trimmed);
    match app.session.lisp_load(trimmed, &text, false) {
        Ok(Some(Err(e))) => Err(e),
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

enum Action {
    Browse,
    LoadPath,
    AddPath,
    PickStartup,
    LoadSelected(String),
    RemoveSelected(String),
    Close,
}

/// Draw the Load Application (`APPLOAD`) dialog.
pub(crate) fn dialog(app: &mut CadApp, ctx: &egui::Context, open: &mut bool) {
    let Some(mut st) = app.appload_dlg.take() else {
        *open = false;
        return;
    };
    if st.prior_prompt.is_some() && app.session.prompt_token() != st.prior_prompt {
        st.prior_prompt = None;
    }
    let mut action: Option<Action> = None;
    let tokens = Tokens::get();
    let has_picker = app.services.pick_lisp.is_some();
    let (suite, suite_err) = match app.session.lisp_startup_suite_visible() {
        Ok(list) => (list, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    if st.selected.as_ref().is_some_and(|sel| !suite.iter().any(|p| p == sel)) {
        st.selected = None;
    }
    let commands: Vec<String> = app.session.lisp_commands();

    let id = egui::Id::unique("appload_dialog");
    if std::mem::take(&mut st.raise) {
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
    }

    egui::Window::new(crate::tl!("Load Application")).id(id).default_width(520.0).resizable(true).open(open).show(ctx, |ui| {
        ui.label(RichText::new(crate::tl!("Load AutoLISP file (.lsp)")).strong());
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut st.path)
                    .desired_width((ui.available_width() - if has_picker { 90.0 } else { 8.0 }).max(180.0))
                    .hint_text(crate::tl!("Path to .lsp file")),
            );
            if edit.changed() {
                st.error = None;
                st.notice = None;
            }
            if has_picker && ui.button(crate::tl!("Browse...")).clicked() {
                action = Some(Action::Browse);
            }
        });
        ui.horizontal(|ui| {
            let ready = !st.path.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new(crate::tl!("Load"))).clicked() {
                action = Some(Action::LoadPath);
            }
            if ui.add_enabled(ready, egui::Button::new(crate::tl!("Add to Startup Suite"))).clicked() {
                action = Some(Action::AddPath);
            }
        });

        ui.separator();

        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::tl!("Startup Suite")).strong());
            ui.label(RichText::new(crate::tl!("Loaded automatically into every drawing on startup.")).small().color(tokens.text_dim));
        });
        if let Some(why) = &suite_err {
            ui.colored_label(tokens.warn, why);
        }

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if suite.is_empty() {
                ui.label(RichText::new(crate::tl!("No routines in Startup Suite.")).color(tokens.text_dim));
            } else {
                egui::ScrollArea::vertical().id_salt("startup_suite_list").max_height(180.0).show(ui, |ui| {
                    for entry in &suite {
                        let name = Path::new(entry).file_name().and_then(std::ffi::OsStr::to_str).unwrap_or(entry);
                        let is_selected = st.selected.as_deref() == Some(entry.as_str());
                        let missing = st.missing.contains(entry);
                        let resp =
                            ui.selectable_label(is_selected, if missing { crate::tf!("{name} (missing)", name = name) } else { name.to_string() });
                        if resp.clicked() {
                            st.selected = Some(entry.clone());
                            st.error = None;
                        }
                        if resp.double_clicked() {
                            action = Some(Action::LoadSelected(entry.clone()));
                        }
                        ui.label(RichText::new(entry).small().color(if missing { tokens.warn } else { tokens.text_dim }));
                    }
                });
            }
        });

        ui.horizontal(|ui| {
            if has_picker && ui.button(crate::tl!("Add...")).clicked() {
                action = Some(Action::PickStartup);
            }
            let sel = st.selected.clone();
            if ui.add_enabled(sel.is_some(), egui::Button::new(crate::tl!("Load Selected"))).clicked()
                && let Some(p) = sel.clone()
            {
                action = Some(Action::LoadSelected(p));
            }
            if ui.add_enabled(sel.is_some(), egui::Button::new(crate::tl!("Remove"))).clicked()
                && let Some(p) = sel
            {
                action = Some(Action::RemoveSelected(p));
            }
        });

        if !commands.is_empty() {
            ui.separator();
            egui::CollapsingHeader::new(format!("{} ({})", crate::tl!("Loaded Commands"), commands.len())).id_salt("appload_loaded_commands").show(
                ui,
                |ui| {
                    ui.label(RichText::new(commands.join(", ")).small().color(tokens.text_dim));
                },
            );
        }

        if let Some(msg) = &st.error {
            ui.separator();
            ui.colored_label(tokens.warn, msg);
        } else if let Some(msg) = &st.notice {
            ui.separator();
            ui.label(RichText::new(msg).color(tokens.text_dim));
        }

        ui.separator();
        ui.horizontal(|ui| {
            if ui.button(crate::tl!("Close")).clicked() {
                action = Some(Action::Close);
            }
        });
    });

    if matches!(action, Some(Action::Close)) || crate::framework::escape_pressed(ctx) {
        *open = false;
    }

    if !*open {
        return;
    }

    let mut prior_prompt = st.prior_prompt;
    // Put state back before running any picker callback (sync pickers run inside `pick_then_open`).
    app.appload_dlg = Some(st);

    match action {
        Some(Action::Browse) => {
            let dir = app.ui.last_lisp_dir.clone().unwrap_or_default();
            if let Some(Err(e)) = app.pick_then_open(Pick::Lisp(dir), |app, path| {
                remember_dir(app, &path);
                if let Some(st) = app.appload_dlg.as_mut() {
                    st.path = path;
                    st.error = None;
                    st.notice = None;
                }
                Ok(Value::Null)
            }) && let Some(st) = app.appload_dlg.as_mut()
            {
                st.error = Some(e);
                st.notice = None;
            }
        }
        Some(Action::PickStartup) => {
            let dir = app.ui.last_lisp_dir.clone().unwrap_or_default();
            if let Some(Err(e)) = app.pick_then_open(Pick::Lisp(dir), |app, path| {
                remember_dir(app, &path);
                match app.session.add_lisp_startup_file(&path) {
                    Ok((stored, added)) => {
                        let suite = app.session.lisp_startup_suite_visible().unwrap_or_default();
                        if let Some(st) = app.appload_dlg.as_mut() {
                            st.refresh_missing(&suite);
                            st.selected = Some(stored.clone());
                            st.error = None;
                            st.notice = Some(if added {
                                crate::tf!("Added to Startup Suite: {path}", path = stored)
                            } else {
                                crate::tf!("Already in Startup Suite: {path}", path = stored)
                            });
                        }
                        Ok(Value::Null)
                    }
                    Err(e) => {
                        if let Some(st) = app.appload_dlg.as_mut() {
                            st.error = Some(e);
                            st.notice = None;
                            Ok(Value::Null)
                        } else {
                            Err(e)
                        }
                    }
                }
            }) && let Some(st) = app.appload_dlg.as_mut()
            {
                st.error = Some(e);
                st.notice = None;
            }
        }
        Some(Action::AddPath) => {
            let path = app.appload_dlg.as_ref().map(|s| s.path.trim().trim_matches('"').to_string()).unwrap_or_default();
            match app.session.add_lisp_startup_file(&path) {
                Ok((stored, added)) => {
                    remember_dir(app, &stored);
                    let suite = app.session.lisp_startup_suite_visible().unwrap_or_default();
                    if let Some(st) = app.appload_dlg.as_mut() {
                        st.refresh_missing(&suite);
                        st.selected = Some(stored.clone());
                        st.error = None;
                        st.notice = Some(if added {
                            crate::tf!("Added to Startup Suite: {path}", path = stored)
                        } else {
                            crate::tf!("Already in Startup Suite: {path}", path = stored)
                        });
                    }
                }
                Err(e) => {
                    if let Some(st) = app.appload_dlg.as_mut() {
                        st.error = Some(e);
                        st.notice = None;
                    }
                }
            }
        }
        Some(Action::LoadPath) => {
            let path = app.appload_dlg.as_ref().map(|s| s.path.clone()).unwrap_or_default();
            match load_interactive(app, &path, &mut prior_prompt) {
                Ok(()) => {
                    *open = false;
                    app.appload_dlg = None;
                }
                Err(e) => {
                    if let Some(st) = app.appload_dlg.as_mut() {
                        st.prior_prompt = prior_prompt;
                        st.error = Some(e);
                        st.notice = None;
                    }
                }
            }
        }
        Some(Action::LoadSelected(path)) => match load_interactive(app, &path, &mut prior_prompt) {
            Ok(()) => {
                *open = false;
                app.appload_dlg = None;
            }
            Err(e) => {
                if let Some(st) = app.appload_dlg.as_mut() {
                    st.prior_prompt = prior_prompt;
                    st.error = Some(e);
                    st.notice = None;
                }
            }
        },
        Some(Action::RemoveSelected(path)) => match app.session.remove_lisp_startup_file(&path) {
            Ok(removed) => {
                let suite = app.session.lisp_startup_suite_visible().unwrap_or_default();
                if let Some(st) = app.appload_dlg.as_mut() {
                    st.refresh_missing(&suite);
                    st.selected = None;
                    st.error = None;
                    if removed {
                        st.notice = Some(crate::tf!("Removed from Startup Suite: {path}", path = path));
                    }
                }
            }
            Err(e) => {
                if let Some(st) = app.appload_dlg.as_mut() {
                    st.error = Some(e);
                    st.notice = None;
                }
            }
        },
        Some(Action::Close) | None => {}
    }
}
