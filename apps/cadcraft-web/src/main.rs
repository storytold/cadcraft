//! CADCraft in the browser.
//!
//! Runs the same [`cadcraft_ui_egui::CadApp`] as the desktop app through eframe's web runner
//! (wgpu: WebGPU where available, WebGL2 otherwise). Build with `trunk build --release` from this
//! directory (output in `dist/web`). URL flags: `?webgl` forces WebGL2, `?cpu` draws the drawing
//! with egui shapes instead of the GPU canvas, `?sample` opens the sample drawing. Saving downloads
//! the drawing through the browser (`download.rs`). With `?host=parent` (inside an `<iframe>`), a
//! same-origin parent page sends the drawing to open and stores what CADCraft saves instead
//! (`host.rs`); a page can also host CADCraft in its own document (no iframe) with
//! `data-host="page"` on the canvas, talking over DOM `CustomEvent`s on it (`host.rs`).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(target_arch = "wasm32")]
mod api;
#[cfg(target_arch = "wasm32")]
pub mod download;
#[cfg(target_arch = "wasm32")]
mod file_providers;
#[cfg(target_arch = "wasm32")]
mod fonts;
#[cfg(target_arch = "wasm32")]
mod host;

#[cfg(any(target_arch = "wasm32", test))]
mod panel_layout;
#[cfg(any(test, all(target_arch = "wasm32", feature = "collab")))]
mod room_url;

#[cfg(all(target_arch = "wasm32", feature = "collab"))]
mod commit;
#[cfg(all(target_arch = "wasm32", feature = "collab"))]
mod live;

#[cfg(target_arch = "wasm32")]
mod web {
    use cadcraft_engine::Session;
    use cadcraft_ui_egui::{CadApp, Services};
    use wasm_bindgen::JsCast as _;

    const CANVAS_ID: &str = "cadcraft_canvas";
    const LOADING_ID: &str = "cadcraft_loading";

    /// The app, the files File > Open… and drag and drop read for it in the background, the
    /// host page (`?host=parent`, or `data-host="page"` on the canvas), the browser's
    /// `prefers-reduced-motion` (it stays
    /// live, so View ▸ Accessibility ▸ Animation Effects ▸ Use System Setting follows a change),
    /// the document title last written to the page, and — with `?room=` — the page's live link.
    struct Shell(
        CadApp,
        crate::upload::Inbox,
        Option<crate::host::Bridge>,
        Option<web_sys::MediaQueryList>,
        Option<String>,
        #[cfg(feature = "collab")] Option<Live>,
    );

    /// The page's shared session: the URL named the room, the socket is the browser's, and the
    /// app's room does the protocol. A join is retried while the relay's answer is in flight.
    #[cfg(feature = "collab")]
    struct Live {
        config: crate::room_url::Config,
        link: crate::live::BrowserLink,
        /// Why the page stopped trying, once it did.
        failed: Option<String>,
        /// The replica version whose drawing the commit hook holds.
        version: Option<u64>,
        /// A fresh socket was dialled for the current drop: its join is in flight, so the retry
        /// uses it instead of dialling another one.
        redialed: bool,
    }

    /// A closing tab leaves the room at once, instead of waiting for the presence to expire.
    #[cfg(feature = "collab")]
    impl Drop for Live {
        fn drop(&mut self) {
            self.link.close();
        }
    }

    #[cfg(feature = "collab")]
    impl Live {
        fn connect(config: crate::room_url::Config) -> Result<Self, String> {
            let link = crate::live::BrowserLink::connect(&config.live, &config.token, &config.actor, &config.room)?;
            Ok(Live { config, link, failed: None, version: None, redialed: false })
        }

