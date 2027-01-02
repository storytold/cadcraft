//! Display-list rebuilds that only follow the view run on a worker thread, as AutoCAD redraws
//! instead of regenerating while you zoom and pan.
//!
//! Zooming past a 2x tessellation band or panning out of the area the list was built for used to
//! rebuild the list (and convert it to GPU vertex data) on the UI thread: on a hatched 12k-entity
//! drawing each step froze the window for 2-3 s. The current list can be drawn at any view (it
//! holds only what is near the area it was built for, and curves and dashes are a band coarser or
//! finer than ideal), so the canvas keeps drawing it, scaled and moved by the view uniform, while
//! the worker builds the new one: past that area, objects show when it is done.
//! A view that needs a different list cancels the build in flight (dropping
//! its [`Job`] sets the build's cancel flag, see `cadcraft_render::Options::cancel`) and starts
//! one for itself, so a long scroll through many zoom bands builds only for where it stops.
//! An edit is still drawn at once, never late: its objects are built on the UI thread and put in
//! the current list (`cadcraft_render::rebuild_changed`), or everything is. The web build has no
//! threads and rebuilds synchronously.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use cadcraft_color::Rgb;
use cadcraft_doc::{Drawing, Space};
use cadcraft_geom::{Bounds2, Vec2};
use cadcraft_render::{DisplayList, Kind, Options};

use crate::gpu::Weights;

/// What a build needs: the drawing (shared, never copied), the space and the options.
pub(super) struct Request {
    pub doc: Arc<Drawing>,
    pub space: Space,
    pub opts: Options,
    /// Also convert the list to GPU vertex data (GPU canvas only).
    pub mesh: Option<MeshRequest>,
}

/// How to convert the list for the GPU: the view the vertex origin is chosen for and the
/// background the colours resolve against (paper when the list is a layout's sheet).
pub(super) struct MeshRequest {
    pub view_center: Vec2,
    pub view_height: f64,
    pub model_bg: Rgb,
    pub paper_bg: Rgb,
    pub weights: Weights,
    /// Create the GPU buffers on the worker too, so the frame that swaps the list in only swaps
    /// buffers (`None`: the paint callback uploads them).
    pub device: Option<egui_wgpu::wgpu::Device>,
}

/// A finished build.
pub(super) struct Built {
    pub list: DisplayList,
    pub build_ms: f64,
    pub mesh: Option<BuiltMesh>,
}

pub(super) struct BuiltMesh {
    pub data: crate::gpu::MeshData,
    pub origin: Vec2,
    pub bg: Rgb,
    pub weights: Weights,
    /// Indices of the infinite lines (drawn on the CPU in GPU mode).
    pub infinite: Vec<usize>,
    pub ms: f64,
}

/// A build in flight: the list key and options (with the area) it is for, and where its result
/// arrives. Dropping it cancels the build.
pub(super) struct Job {
    pub key: super::ListKey,
    pub opts: Options,
    rx: Receiver<Built>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// What [`Job::poll`] found.
pub(super) enum Poll {
    Pending,
    Done(Box<Built>),
    /// The worker died without a result (it panicked).
    Lost,
}

impl Job {
    pub fn poll(&self) -> Poll {
        match self.rx.try_recv() {
            Ok(b) => Poll::Done(Box::new(b)),
            Err(TryRecvError::Empty) => Poll::Pending,
            Err(TryRecvError::Disconnected) => Poll::Lost,
        }
    }

