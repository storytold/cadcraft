//! Asynchronous file probes for the Image Manager. Only paths are sent to the worker;
//! placements, reference counts and loaded pixels remain with the current drawing.

use std::collections::BTreeSet;
use std::sync::Arc;

use cadcraft_engine::cmd::ImageReference;

pub(super) fn row_status(row: &ImageReference, found: Option<&BTreeSet<String>>) -> &'static str {
    if row.pixels.is_some() {
        "Loaded"
    } else {
        match found {
            Some(files) if files.contains(&row.path) => "Not loaded",
            Some(_) => "Not Found",
            None => "Not checked",
        }
    }
}

pub(super) fn files(app: &crate::CadApp, ui: &egui::Ui, uid: u64, host: Option<String>, rows: &[ImageReference]) -> Option<Arc<BTreeSet<String>>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::files(app, ui, uid, host, rows)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // The web app cannot resolve external drawing-relative files; loaded pixels still show.
        let _ = (app, uid, host, rows);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        Some(Arc::new(BTreeSet::new()))
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{Arc, BTreeSet, ImageReference};
    use cadcraft_engine::cmd::image_file_found_at;
    use cadcraft_engine::file_access::{self, AutomationRoots};
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    #[derive(Clone)]
    struct Query {
        uid: u64,
        host: Option<String>,
        paths: Arc<Vec<String>>,
        roots: Option<Arc<AutomationRoots>>,
    }

    impl Query {
        fn for_rows(app: &crate::CadApp, uid: u64, host: Option<String>, rows: &[ImageReference]) -> Self {
            Self {
                uid,
                host,
                paths: Arc::new(rows.iter().filter(|row| row.pixels.is_none()).map(|row| row.path.clone()).collect()),
                // A docking command (or ui.set) may only show the palette on a later,
                // unconfined paint. Use the live agent link's roots even then, including
                // when the panel was already open and an agent can inspect its result.
                roots: file_access::current().or_else(|| app.agents.active_roots()),
            }
        }

        /// File status can be reused after an edit that changes only placements, but never
        /// across drawings, Save As, changed file references or different read authority.
        fn same_as(&self, other: &Self) -> bool {
            self.uid == other.uid
                && self.host == other.host
                && self.paths == other.paths
                && match (&self.roots, &other.roots) {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                }
        }

        fn probe(&self) -> BTreeSet<String> {
            // The engine's read roots are thread-local; carry the caller's authority over.
            file_access::confine(self.roots.as_ref(), || {
                self.paths.iter().filter(|path| image_file_found_at(path, self.host.as_deref()).is_some()).cloned().collect()
            })
        }
    }

    type Found = BTreeSet<String>;

    #[derive(Clone)]
    struct Pending {
        query: Query,
        receiver: Arc<Mutex<mpsc::Receiver<Found>>>,
    }

    #[derive(Clone)]
    struct Completed {
        query: Query,
        at: f64,
        found: Arc<Found>,
    }

    #[derive(Clone, Default)]
    struct Cache {
        pending: Option<Pending>,
        completed: Option<Completed>,
        retry_after: f64,
    }

    impl Cache {
        fn poll(&mut self, query: &Query, now: f64) {
            let Some(pending) = self.pending.take() else { return };
            // The worker owns only the sender, never the UI's receiver lock.
            let result = pending.receiver.lock().map_or(Err(mpsc::TryRecvError::Disconnected), |rx| rx.try_recv());
            match result {
                Ok(found) if pending.query.same_as(query) => {
                    self.completed = Some(Completed { query: pending.query, at: now, found: Arc::new(found) });
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => self.pending = Some(pending),
                Err(mpsc::TryRecvError::Disconnected) => self.retry_after = now + 1.0,
            }
        }

        fn matching(&self, query: &Query) -> Option<&Completed> {
            self.completed.as_ref().filter(|done| done.query.same_as(query))
        }

        fn refresh(&mut self, query: &Query, now: f64) {
            self.poll(query, now);
            // One worker per palette, even if the drawing changes while a network file
            // is taking a long time. Keep the last matching result visible during refresh.
            if self.pending.is_some()
                || query.paths.is_empty()
                || self.matching(query).is_some_and(|done| now - done.at < 1.0)
                || now < self.retry_after
            {
                return;
            }
            let (tx, rx) = mpsc::channel();
            let work = query.clone();
            if std::thread::Builder::new()
                .name("cadcraft-image-probe".into())
                .spawn(move || {
                    let _ = tx.send(work.probe());
                })
                .is_ok()
            {
                self.pending = Some(Pending { query: query.clone(), receiver: Arc::new(Mutex::new(rx)) });
            } else {
                // Failure to start is not evidence that a file is missing.
                self.retry_after = now + 1.0;
            }
        }
    }

    pub(super) fn files(
        app: &crate::CadApp,
        ui: &egui::Ui,
        uid: u64,
        host: Option<String>,
        rows: &[ImageReference],
    ) -> Option<Arc<BTreeSet<String>>> {
        let id = egui::Id::unique("raster-image-file-status");
        let now = ui.input(|i| i.time);
        let query = Query::for_rows(app, uid, host, rows);
        let mut cache = ui.data(|d| d.get_temp::<Cache>(id)).unwrap_or_default();
        cache.refresh(&query, now);
        let found = cache.matching(&query).map(|done| done.found.clone());
        let delay = if cache.pending.is_some() { Duration::from_millis(100) } else { Duration::from_secs(1) };
        ui.ctx().request_repaint_after(delay);
        ui.data_mut(|d| d.insert_temp(id, cache));
        found
    }

    #[cfg(test)]
    mod tests {
        use super::super::row_status;
        use super::*;

        fn query(uid: u64) -> Query {
            Query { uid, host: None, paths: Arc::new(vec!["plan.png".into()]), roots: None }
        }

        #[test]
        fn a_slow_probe_never_blocks_rows_or_replaces_another_drawings_status() {
            let first = query(1);
            let second = query(2);
            let (tx, rx) = mpsc::channel();
            let mut cache = Cache { pending: Some(Pending { query: first.clone(), receiver: Arc::new(Mutex::new(rx)) }), ..Default::default() };
            // Nothing has answered yet. A drawing switch must not wait or start another worker.
            cache.refresh(&second, 0.0);
            assert!(cache.pending.as_ref().is_some_and(|pending| pending.query.same_as(&first)));
            assert!(cache.matching(&second).is_none());

            tx.send(BTreeSet::from(["plan.png".into()])).unwrap();
            cache.poll(&second, 1.0);
            assert!(cache.pending.is_none());
            assert!(cache.matching(&second).is_none());

            let (tx, rx) = mpsc::channel();
            cache.pending = Some(Pending { query: second.clone(), receiver: Arc::new(Mutex::new(rx)) });
            tx.send(BTreeSet::from(["plan.png".into()])).unwrap();
            cache.poll(&second, 2.0);
            let row = ImageReference { name: "Plan".into(), path: "plan.png".into(), references: 2, pixels: None };
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not loaded");
            assert!(cache.matching(&first).is_none());
            let moved = Query { host: Some("other/drawing.dxf".into()), ..second.clone() };
            let confined = Query { roots: Some(AutomationRoots::none()), ..second.clone() };
            assert!(cache.matching(&moved).is_none());
            assert!(cache.matching(&confined).is_none());

            // A refresh on the same drawing keeps its last status until the new result arrives.
            let (tx, rx) = mpsc::channel();
            cache.pending = Some(Pending { query: second.clone(), receiver: Arc::new(Mutex::new(rx)) });
            cache.refresh(&second, 4.0);
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not loaded");
            tx.send(BTreeSet::new()).unwrap();
            cache.poll(&second, 5.0);
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not Found");
        }

        fn run_probe(query: &Query) -> Found {
            let mut cache = Cache::default();
            cache.refresh(query, 0.0);
            let pending = cache.pending.take().unwrap();
            let receiver = pending.receiver.lock().unwrap();
            receiver.recv_timeout(Duration::from_secs(10)).unwrap()
        }

        #[test]
        fn a_restored_image_file_is_found_without_a_drawing_edit_and_roots_apply() {
            let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let folder = std::env::temp_dir().join(format!("cadcraft-image-probe-{}-{unique}", std::process::id()));
            std::fs::create_dir(&folder).unwrap();
            let query = Query { host: Some(folder.join("drawing.dxf").to_string_lossy().into_owned()), ..query(1) };
            let row = ImageReference { name: "Plan".into(), path: "plan.png".into(), references: 1, pixels: None };
            assert_eq!(row_status(&row, Some(&run_probe(&query))), "Not Found");
            std::fs::write(folder.join("plan.png"), b"").unwrap();
            assert_eq!(row_status(&row, Some(&run_probe(&query))), "Not loaded");
            let denied = Query { roots: Some(AutomationRoots::none()), ..query };
            assert_eq!(row_status(&row, Some(&run_probe(&denied))), "Not Found");
            std::fs::remove_dir_all(folder).unwrap();
        }

        #[test]
        fn an_agent_opening_images_keeps_the_probe_confined_on_later_paints() {
            use craft_automation::agents::{AgentLink, AgentSwitch};
            use serde_json::json;

            let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            let folder = std::env::temp_dir().join(format!("cadcraft-image-agent-{}-{unique}", std::process::id()));
            let inbox = folder.join("agents");
            std::fs::create_dir_all(&inbox).unwrap();
            let inside = inbox.join("allowed.png");
            let outside = folder.join("outside.png");
            std::fs::write(&inside, b"").unwrap();
            std::fs::write(&outside, b"").unwrap();
            let rows: Vec<_> = [&inside, &outside]
                .into_iter()
                .map(|path| ImageReference { name: String::new(), path: path.to_string_lossy().into_owned(), references: 1, pixels: None })
                .collect();
            let mut app = crate::CadApp::new(cadcraft_engine::Session::new(), crate::Services::default());
            let uid = app.session.state().unwrap().uid;
            let ambient = Query::for_rows(&app, uid, None, &rows);
            assert_eq!(run_probe(&ambient), BTreeSet::from([rows[0].path.clone(), rows[1].path.clone()]));

            let ctx = egui::Context::default();
            let link = AgentLink::new(Some(folder.clone()), "CADCraft test");
            app.agents = crate::agents::Agents::new(link, AgentSwitch::fixed(true, true), Some(folder.clone())).with_default_folder(Some(inbox));
            app.agents.sync(&ctx);
            assert!(app.agents.status().port.is_some());
            let roots = app.agents.roots();
            file_access::confine(Some(&roots), || app.run("ui.dock", json!({"operation": "open", "panel": "images"}))).unwrap();
            assert!(app.ui.docking.layout().contains(&crate::docking::Panel::Images));
            assert!(file_access::current().is_none(), "the opening command has ended");

            // The next paint constructs its query outside the command's scope.
            // It must neither reuse the ambient result nor probe the denied reference.
            let deferred = Query::for_rows(&app, uid, None, &rows);
            assert!(!deferred.same_as(&ambient));
            assert_eq!(run_probe(&deferred), BTreeSet::from([rows[0].path.clone()]));
            drop(app);
            std::fs::remove_dir_all(folder).unwrap();
        }
    }
}