        /// One page beat: retry the join the socket has written, and resume under a new socket
        /// when the old one closed. The room itself is the app's; this only decides when to dial.
        fn pump(&mut self, app: &mut CadApp, ctx: &egui::Context) {
            if app.live_running() {
                if let (Some(drawing), Some(version)) = (app.live_drawing(), app.live_version())
                    && self.version != Some(version)
                {
                    // A Save writes this replica; a commit names the same version and document.
                    if let Some(uid) = app.session.state().ok().map(|doc| doc.uid) {
                        crate::commit::track(uid, drawing, version);
                    }
                    self.version = Some(version);
                }
                if !app.live_link_down() || self.failed.is_some() {
                    return;
                }
                // One socket per drop: a join already written to the fresh link is retried on it,
                // so the answer that arrives is the one this resume consumes.
                if !self.redialed {
                    match crate::live::BrowserLink::connect(&self.config.live, &self.config.token, &self.config.actor, &self.config.room) {
                        Ok(link) => {
                            self.link.close();
                            self.link = link;
                            self.redialed = true;
                        }
                        Err(error) => {
                            self.failed = Some(error);
                            return;
                        }
                    }
                }
                match app.resume_live(Box::new(self.link.clone())) {
                    Ok(()) => self.redialed = false,
                    Err(error) => {
                        if !app.live_join_pending() {
                            self.failed = Some(error);
                        }
                    }
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
                return;
            }
            if self.failed.is_some() {
                return;
            }
            if let Some(reason) = self.link.failure() {
                self.failed = Some(reason);
                return;
            }
            let role = match self.config.role {
                "view" => cadcraft_collab_client::LiveRole::View,
                "comment" => cadcraft_collab_client::LiveRole::Comment,
                _ => cadcraft_collab_client::LiveRole::Edit,
            };
            let document = craft_live::DocumentId::new(self.config.room.clone());
            match app.start_live(Box::new(self.link.clone()), document, self.config.actor.clone(), role.into()) {
                Ok(()) => {}
                Err(error) => {
                    if app.live_join_pending() {
                        // The socket has the join; its answer is a later event.
                        ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    } else {
                        self.failed = Some(error);
                    }
                }
            }
        }
    }

