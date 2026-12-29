//! Asynchronous file probes for the Image Manager. Only paths are sent to the worker;
//! placements, reference counts and loaded pixels remain with the current drawing.

use std::collections::BTreeSet;
use std::sync::Arc;

use cadcraft_engine::cmd::ImageReference;

#[derive(Debug)]
pub(super) struct Found {
    paths: BTreeSet<String>,
    confined: bool,
}

pub(super) fn row_status(row: &ImageReference, found: Option<&Found>) -> &'static str {
    if row.pixels.is_some() {
        "Loaded"
    } else {
        match found {
            Some(result) if result.paths.contains(&row.path) => "Not loaded",
            // The resolver reports both a denied lookup and absence as None. A confined
            // negative is therefore not evidence that the file is missing.
            Some(result) if !result.confined => "Not Found",
            _ => "Not checked",
        }
    }
}

pub(super) fn files(app: &crate::CadApp, ui: &egui::Ui, uid: u64, host: Option<String>, rows: &[ImageReference]) -> Option<Arc<Found>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::files(app, ui, uid, host, rows)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // The web app cannot resolve external drawing-relative files; loaded pixels still show.
        let _ = (app, uid, host, rows);
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        None
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::{Arc, Found, ImageReference};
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

        fn probe(&self) -> Found {
            // The engine's read roots are thread-local; carry the caller's authority over.
            let paths = file_access::confine(self.roots.as_ref(), || {
                self.paths.iter().filter(|path| image_file_found_at(path, self.host.as_deref()).is_some()).cloned().collect()
            });
            Found { paths, confined: self.roots.is_some() }
        }
    }

    // A slow filesystem operation cannot be cancelled safely. Reserve a second slot
    // for another drawing or authority without allowing an unlimited number of workers.
    const MAX_PENDING: usize = 2;

    #[derive(Clone)]
    struct Pending {
        query: Query,
        receiver: Arc<Mutex<mpsc::Receiver<Found>>>,
    }

    impl Pending {
        fn start(query: &Query) -> Option<Self> {
            let (tx, rx) = mpsc::channel();
            let work = query.clone();
            let _worker = std::thread::Builder::new()
                .name("cadcraft-image-probe".into())
                .spawn(move || {
                    let _ = tx.send(work.probe());
                })
                .ok()?;
            Some(Self { query: query.clone(), receiver: Arc::new(Mutex::new(rx)) })
        }
    }

    #[derive(Clone)]
    struct Completed {
        query: Query,
        at: f64,
        found: Arc<Found>,
    }

    #[derive(Clone, Default)]
    struct Cache {
        pending: Vec<Pending>,
        completed: Option<Completed>,
        retry: Option<(Query, f64)>,
    }

    impl Cache {
        fn poll(&mut self, query: &Query, now: f64) {
            for pending in std::mem::take(&mut self.pending) {
                // The worker owns only the sender, never the UI's receiver lock.
                let result = pending.receiver.lock().map_or(Err(mpsc::TryRecvError::Disconnected), |rx| rx.try_recv());
                match result {
                    Ok(found) if pending.query.same_as(query) => {
                        self.completed = Some(Completed { query: pending.query, at: now, found: Arc::new(found) });
                    }
                    Err(mpsc::TryRecvError::Empty) => self.pending.push(pending),
                    Err(mpsc::TryRecvError::Disconnected) if pending.query.same_as(query) => {
                        self.retry = Some((pending.query, now + 1.0));
                    }
                    _ => {}
                }
            }
        }

        fn matching(&self, query: &Query) -> Option<&Completed> {
            self.completed.as_ref().filter(|done| done.query.same_as(query))
        }

        fn refresh(&mut self, query: &Query, now: f64) {
            self.refresh_with(query, now, Pending::start);
        }

        fn refresh_with(&mut self, query: &Query, now: f64, start: impl FnOnce(&Query) -> Option<Pending>) {
            self.poll(query, now);
            // Keep the last matching result visible during a refresh. A query already
            // in flight, or a failed start of that same query, must not start again yet.
            if self.pending.len() >= MAX_PENDING
                || self.pending.iter().any(|pending| pending.query.same_as(query))
                || query.paths.is_empty()
                || self.matching(query).is_some_and(|done| now - done.at < 1.0)
                || self.retry.as_ref().is_some_and(|(failed, at)| failed.same_as(query) && now < *at)
            {
                return;
            }
            if let Some(pending) = start(query) {
                self.pending.push(pending);
                self.retry = None;
            } else {
                // Failure to start is not evidence that a file is missing.
                self.retry = Some((query.clone(), now + 1.0));
            }
        }
    }

    pub(super) fn files(app: &crate::CadApp, ui: &egui::Ui, uid: u64, host: Option<String>, rows: &[ImageReference]) -> Option<Arc<Found>> {
        let id = egui::Id::unique("raster-image-file-status");
        let now = ui.input(|i| i.time);
        let query = Query::for_rows(app, uid, host, rows);
        let mut cache = ui.data(|d| d.get_temp::<Cache>(id)).unwrap_or_default();
        cache.refresh(&query, now);
        let found = cache.matching(&query).map(|done| done.found.clone());
        let delay = if cache.pending.is_empty() { Duration::from_secs(1) } else { Duration::from_millis(100) };
        ui.ctx().request_repaint_after(delay);
        ui.data_mut(|d| d.insert_temp(id, cache));
        found
    }

    #[cfg(test)]
    mod tests {
        use super::super::row_status;
        use super::*;
        use std::collections::BTreeSet;

        fn query(uid: u64) -> Query {
            Query { uid, host: None, paths: Arc::new(vec!["plan.png".into()]), roots: None }
        }

        fn pending(query: &Query) -> (Pending, mpsc::Sender<Found>) {
            let (tx, rx) = mpsc::channel();
            (Pending { query: query.clone(), receiver: Arc::new(Mutex::new(rx)) }, tx)
        }

        fn found(paths: BTreeSet<String>) -> Found {
            Found { paths, confined: false }
        }

        #[test]
        fn a_slow_probe_never_blocks_rows_or_replaces_another_drawings_status() {
            let first = query(1);
            let second = query(2);
            let third = query(3);
            let (first_pending, first_tx) = pending(&first);
            let mut cache = Cache { pending: vec![first_pending], ..Default::default() };

            // The first lookup has not answered. The second must be able to start.
            let (second_pending, second_tx) = pending(&second);
            cache.refresh_with(&second, 0.0, |_| Some(second_pending));
            assert_eq!(cache.pending.len(), MAX_PENDING);
            assert!(cache.matching(&second).is_none());
            // Repeated paints and drawing switches cannot start unlimited blocked workers.
            cache.refresh_with(&second, 0.1, |_| panic!("duplicate probe"));
            cache.refresh_with(&third, 0.2, |_| panic!("worker budget exceeded"));
            assert_eq!(cache.pending.len(), MAX_PENDING);

            second_tx.send(found(BTreeSet::from(["plan.png".into()]))).unwrap();
            cache.poll(&second, 1.0);
            assert_eq!(cache.pending.len(), 1);
            let row = ImageReference { name: "Plan".into(), path: "plan.png".into(), references: 2, pixels: None };
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not loaded");
            assert!(cache.matching(&first).is_none());
            let moved = Query { host: Some("other/drawing.dxf".into()), ..second.clone() };
            let confined = Query { roots: Some(AutomationRoots::none()), ..second.clone() };
            assert!(cache.matching(&moved).is_none());
            assert!(cache.matching(&confined).is_none());

            // The late result must not overwrite the current drawing's status.
            first_tx.send(found(BTreeSet::new())).unwrap();
            cache.poll(&second, 2.0);
            assert!(cache.pending.is_empty());
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not loaded");

            // A refresh on the same drawing keeps its last result until the new result arrives.
            let (refresh_pending, refresh_tx) = pending(&second);
            cache.refresh_with(&second, 4.0, |_| Some(refresh_pending));
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not loaded");
            refresh_tx.send(found(BTreeSet::new())).unwrap();
            cache.poll(&second, 5.0);
            assert_eq!(row_status(&row, cache.matching(&second).map(|done| done.found.as_ref())), "Not Found");
        }

        #[test]
        fn a_change_of_authority_gets_a_free_slot_without_showing_the_old_result() {
            let ambient = query(1);
            let confined = Query { roots: Some(AutomationRoots::none()), ..ambient.clone() };
            let (old, old_tx) = pending(&ambient);
            let mut cache = Cache { pending: vec![old], ..Default::default() };
            let (next, tx) = pending(&confined);
            cache.refresh_with(&confined, 0.0, |_| Some(next));
            assert_eq!(cache.pending.len(), MAX_PENDING);

            // The confined lookup completes while the unrestricted worker is still blocked.
            tx.send(Found { paths: BTreeSet::new(), confined: true }).unwrap();
            cache.poll(&confined, 1.0);
            let row = ImageReference { name: "Plan".into(), path: "plan.png".into(), references: 1, pixels: None };
            assert_eq!(row_status(&row, cache.matching(&confined).map(|done| done.found.as_ref())), "Not checked");
            assert!(cache.matching(&ambient).is_none());

            // The freed slot can now be used by a third query, still with only two workers.
            let another = query(2);
            let (next, _tx) = pending(&another);
            cache.refresh_with(&another, 1.1, |_| Some(next));
            assert_eq!(cache.pending.len(), MAX_PENDING);
            old_tx.send(found(BTreeSet::from(["plan.png".into()]))).unwrap();
            cache.poll(&confined, 1.2);
            assert_eq!(row_status(&row, cache.matching(&confined).map(|done| done.found.as_ref())), "Not checked");
        }

        #[test]
        fn a_failed_probe_only_delays_retrying_its_own_query() {
            let first = query(1);
            let second = query(2);
            let mut cache = Cache::default();
            cache.refresh_with(&first, 0.0, |_| None);
            cache.refresh_with(&first, 0.1, |_| panic!("retry too soon"));
            let (next, tx) = pending(&second);
            cache.refresh_with(&second, 0.1, |_| Some(next));
            assert_eq!(cache.pending.len(), 1);
            // A disconnected old worker does not delay a different query.
            drop(tx);
            let (next, _tx) = pending(&first);
            cache.refresh_with(&first, 0.2, |_| Some(next));
            assert!(cache.pending.iter().any(|p| p.query.same_as(&first)));
        }

        fn run_probe(query: &Query) -> Found {
            let mut cache = Cache::default();
            cache.refresh(query, 0.0);
            let pending = cache.pending.pop().unwrap();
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
            assert_eq!(row_status(&row, Some(&run_probe(&denied))), "Not checked");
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
            assert_eq!(run_probe(&ambient).paths, BTreeSet::from([rows[0].path.clone(), rows[1].path.clone()]));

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
            let result = run_probe(&deferred);
            assert_eq!(result.paths, BTreeSet::from([rows[0].path.clone()]));
            assert_eq!(row_status(&rows[0], Some(&result)), "Not loaded");
            assert_eq!(row_status(&rows[1], Some(&result)), "Not checked");
            drop(app);
            std::fs::remove_dir_all(folder).unwrap();
        }
    }
}