    /// Whether this build serves list `key` for the visible area `visible`.
    pub fn serves(&self, key: &super::ListKey, visible: &Bounds2) -> bool {
        self.key == *key && self.opts.view.is_none_or(|w| visible.is_empty() || w.contains_box(visible))
    }
}

/// Build `req` on the calling thread; `None` once it has been cancelled (the partial list and
/// any vertex data made for it are thrown away).
fn run(req: Request) -> Option<Built> {
    run_until(req, Options::cancelled)
}

/// [`run`], asking `cancelled` whether the build has been cancelled: once the list is built (the
/// list build itself watches `req.opts`), while it is converted to vertex data (see
/// [`crate::gpu::build_mesh_until`]) and before any buffers are made from that.
fn run_until(req: Request, mut cancelled: impl FnMut(&Options) -> bool) -> Option<Built> {
    let t0 = crate::now_ms();
    let list = cadcraft_render::build(&req.doc, &req.space, &req.opts);
    if cancelled(&req.opts) {
        return None;
    }
    let build_ms = crate::now_ms() - t0;
    let mesh = match req.mesh {
        None => None,
        Some(m) => {
            let t1 = crate::now_ms();
            let origin = crate::gpu::choose_origin(&list.bounds, m.view_center, m.view_height);
            let bg = if list.sheet.is_some() { m.paper_bg } else { m.model_bg };
            // Cancelled while converting: no result at all, not a list without its mesh.
            let mut data = crate::gpu::build_mesh_until(&list, origin, bg, m.weights, || cancelled(&req.opts))?;
            if cancelled(&req.opts) {
                return None;
            }
            if let Some(device) = &m.device {
                data.upload_now(device);
            }
            let infinite = list.prims.iter().enumerate().filter(|(_, p)| matches!(p.kind, Kind::Infinite { .. })).map(|(i, _)| i).collect();
            Some(BuiltMesh { data, origin, bg, weights: m.weights, infinite, ms: crate::now_ms() - t1 })
        }
    };
    Some(Built { list, build_ms, mesh })
}

/// Start building `req` on a worker thread for `key`; the worker asks `ctx` for a
/// frame when it is done. `None` when there are no threads (the web build) or none could be
/// started: the caller builds synchronously.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn(mut req: Request, key: super::ListKey, ctx: &egui::Context) -> Option<Job> {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = req.opts.clone();
    req.opts.cancel = Some(cancel.clone());
    let ctx = ctx.clone();
    let spawned = std::thread::Builder::new().name("cadcraft-regen".into()).spawn(move || {
        // A panic drops `tx` unsent: the canvas sees the job as lost and builds on its own. A
        // cancelled build sends nothing either, but its job is gone and nobody is listening.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(req))) {
            Ok(None) => {}
            Ok(Some(built)) => {
                let _ = tx.send(built);
                ctx.request_repaint();
            }
            Err(_) => {
                drop(tx);
                ctx.request_repaint();
            }
        }
    });
    match spawned {
        Ok(_) => Some(Job { key, opts, rx, cancel }),
        Err(e) => {
            log::warn!("canvas: could not start a regen thread ({e}); rebuilding on the UI thread");
            None
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn spawn(_req: Request, _key: super::ListKey, _ctx: &egui::Context) -> Option<Job> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_build_matches_a_synchronous_one() {
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_imperial();
        let line = cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) };
        let Ok(_) = d.add(&Space::Model, cadcraft_doc::Common::default(), cadcraft_doc::EntityKind::Line(line)) else { panic!("add") };
        let doc = Arc::new(d);
        let opts = Options::default();
        let sync = cadcraft_render::build(&doc, &Space::Model, &opts);
        let req = Request {
            doc: doc.clone(),
            space: Space::Model,
            opts: opts.clone(),
            mesh: Some(MeshRequest {
                view_center: Vec2::ZERO,
                view_height: 20.0,
                model_bg: Rgb(0, 0, 0),
                paper_bg: Rgb(255, 255, 255),
                weights: Weights::Off,
                device: None,
            }),
        };
        let ctx = egui::Context::default();
        let Some(job) = spawn(req, Default::default(), &ctx) else { panic!("no worker") };
        let built = loop {
            match job.poll() {
                Poll::Done(b) => break b,
                Poll::Pending => std::thread::sleep(std::time::Duration::from_millis(2)),
                Poll::Lost => panic!("worker lost"),
            }
        };
        assert_eq!(built.list.prims.len(), sync.prims.len());
        assert_eq!(built.list.verts, sync.verts);
        let Some(mesh) = built.mesh else { panic!("no mesh") };
        assert_eq!(mesh.bg, Rgb(0, 0, 0));
        assert!(mesh.data.line_vertices() >= 2);
    }

    #[test]
    fn cancelled_run_makes_nothing() {
        let opts = Options { cancel: Some(Arc::new(AtomicBool::new(true))), ..Default::default() };
        let req = Request { doc: Arc::new(Drawing::new_imperial()), space: Space::Model, opts, mesh: None };
        assert!(run(req).is_none());
    }

    #[test]
    fn a_build_cancelled_while_its_mesh_is_made_returns_nothing() {
        use cadcraft_geom::Vec3;
        let mut d = Drawing::new_imperial();
        let line = cadcraft_doc::Line { a: Vec3::new(0.0, 0.0, 0.0), b: Vec3::new(10.0, 5.0, 0.0) };
        let Ok(_) = d.add(&Space::Model, cadcraft_doc::Common::default(), cadcraft_doc::EntityKind::Line(line)) else { panic!("add") };
        let doc = Arc::new(d);
        let req = || Request {
            doc: doc.clone(),
            space: Space::Model,
            opts: Options::default(),
            mesh: Some(MeshRequest {
                view_center: Vec2::ZERO,
                view_height: 20.0,
                model_bg: Rgb(0, 0, 0),
                paper_bg: Rgb(255, 255, 255),
                weights: Weights::Off,
                device: None,
            }),
        };
        let list = cadcraft_render::build(&doc, &Space::Model, &Options::default());
        let mut converting = 0;
        let Some(_) = crate::gpu::build_mesh_until(&list, Vec2::ZERO, Rgb(0, 0, 0), Weights::Off, || {
            converting += 1;
            false
        }) else {
            panic!("never cancelled")
        };
        // Not cancelled: asked once the list is built, as often as converting it asks, and once
        // more before the buffers would be made.
        let mut checks = 0;
        let Some(built) = run_until(req(), |_| {
            checks += 1;
            false
        }) else {
            panic!("never cancelled")
        };
        assert!(built.mesh.is_some_and(|m| m.data.line_vertices() >= 2));
        assert_eq!(checks, 1 + converting + 1);
        // Cancelled at any of them: nothing, and it is not asked again.
        for when in 1..=checks {
            let mut asked = 0;
            let cancelled = run_until(req(), |_| {
                asked += 1;
                asked == when
            });
            assert!(cancelled.is_none(), "cancelled at check {when}");
            assert_eq!(asked, when);
        }
    }

    #[test]
    fn dropping_a_job_cancels_its_build() {
        let (_tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        drop(Job { key: Default::default(), opts: Options::default(), rx, cancel: cancel.clone() });
        assert!(cancel.load(Ordering::Relaxed));
    }
}