    impl eframe::App for Shell {
        /// Runs one frame: takes in files dropped on or picked for the page, drains the background
        /// uploads, follows the browser's reduced-motion setting, runs the app, writes the browser
        /// document title when it changed (so the tab and an embedding page name the open
        /// drawing), and reports unsaved changes and failed opens to that page.
        fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
            // Background reads are consume-based and run on hidden ticks too. Dropped files are
            // input and are read from `ui` only.
            let bridge = self.2.as_ref();
            self.1.drain(&mut self.0, |app| report_open_error(app, bridge));
            self.0.system_animations = self.3.as_ref().map(|reduced| !reduced.matches());
            #[cfg(feature = "collab")]
            if let Some(live) = &mut self.5 {
                live.pump(&mut self.0, ctx);
            }
            self.0.logic(ctx);
            #[cfg(feature = "collab")]
            crate::commit::tick(&mut self.0, ctx);
            report_open_error(&mut self.0, self.2.as_ref());
            crate::file_providers::publish(&self.0.file_providers);
            let drawing = self.0.session.state().ok();
            crate::push_title(&mut self.4, drawing.map(|d| d.title.as_str()), drawing.is_some_and(|d| d.is_dirty()), set_page_title);
            // The crate suppresses duplicates, so reporting after every logic callback
            // (including a hidden tab's) is idempotent and keeps the parent's guard current.
            if let Some(bridge) = &self.2 {
                bridge.report_dirty(&self.0);
            }
            self.0.close_path(ctx);
        }
        /// Forward raw input to the web `CadApp` and hand the frame's root values to the UI runtime.
        fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
            self.0.raw_input_hook(ctx, raw);
            self.0.before_input(ctx);
        }
        /// Preferences and validated panel placement survive reloads; egui memory is not kept.
        fn save(&mut self, storage: &mut dyn eframe::Storage) {
            storage.set_string(cadcraft_ui_egui::options::PROFILE_KEY, self.0.profile_json());
            storage.set_string(cadcraft_ui_egui::PREFS_KEY, self.0.prefs_json());
            match crate::panel_layout::save(&self.0.ui) {
                Ok(layout) => storage.set_string(crate::panel_layout::KEY, layout),
                Err(error) => log::warn!("panel layout was not saved: {error}"),
            }
        }
        fn persist_egui_memory(&self) -> bool {
            false
        }
        /// On the first pass consume files dropped on the page, then delegate drawing to `CadApp::ui`.
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            let first_pass = ui.ctx().current_pass_index() == 0;
            if first_pass {
                // `take_dropped` consumes the raw list; a second pass or hidden tick cannot
                // re-read the same file.
                self.1.take_dropped(ui.ctx());
            }
            self.0.ui(ui);
            report_open_error(&mut self.0, self.2.as_ref());
            crate::file_providers::publish(&self.0.file_providers);
        }
    }

    /// A drawing that could not be opened: the host page hears why, instead of having to read the
    /// console or guess from a Start tab that never went away (#1603). Called after each file the
    /// inbox opens and after the app's logic and UI, so a failure is posted in the step it happens
    /// in -- not a frame later, and not after a later drawing opened. Without a host the error is
    /// only dropped: the command line and status bar show it already.
    fn report_open_error(app: &mut CadApp, bridge: Option<&crate::host::Bridge>) {
        if let (Some(error), Some(bridge)) = (app.take_open_error(), bridge) {
            bridge.post_failed(&error);
        }
    }

    /// Writes the browser's document title, which names the tab and is what an embedding page
    /// (`?host=parent`) reads. eframe's web runner ignores [`egui::ViewportCommand::Title`], so
    /// the title has to reach the DOM directly.
    fn set_page_title(title: &str) {
        match web_sys::window().and_then(|window| window.document()) {
            Some(document) => document.set_title(title),
            None => log::warn!("cannot set the page title to {title:?}: there is no document"),
        }
    }

    fn query() -> String {
        web_sys::window().and_then(|w| w.location().search().ok()).unwrap_or_default()
    }

    /// The app's canvas: the one element `index.html` and every embedding page must provide,
    /// with the id the app looks up.
    fn app_canvas() -> Option<web_sys::HtmlCanvasElement> {
        web_sys::window()?.document()?.get_element_by_id(CANVAS_ID).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
    }

    /// No file picker on the web: Save / Save As from the menu (and the close prompt) download the
    /// drawing under its current name; `saveas {"path": "name.dxf"}` picks another name. There is
    /// no file system either, so a dropped file is opened from its contents and APPLOAD says to
    /// drop a `.lsp` file rather than asking for a name it cannot read.
    fn services() -> Services {
        Services { pick_save: Some(Box::new(|name: &str| Some(name.to_string()))), no_file_system: true, ..Services::default() }
    }

    pub fn start() {
        eframe::WebLogger::init(log::LevelFilter::Info).ok();
        cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
            read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
            write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
            plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
        });
        // The same writers, with what an image draws short of the drawing (dashed lines past the
        // dash limit), so EXPORT, SAVEAS and PLOT can say so.
        cadcraft_engine::cmd::file::set_noted_io(cadcraft_engine::cmd::file::NotedIo {
            write: |d, name, background| {
                let background = match background {
                    cadcraft_engine::cmd::file::ImageBackground::Transparent => cadcraft_io::svg::SvgBackground::Transparent,
                    cadcraft_engine::cmd::file::ImageBackground::White => cadcraft_io::svg::SvgBackground::White,
                };
                cadcraft_io::write_framed_noted_with_background(d, name, None, background).map_err(|e| e.to_string())
            },
            plot: |d, space, opts| cadcraft_io::plotter::plot_noted(d, space, opts).map_err(|e| e.to_string()),
        });
        cadcraft_engine::cmd::file::set_image_decoder(|b| cadcraft_io::raster::decode(b).map_err(|e| e.to_string()));
        cadcraft_engine::cmd::file::set_write_as(|d, name, o| {
            cadcraft_io::write_with(d, name, &cadcraft_io::SaveOptions { version: o.version, binary: o.binary }).map_err(|e| e.to_string())
        });
        cadcraft_engine::cmd::exchange::set_pdf_import(|bytes, options| cadcraft_io::pdf_read::read_json(bytes, options).map_err(|e| e.to_string()));
        // AutoLISP's entget, entmake and entmod see entities as DXF groups.
        cadcraft_engine::cmd::file::set_entity_codec(cadcraft_engine::cmd::file::EntityCodec {
            groups: cadcraft_io::entity_groups,
            entity: cadcraft_io::entity_from_groups,
        });
        // ... and one record after an entity's own (an INSERT's ATTRIBs and SEQEND) for `entnext`.
        cadcraft_engine::cmd::file::set_entity_sub_record(cadcraft_io::entity_sub_record);
        // ... and non-graphic objects (tables, dictionaries, layouts) as DXF records.
        cadcraft_engine::cmd::file::set_object_records(cadcraft_io::object_records);
        // What a DXF before 2007 leaves out for its proxies' string streams (#3229).
        cadcraft_engine::cmd::file::set_proxies_lost(cadcraft_io::proxies_lost);
        cadcraft_engine::cmd::file::set_dwg_compat_lost(cadcraft_io::dwg_compat_lost);
        cadcraft_engine::cmd::file::set_dwg_notes(cadcraft_io::dwg_notes);
        let Some(canvas) = app_canvas() else {
            log::error!("missing <canvas id=\"{CANVAS_ID}\">");
            return;
        };
        // `?host=parent`: a same-origin page framing CADCraft (such as a Nextcloud app) opens
        // drawings in it and stores what it saves. Otherwise `data-host="page"` on the canvas
        // opts in a page that runs CADCraft in its own document (no iframe) and talks over DOM
        // `CustomEvent`s on the canvas (`host`). With neither, there is no file system here:
        // saved files reach the user as browser downloads; an unframed `?host=parent` stays
        // that normal app.
        let bridge = crate::host::Bridge::connect(&canvas);
        #[cfg(feature = "collab")]
        let live = match crate::room_url::Config::from_query(&query()) {
            Ok(Some(config)) => {
                if let Some(cabinet) = &config.cabinet {
                    crate::commit::configure(cabinet, &config.room);
                }
                match Live::connect(config) {
                    Ok(live) => Some(live),
                    Err(error) => {
                        log::error!("the shared session was not opened: {error}");
                        None
                    }
                }
            }
            Ok(None) => None,
            Err(error) => {
                log::error!("{error}");
                None
            }
        };
        // The delivery hook is installed once: a page with a cabinet publishes its Save there; a
        // host page still receives the file; otherwise Save downloads it.
        #[cfg(feature = "collab")]
        let committing = live.as_ref().is_some_and(|live| live.config.cabinet.is_some());
        #[cfg(not(feature = "collab"))]
        let committing = false;
        match &bridge {
            Some(bridge) => {
                bridge.install();
                cadcraft_engine::cmd::file::set_deliver(crate::host::deliver);
            }
            None => {
                #[cfg(feature = "collab")]
                if committing {
                    cadcraft_engine::cmd::file::set_deliver(crate::commit::deliver);
                } else {
                    cadcraft_engine::cmd::file::set_deliver(crate::download::download);
                }
                #[cfg(not(feature = "collab"))]
                cadcraft_engine::cmd::file::set_deliver(crate::download::download);
            }
        }
        let app_bridge = bridge.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let Some(document) = web_sys::window().and_then(|w| w.document()) else { return };
            let mut options = eframe::WebOptions::default();
            if query().contains("webgl")
                && let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
            {
                create.instance_descriptor.backends = eframe::wgpu::Backends::GL;
            }
            let result = eframe::WebRunner::new()
                .start(
                    canvas,
                    options,
                    Box::new(move |cc| {
                        cadcraft_ui_egui::framework::install_headless(&cc.egui_ctx);
                        cadcraft_ui_egui::theme::set_font_fetcher(std::sync::Arc::new(crate::fonts::BrowserFetcher));
                        // Embedded, the host sends the drawing: start on the Start tab, not Drawing1.
                        let session = if app_bridge.is_some() { Session::empty() } else { Session::new() };
                        let control = crate::api::install(cc.egui_ctx.clone());
                        let mut app = CadApp::new(session, services()).with_control(control);
                        // The provider capability is independent of the parent and same-document host modes.
                        // Avoid two hosts competing for the same Save command.
                        if app_bridge.is_none() {
                            if let Err(error) = crate::file_providers::install(app.file_providers.clone(), cc.egui_ctx.clone()) {
                                log::error!("file provider capability could not be installed: {error:?}");
                            }
                        }
                        app.system_languages =
                            web_sys::window().map(|w| w.navigator().languages().iter().filter_map(|v| v.as_string()).collect()).unwrap_or_default();
                        if let Some(profile) = cc.storage.and_then(|s| s.get_string(cadcraft_ui_egui::options::PROFILE_KEY)) {
                            app.load_profile(&profile);
                        }
                        if let Some(prefs) = cc.storage.and_then(|s| s.get_string(cadcraft_ui_egui::PREFS_KEY)) {
                            app.load_prefs(&prefs);
                        }
                        if let Some(layout) = cc.storage.and_then(|s| s.get_string(crate::panel_layout::KEY))
                            && let Err(error) = crate::panel_layout::restore(&mut app.ui, &layout)
                        {
                            log::warn!("panel layout was not restored: {error}");
                        }
                        // `?cpu`: no render state for the app, so the canvas draws with egui shapes.
                        if !crate::wants_cpu(&query())
                            && let Some(rs) = &cc.wgpu_render_state
                        {
                            // eframe's web runner has no stencil buffer: clipped layout
                            // viewports stay in the layout's display list.
                            app.set_wgpu(rs, None);
                        }
                        if query().contains("sample") {
                            let _ = app.run("ui.sample", serde_json::json!({}));
                        }
                        // No paths on the web: OPEN asks the browser's file picker, which reads the
                        // chosen file in the background (`upload.rs`), so the picker returns none.
                        let inbox = crate::upload::Inbox::new(&cc.egui_ctx);
                        let picker = inbox.clone();
                        app.services.pick_open = Some(Box::new(move || {
                            picker.pick();
                            None
                        }));
                        let host = app_bridge.inspect(|bridge| {
                            bridge.listen(inbox.clone());
                            bridge.post_ready();
                        });
                        let reduced_motion = web_sys::window().and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten());
                        #[cfg(feature = "collab")]
                        let shell = Box::new(Shell(app, inbox, host, reduced_motion, None, live));
                        #[cfg(not(feature = "collab"))]
                        let shell = Box::new(Shell(app, inbox, host, reduced_motion, None));
                        Ok(shell)
                    }),
                )
                .await;
            if let (Err(e), Some(bridge)) = (&result, &bridge) {
                bridge.post_failed(&format!("{e:?}"));
            }
            if let Some(el) = document.get_element_by_id(LOADING_ID) {
                match result {
                    Ok(()) => el.remove(),
                    Err(e) => {
                        el.set_inner_html(&format!("<p>CADCraft failed to start: {e:?}</p><p>A browser with WebGPU or WebGL2 is required.</p>"))
                    }
                }
            }
        });
    }
}

/// True when the URL query (`?cpu&sample`) has a `cpu` flag: the CPU canvas path is requested.
#[cfg(any(target_arch = "wasm32", test))]
fn wants_cpu(query: &str) -> bool {
    query.trim_start_matches('?').split('&').any(|p| p == "cpu" || p.starts_with("cpu="))
}

/// The browser tab title: the open drawing's file name, a bullet once it has unsaved changes,
/// and the app name (`drawing.dwg • — CADCraft`), or just the app name with no drawing. An
/// embedding page (`?host=parent`) reads it to tell which drawing opened and whether it is dirty.
#[cfg(any(target_arch = "wasm32", test))]
fn document_title(name: Option<&str>, dirty: bool) -> String {
    match name.filter(|n| !n.trim().is_empty()) {
        Some(name) => format!("{name}{} — CADCraft", if dirty { " •" } else { "" }),
        None => "CADCraft".to_string(),
    }
}

/// The title to write this frame, or `None` while the page already shows it: the browser needs
/// the document title only when it changes, not on every frame.
#[cfg(any(target_arch = "wasm32", test))]
fn title_to_send(sent: &mut Option<String>, name: Option<&str>, dirty: bool) -> Option<String> {
    let title = document_title(name, dirty);
    if sent.as_deref() == Some(title.as_str()) {
        return None;
    }
    *sent = Some(title.clone());
    Some(title)
}

/// Writes a changed title through `write` (on the web, the browser's document title) and reports
/// whether it wrote one. Split from [`title_to_send`] so the change decision and the write are
/// both testable: eframe's web backend ignores `egui::ViewportCommand::Title`, so a title that is
/// computed but not written leaves the tab on `CADCraft`.
#[cfg(any(target_arch = "wasm32", test))]
fn push_title(sent: &mut Option<String>, name: Option<&str>, dirty: bool, write: impl FnOnce(&str)) -> bool {
    match title_to_send(sent, name, dirty) {
        Some(title) => {
            write(&title);
            true
        }
        None => false,
    }
}

#[cfg(target_arch = "wasm32")]
mod upload;

#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    eprintln!("cadcraft-web only runs in the browser: build it with `trunk build --release` in apps/cadcraft-web");
}

#[cfg(test)]
mod tests {
    use super::{document_title, push_title, title_to_send, wants_cpu};

    /// Guards the `?cpu` URL flag: only a whole `cpu` query parameter (bare or with a value)
    /// selects the CPU canvas, so `?sample` and `?gpucpu` stay on the GPU path.
    #[test]
    fn cpu_flag_is_detected() {
        assert!(wants_cpu("?cpu"));
        assert!(wants_cpu("?cpu&sample"));
        assert!(wants_cpu("?sample&cpu"));
        assert!(!wants_cpu(""));
        assert!(!wants_cpu("?sample"));
        assert!(!wants_cpu("?webgl&sample"));
        assert!(!wants_cpu("?gpucpu"));
    }

    /// Guards the tab title text: a drawing contributes its name and, when dirty, a trailing
    /// bullet; a blank or missing name leaves the app name alone and never shows a bullet.
    #[test]
    fn viewport_title_names_the_document_and_marks_unsaved_changes() {
        assert_eq!(document_title(Some("drawing.dwg"), false), "drawing.dwg — CADCraft");
        assert_eq!(document_title(Some("drawing.dwg"), true), "drawing.dwg • — CADCraft");
        assert_eq!(document_title(Some("Drawing1"), false), "Drawing1 — CADCraft");
        assert_eq!(document_title(None, false), "CADCraft");
        assert_eq!(document_title(None, true), "CADCraft");
        assert_eq!(document_title(Some("   "), true), "CADCraft");
    }

    /// Guards the change signal: a title is sent on open, rename, dirty change and close, but
    /// never twice in a row, so an idle tab is not repainted by a repeated title command.
    #[test]
    fn viewport_title_follows_open_rename_and_dirty_changes_only() {
        let mut sent = None;
        assert_eq!(title_to_send(&mut sent, Some("drawing.dwg"), false).as_deref(), Some("drawing.dwg — CADCraft"));
        // The page already has it: send nothing.
        assert_eq!(title_to_send(&mut sent, Some("drawing.dwg"), false), None);
        // Unsaved changes add the bullet.
        assert_eq!(title_to_send(&mut sent, Some("drawing.dwg"), true).as_deref(), Some("drawing.dwg • — CADCraft"));
        // A rename shows the new name.
        assert_eq!(title_to_send(&mut sent, Some("plan.dwg"), true).as_deref(), Some("plan.dwg • — CADCraft"));
        // Saving clears it again.
        assert_eq!(title_to_send(&mut sent, Some("plan.dwg"), false).as_deref(), Some("plan.dwg — CADCraft"));
        // Closing the last drawing leaves the app name only.
        assert_eq!(title_to_send(&mut sent, None, false).as_deref(), Some("CADCraft"));
        assert_eq!(title_to_send(&mut sent, None, false), None);
    }

    /// Guards the title write: every changed title reaches the writer (on the web, the browser
    /// document title) exactly once, and an unchanged one is not written again. Without the write
    /// the tab and an embedding page stay on `CADCraft` however the drawing changes.
    #[test]
    fn changed_title_reaches_the_document_title_writer_once() {
        let mut sent = None;
        let mut written: Vec<String> = Vec::new();
        assert!(push_title(&mut sent, Some("drawing.dwg"), false, |title| written.push(title.to_owned())));
        // Unchanged: nothing is written again.
        assert!(!push_title(&mut sent, Some("drawing.dwg"), false, |title| written.push(title.to_owned())));
        // Unsaved changes are written.
        assert!(push_title(&mut sent, Some("drawing.dwg"), true, |title| written.push(title.to_owned())));
        // Closing the drawing writes the app name.
        assert!(push_title(&mut sent, None, false, |title| written.push(title.to_owned())));
        assert_eq!(written, ["drawing.dwg — CADCraft", "drawing.dwg • — CADCraft", "CADCraft"]);
    }
}
