//! Which renderer draws the window, and what the app does when one can't start.
//!
//! The window draws with wgpu (eframe is built with its `wgpu` renderer only). Where a start fails
//! decides what is tried next:
//!
//! - The adapter, the device or the window's surface can't be made (no adapter for the backends, a
//!   device the driver refuses or loses): eframe returns `Error::Wgpu` before the app exists. The
//!   stencil buffer plays no part, so another adapter is tried.
//! - The window's surface can't be configured, or egui's pipelines are refused: also before the app
//!   exists. The stencil buffer is part of both, so the same adapter is tried without it first.
//! - The driver takes the stencil buffer and then draws nothing, with no error: Mesa's OpenGL on Ivy
//!   Bridge refuses `glTexStorage2D(GL_STENCIL_INDEX8)`, the frame buffer is incomplete and every
//!   frame comes out black (#1724). egui makes the window's stencil buffer a texture it can also
//!   sample, which wgpu's OpenGL backend stores with that call. Before the app is created, [`check`]
//!   clears a small target, without and then with a stencil buffer made the same way, and reads it
//!   back.
//! - The canvas's own pipelines are refused: the canvas draws on the CPU ([`Started::install`]).
//!
//! Not caught: a driver that crashes the process or hangs, a black window whose offscreen check
//! passes (a fault in presenting to the window), a failure after the app was created (an error
//! then ends the start as before), and a panic inside eframe or egui-wgpu.
//!
//! The attempts, in order ([`attempts`]): the start as it always was (DirectX 12 alone on Windows,
//! see `graphics.rs`; eframe's backends elsewhere); OpenGL alone, where those backends have it
//! beside another; then those backends with a software adapter only (WARP, llvmpipe). Each is tried
//! with a stencil buffer, then without. No attempt creates a backend the first one did not, so no
//! driver code runs that the start did not run before: on Windows, where OpenGL is left out because
//! an AMD driver crashes inside it (#31), the fallback is WARP. A start that works today makes only
//! the first attempt, and the check.
//!
//! `WGPU_BACKEND` limits every attempt to its backends, and `CADCRAFT_STENCIL` fixes the stencil
//! buffer. Nothing is remembered between starts: a failed attempt costs a fraction of a second, and
//! a remembered choice would keep a lesser renderer after a failure that happened once.

use std::sync::Arc;
use std::time::Duration;

use cadcraft_ui_egui::CadApp;
use cadcraft_ui_egui::switch::Switch;
use eframe::egui_wgpu::{self, NativeAdapterSelectorMethod, WgpuError, WgpuSetup};
use eframe::wgpu::{self, Backends, DeviceType};

/// Stencil bits of the window's render pass when an attempt has a stencil buffer (see
/// `NativeOptions::stencil_buffer`).
pub(crate) const STENCIL_BITS: u8 = 8;

/// How long [`check`] waits for its read-back. A slower answer counts as a pass: a busy GPU is no
/// reason to fall back.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// The width of [`check`]'s target: one row of RGBA8 pixels is then exactly the row alignment a
/// copy to a buffer needs.
const CHECK_WIDTH: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT / 4;

/// The colour [`check`] clears to, as it reads back: a new texture starts as zeros.
const CHECK_COLOR: [u8; 4] = [255, 0, 255, 255];

type DynError = Box<dyn std::error::Error + Send + Sync>;

/// Builds the app once an attempt's window draws.
pub(crate) type Creator<'a> = Box<dyn FnOnce(&eframe::CreationContext<'_>, &Started) -> Result<Box<dyn eframe::App + 'a>, DynError> + 'a>;

/// The backends by name, for the log and the status bar.
const NAMES: [(Backends, &str); 4] =
    [(Backends::DX12, "DirectX 12"), (Backends::METAL, "Metal"), (Backends::VULKAN, "Vulkan"), (Backends::GL, "OpenGL")];

/// One way to start the window's graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Attempt {
    /// The backends wgpu chooses an adapter from.
    pub(crate) backends: Backends,
    /// Only a software adapter (WARP, llvmpipe); otherwise wgpu's choice, which prefers a GPU.
    pub(crate) software: bool,
    /// The window has a stencil buffer, which clips the contents of clipped layout viewports.
    pub(crate) stencil: bool,
}

impl Attempt {
    /// The same adapter: an attempt that differs only in its stencil buffer.
    fn same_adapter(self, other: Attempt) -> bool {
        (self.backends, self.software) == (other.backends, other.software)
    }
}

impl std::fmt::Display for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let backends: Vec<&str> = NAMES.iter().filter(|n| self.backends.contains(n.0)).map(|n| n.1).collect();
        f.write_str(&if backends.is_empty() { format!("{:?}", self.backends) } else { backends.join(" or ") })?;
        if self.software {
            f.write_str(" on a software adapter")?;
        }
        f.write_str(if self.stencil { "" } else { " without a stencil buffer" })
    }
}

/// The attempts in order (see the module docs). `first`: the backends the start is configured with;
/// `requested`: they are `WGPU_BACKEND`'s, which every attempt keeps; `stencil`: `CADCRAFT_STENCIL`.
pub(crate) fn attempts(first: Backends, requested: bool, stencil: Switch) -> Vec<Attempt> {
    let mut adapters = vec![(first, false)];
    if !requested && first.contains(Backends::GL) && first != Backends::GL {
        adapters.push((Backends::GL, false));
    }
    adapters.push((first, true));
    let stencils: &[bool] = match stencil {
        Switch::On => &[true],
        Switch::Off => &[false],
        Switch::Default => &[true, false],
    };
    adapters.into_iter().flat_map(|(backends, software)| stencils.iter().map(move |&stencil| Attempt { backends, software, stencil })).collect()
}

/// What a failed attempt says about the attempts after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The adapter, the device or the surface couldn't be made, or nothing was drawn: the same
    /// adapter without a stencil buffer fails the same way.
    Adapter,
    /// Something the stencil buffer is part of failed: the same adapter without one may work.
    Stencil,
}

/// The attempt to try after the one at `at` failed with `failure`: the next one after a stencil
/// failure, else the next on another adapter.
pub(crate) fn next(attempts: &[Attempt], at: usize, failure: Failure) -> Option<usize> {
    let failed = *attempts.get(at)?;
    attempts.iter().enumerate().skip(at + 1).find(|(_, a)| failure == Failure::Stencil || !a.same_adapter(failed)).map(|(i, _)| i)
}

/// What `error` from `eframe::run_native` says about the attempt: `None` when it isn't the graphics
/// (the app's own start, the windowing system).
pub(crate) fn classify(error: &eframe::Error) -> Option<Failure> {
    match error {
        eframe::Error::Wgpu(WgpuError::ConfigureSurface(_) | WgpuError::CreateRenderer(_)) => Some(Failure::Stencil),
        eframe::Error::Wgpu(_) => Some(Failure::Adapter),
        eframe::Error::AppCreation(error) => error.downcast_ref::<CheckFailed>().map(|c| c.failure),
        _ => None,
    }
}

/// The attempt to try after the one at `at` ended with `error`: none once the app was `created`,
/// since a failure after that is no start failure (and the app can't be built twice), and none for
/// an error that isn't the graphics'.
pub(crate) fn retry(attempts: &[Attempt], at: usize, created: bool, error: &eframe::Error) -> Option<usize> {
    if created {
        return None;
    }
    next(attempts, at, classify(error)?)
}

/// [`check`] found that the window can't draw. Returned from the app creator, it ends the attempt
/// before the app exists.
#[derive(Debug)]
pub(crate) struct CheckFailed {
    failure: Failure,
    message: String,
}

impl std::fmt::Display for CheckFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CheckFailed {}

/// Clear a small target and read it back: as it is, then with a stencil buffer of `stencil`, made
/// as egui makes the window's (see the module docs). A target that doesn't come back cleared is a
/// [`Failure::Adapter`] without the stencil buffer and a [`Failure::Stencil`] with it.
pub(crate) fn check(device: &wgpu::Device, queue: &wgpu::Queue, stencil: Option<wgpu::TextureFormat>) -> Result<(), CheckFailed> {
    passes(stencil, |format| clear_and_read(device, queue, format))
}

/// [`check`]'s passes, each made by `pass` with or without the stencil buffer: what failed names
/// the [`Failure`], and a device that didn't answer the first pass isn't waited for a second time.
fn passes(
    stencil: Option<wgpu::TextureFormat>,
    mut pass: impl FnMut(Option<wgpu::TextureFormat>) -> Result<bool, String>,
) -> Result<(), CheckFailed> {
    let failed = |failure: Failure| move |message: String| CheckFailed { failure, message };
    let answered = pass(None).map_err(failed(Failure::Adapter))?;
    match stencil {
        Some(format) if answered => pass(Some(format)).map(|_| ()).map_err(failed(Failure::Stencil)),
        _ => Ok(()),
    }
}

/// One pass of [`check`]: `Err` names what came back instead of [`CHECK_COLOR`]; `Ok(false)`: no
/// answer came, which counts as a pass.
fn clear_and_read(device: &wgpu::Device, queue: &wgpu::Queue, stencil: Option<wgpu::TextureFormat>) -> Result<bool, String> {
    let size = wgpu::Extent3d { width: CHECK_WIDTH, height: 1, depth_or_array_layers: 1 };
    let row = CHECK_WIDTH * 4;
    let submitted = pollster::block_on(egui_wgpu::winit::catch_errors(device, || {
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("startup check"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(wgpu::TextureFormat::Rgba8Unorm, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        // The usage egui gives the window's depth and stencil texture.
        let depth = stencil.map(|format| texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING));
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_view = depth.as_ref().map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("startup check"),
            size: u64::from(row),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let [r, g, b, a] = CHECK_COLOR.map(|c| f64::from(c) / 255.0);
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("startup check"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }), store: wgpu::StoreOp::Store },
                depth_slice: None,
            })],
            depth_stencil_attachment: depth_view.as_ref().zip(stencil).map(|(view, format)| wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: format.has_depth_aspect().then_some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Discard }),
            }),
            ..Default::default()
        }));
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            size,
        );
        queue.submit([encoder.finish()]);
        buffer
    }));
    let buffer = submitted.map_err(|e| format!("the device refused the check: {e}"))?;
    let (send, mapped) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = send.send(result);
    });
    match device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(CHECK_TIMEOUT) }) {
        Ok(_) => {}
        Err(wgpu::PollError::Timeout) => {
            log::warn!("graphics: the start-up check had no answer after {CHECK_TIMEOUT:?}; taken as passed");
            return Ok(false);
        }
        Err(e) => return Err(format!("waiting for the check failed: {e}")),
    }
    match mapped.try_recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(format!("the check could not be read back: {e}")),
        Err(_) => {
            log::warn!("graphics: the start-up check was not read back; taken as passed");
            return Ok(false);
        }
    }
    let pixels = buffer.slice(..).get_mapped_range().map_err(|e| format!("the check could not be read back: {e}"))?;
    read_back(&pixels).map(|()| true)
}

/// Whether the row [`check`] read back is [`CHECK_COLOR`] throughout, within what a driver's
/// rounding could change.
fn read_back(pixels: &[u8]) -> Result<(), String> {
    let row = CHECK_WIDTH as usize * CHECK_COLOR.len();
    let cleared = |p: &[u8; CHECK_COLOR.len()]| p.iter().zip(CHECK_COLOR).all(|(&p, c)| p.abs_diff(c) <= 8);
    match pixels.as_chunks::<{ CHECK_COLOR.len() }>().0.iter().find(|&p| !cleared(p)) {
        Some(p) => Err(format!("a cleared target read back {p:?}, not {CHECK_COLOR:?}")),
        None if pixels.len() == row => Ok(()),
        None => Err(format!("the check read back {} bytes, not {row}", pixels.len())),
    }
}

/// `options` for `attempt`: its backends, its adapter and its stencil buffer.
pub(crate) fn apply(options: &mut eframe::NativeOptions, attempt: Attempt) {
    options.stencil_buffer = if attempt.stencil { STENCIL_BITS } else { 0 };
    if let WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup {
        create.instance_descriptor.backends = attempt.backends;
        create.native_adapter_selector = attempt.software.then(|| Arc::new(software_adapter) as NativeAdapterSelectorMethod);
    }
}

/// The limits to ask an adapter's device for, given egui-wgpu's request and the `adapter`'s own.
///
/// egui-wgpu asks for wgpu's default limits (WebGL2's on OpenGL) with 2D textures of 8192 pixels,
/// and wgpu refuses the device when any limit asked for is beyond the adapter's: on a Raspberry
/// Pi 5, Vulkan allows 15 inter-stage shader variables where the default is 16, and OpenGL 2D
/// textures of 4096 pixels (#955). Each limit is lowered to the adapter's where the adapter's is
/// worse. The app's pipelines stay within the lower limits (the canvas shader passes two
/// inter-stage variables, `gpu.rs`), and so do its largest textures: the window's surface (egui-wgpu
/// fits it to the device's `max_texture_dimension_2d`), egui's font atlas and raster image tiles
/// (`canvas/images.rs`), which follow the device's maximum texture side.
///
/// The buffer size is the adapter's largest instead: command previews (COPY, MOVE...) of large
/// selections are tessellated by egui, whose index buffer outgrew wgpu's default 256 MiB cap, and
/// the validation error is fatal.
pub(crate) fn device_limits(requested: wgpu::Limits, adapter: &wgpu::Limits) -> wgpu::Limits {
    wgpu::Limits { max_buffer_size: adapter.max_buffer_size, ..requested.or_worse_values_from(adapter) }
}

/// A software adapter of `adapters` that can show `surface`.
fn software_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .find(|a| a.get_info().device_type == DeviceType::Cpu && surface.is_none_or(|s| a.is_surface_supported(s)))
        .cloned()
        .ok_or_else(|| "no software adapter can show the window".to_owned())
}

/// Run eframe with each attempt in turn until one starts the window, then build the app with
/// `create`. `options` are as configured (their backends are `WGPU_BACKEND`'s or the platform's),
/// `stencil` is `CADCRAFT_STENCIL`. A failed attempt is dropped with its window before any app
/// exists; an error once the app was created ends the start, as before. When every attempt failed,
/// the first one's error is returned: it is the one the start as it always was would have given.
pub(crate) fn run_native(name: &str, options: eframe::NativeOptions, stencil: Switch, create: Creator<'_>) -> eframe::Result {
    let requested = Backends::from_env().is_some();
    let configured = match &options.wgpu_options.wgpu_setup {
        WgpuSetup::CreateNew(create) => create.instance_descriptor.backends,
        WgpuSetup::Existing(_) => Backends::all(),
    };
    // Only what this build has, so no attempt asks for a backend that can't be there.
    let first = if requested { configured } else { configured & wgpu::Instance::enabled_backend_features() };
    let attempts = attempts(first, requested, stencil);
    // Later attempts reuse eframe's event loop, so the hooks a clone drops aren't needed again.
    let template = options.clone();
    let mut options = Some(options);
    let mut create = Some(create);
    let mut first_failure = None;
    let mut why = None;
    let mut at = 0;
    while let Some(&attempt) = attempts.get(at) {
        let mut attempt_options = options.take().unwrap_or_else(|| template.clone());
        apply(&mut attempt_options, attempt);
        fault::refuse_adapter(&mut attempt_options, at);
        log::info!("graphics: starting with {attempt} (attempt {} of {})", at + 1, attempts.len());
        let started = Started { attempt, index: at, why: why.clone() };
        let slot = &mut create;
        let result = eframe::run_native(
            name,
            attempt_options,
            Box::new(|cc| {
                if let Some(rs) = &cc.wgpu_render_state {
                    fault::check(started.index, started.stencil_format())?;
                    let checking = std::time::Instant::now();
                    check(&rs.device, &rs.queue, started.stencil_format())?;
                    log::info!("graphics: the start-up check passed in {:.1?}", checking.elapsed());
                }
                let create = slot.take().ok_or("the app was already created")?;
                create(cc, &started)
            }),
        );
        let Err(error) = result else { return Ok(()) };
        let Some(after) = retry(&attempts, at, create.is_none(), &error) else {
            if create.is_none() || classify(&error).is_none() {
                return Err(error);
            }
            log::error!("graphics: {attempt} failed: {error}; no other renderer is left to try");
            return Err(first_failure.unwrap_or(error));
        };
        log::warn!("graphics: {attempt} failed: {error}; trying the next renderer");
        // The first failure says why the first choice isn't drawing; the log has the others.
        why.get_or_insert_with(|| format!("{attempt} failed: {}", error.to_string().lines().next().unwrap_or_default()));
        first_failure.get_or_insert(error);
        at = after;
    }
    Err(first_failure.unwrap_or_else(|| eframe::Error::AppCreation("no renderer to start the window with".into())))
}

/// The attempt that started the window, handed to the app creator.
pub(crate) struct Started {
    attempt: Attempt,
    /// Its position in [`attempts`].
    index: usize,
    /// Why the first attempt isn't the one drawing.
    why: Option<String>,
}

impl Started {
    /// The format of the window's stencil buffer, which the canvas's pipelines must match.
    fn stencil_format(&self) -> Option<wgpu::TextureFormat> {
        egui_wgpu::depth_format_from_bits(0, if self.attempt.stencil { STENCIL_BITS } else { 0 })
    }

    /// Draw the canvas on the GPU with the window's render state `rs`, or on the CPU when its
    /// pipelines are refused. Logs which renderer draws, and says in the status bar why when it is
    /// not the first choice (unless the start already put something there).
    pub(crate) fn install(&self, app: &mut CadApp, rs: Option<&egui_wgpu::RenderState>) {
        let Some(rs) = rs else { return };
        let stencil = self.stencil_format();
        let installed = pollster::block_on(egui_wgpu::winit::catch_errors(&rs.device, || app.set_wgpu(rs, stencil)));
        let canvas_failed = match installed {
            Err(e) => Some(e.to_string()),
            Ok(()) => fault::canvas(self.index),
        };
        if canvas_failed.is_some() {
            app.canvas.gpu = None;
            app.canvas.gpu_device = None;
        }
        let info = rs.adapter.get_info();
        log::info!(
            "graphics: {} draws the window on {} ({:?}, {:?}, driver {}); the canvas draws on the {}",
            self.attempt,
            info.name.trim(),
            info.backend,
            info.device_type,
            [info.driver.trim(), info.driver_info.trim()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
            if canvas_failed.is_some() { "CPU" } else { "GPU" }
        );
        if !self.attempt.stencil {
            log::warn!("graphics: no stencil buffer: clipped layout viewports draw unclipped");
        }
        let note = match (&self.why, &canvas_failed) {
            (_, Some(error)) => {
                Some(cadcraft_ui_egui::tf!("Graphics: the drawing area draws on the CPU, because the GPU refused it: {error}", error = error))
            }
            (Some(why), None) => Some(cadcraft_ui_egui::tf!("Graphics: drawing with {renderer}, because {why}", renderer = self.attempt, why = why)),
            (None, None) => None,
        };
        if let Some(note) = note {
            log::warn!("{note}");
            if app.status.is_none() {
                app.set_status(note);
            }
        }
    }
}

/// A test switch read only by debug builds: `CADCRAFT_GRAPHICS_FAULT=<attempt>:<step>[,...]` fails
/// the attempt at that position in [`attempts`] (from 0) at `adapter` (its adapter is refused),
/// `draw` or `stencil` ([`check`]'s pass without or with the stencil buffer), or `canvas` (the
/// canvas's pipelines), so each fallback can be run on a machine whose graphics work.
mod fault {
    use super::{Arc, CheckFailed, Failure, NativeAdapterSelectorMethod, WgpuSetup, wgpu};

    #[cfg(debug_assertions)]
    fn asked(index: usize, step: &str) -> bool {
        listed(std::env::var("CADCRAFT_GRAPHICS_FAULT").ok().as_deref(), index, step)
    }

    #[cfg(not(debug_assertions))]
    fn asked(_index: usize, _step: &str) -> bool {
        false
    }

    /// Whether `value` lists `<index>:<step>`.
    #[cfg(any(debug_assertions, test))]
    pub(super) fn listed(value: Option<&str>, index: usize, step: &str) -> bool {
        value.is_some_and(|v| v.split(',').any(|f| f.trim().split_once(':') == Some((index.to_string().as_str(), step))))
    }

    pub(super) fn refuse_adapter(options: &mut eframe::NativeOptions, index: usize) {
        if asked(index, "adapter")
            && let WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
        {
            let refuse = |_: &[wgpu::Adapter], _: Option<&wgpu::Surface<'_>>| Err("refused by CADCRAFT_GRAPHICS_FAULT".to_owned());
            create.native_adapter_selector = Some(Arc::new(refuse) as NativeAdapterSelectorMethod);
        }
    }

    pub(super) fn check(index: usize, stencil: Option<wgpu::TextureFormat>) -> Result<(), CheckFailed> {
        let fail = |failure, step| CheckFailed { failure, message: format!("the {step} check failed (CADCRAFT_GRAPHICS_FAULT)") };
        if asked(index, "draw") {
            return Err(fail(Failure::Adapter, "draw"));
        }
        if stencil.is_some() && asked(index, "stencil") {
            return Err(fail(Failure::Stencil, "stencil"));
        }
        Ok(())
    }

    pub(super) fn canvas(index: usize) -> Option<String> {
        asked(index, "canvas").then(|| "refused by CADCRAFT_GRAPHICS_FAULT".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANY: Backends = Backends::VULKAN.union(Backends::GL);

    /// A short name of `attempt`, to read the order in the asserts.
    fn key(attempt: &Attempt) -> String {
        let short = [(Backends::DX12, "dx12"), (Backends::METAL, "metal"), (Backends::VULKAN, "vulkan"), (Backends::GL, "gl")];
        let mut key = short.iter().filter(|(b, _)| attempt.backends.contains(*b)).map(|(_, n)| *n).collect::<Vec<_>>().join("+");
        if attempt.software {
            key.push_str(" software");
        }
        if !attempt.stencil {
            key.push_str(" no-stencil");
        }
        key
    }

    fn keys(list: &[Attempt]) -> Vec<String> {
        list.iter().map(key).collect()
    }

    /// What egui-wgpu's device descriptor asks for (`crates/egui-wgpu/src/setup.rs` in the egui
    /// fork): wgpu's defaults, WebGL2's on OpenGL, with 2D textures of 8192 pixels.
    fn egui_request(gl: bool) -> wgpu::Limits {
        let base = if gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        wgpu::Limits { max_texture_dimension_2d: 8192, ..base }
    }

    /// Every limit wgpu would refuse in a request of `limits` from an adapter with `allowed`.
    fn refused(limits: &wgpu::Limits, allowed: &wgpu::Limits) -> Vec<&'static str> {
        let mut names = Vec::new();
        limits.check_limits_with_fail_fn(allowed, false, |name, _, _| names.push(name));
        names
    }

    /// The Raspberry Pi 5's Vulkan driver allows 15 inter-stage shader variables, one fewer than
    /// wgpu's default, which egui-wgpu asks for (#955). An adapter below the request in that limit
    /// alone is asked for 15, and for nothing else different but the buffer size.
    #[test]
    fn a_vulkan_adapter_below_the_defaults_is_asked_for_what_it_has() {
        let adapter = wgpu::Limits { max_inter_stage_shader_variables: 15, ..wgpu::Limits::default() };
        assert_eq!(refused(&egui_request(false), &adapter), ["max_inter_stage_shader_variables"], "the request as egui-wgpu makes it");
        let limits = device_limits(egui_request(false), &adapter);
        assert_eq!(refused(&limits, &adapter), Vec::<&str>::new());
        assert_eq!(limits, wgpu::Limits { max_inter_stage_shader_variables: 15, max_buffer_size: adapter.max_buffer_size, ..egui_request(false) });
    }

    /// The Pi 5's OpenGL driver: 2D textures of 4096 pixels where egui-wgpu asks for 8192.
    #[test]
    fn an_opengl_adapter_with_smaller_textures_is_asked_for_its_size() {
        let adapter = wgpu::Limits { max_texture_dimension_2d: 4096, max_buffer_size: 1 << 30, ..wgpu::Limits::downlevel_webgl2_defaults() };
        assert_eq!(refused(&egui_request(true), &adapter), ["max_texture_dimension_2d"], "the request as egui-wgpu makes it");
        let limits = device_limits(egui_request(true), &adapter);
        assert_eq!(refused(&limits, &adapter), Vec::<&str>::new());
        assert_eq!(limits, wgpu::Limits { max_texture_dimension_2d: 4096, max_buffer_size: 1 << 30, ..egui_request(true) });
    }

    /// An adapter better than the request in every limit, such as a desktop GPU's, is asked for the
    /// request unchanged (not for its own better values), except for its largest buffer.
    #[test]
    fn a_better_adapter_is_asked_for_the_request_and_its_largest_buffer() {
        let adapter = wgpu::Limits::default().or_better_values_from(&wgpu::Limits {
            max_texture_dimension_2d: 16384,
            max_inter_stage_shader_variables: 28,
            max_bind_groups: 8,
            min_uniform_buffer_offset_alignment: 64,
            min_storage_buffer_offset_alignment: 32,
            max_buffer_size: 4 << 30,
            ..wgpu::Limits::default()
        });
        for gl in [false, true] {
            assert_eq!(device_limits(egui_request(gl), &adapter), wgpu::Limits { max_buffer_size: 4 << 30, ..egui_request(gl) }, "gl: {gl}");
        }
    }

    /// The buffer size follows the adapter both ways: above wgpu's default 256 MiB for large
    /// command previews, and below it where the adapter has less, so the request is still accepted.
    #[test]
    fn the_buffer_size_is_the_adapters() {
        let request = egui_request(false);
        for size in [request.max_buffer_size * 8, request.max_buffer_size / 2] {
            let adapter = wgpu::Limits { max_buffer_size: size, ..wgpu::Limits::default() };
            let limits = device_limits(request.clone(), &adapter);
            assert_eq!(limits.max_buffer_size, size);
            assert_eq!(refused(&limits, &adapter), Vec::<&str>::new(), "{size}");
        }
    }

    /// The first attempt is the start as it always was; OpenGL alone comes only where it was one of
    /// several, then the same backends on a software adapter, each with and then without a stencil
    /// buffer. `WGPU_BACKEND` keeps its backends on every attempt, and `CADCRAFT_STENCIL` its choice.
    #[test]
    fn the_attempts_begin_with_the_start_as_it_was_and_keep_explicit_choices() {
        let linux = attempts(ANY, false, Switch::Default);
        assert_eq!(keys(&linux), ["vulkan+gl", "vulkan+gl no-stencil", "gl", "gl no-stencil", "vulkan+gl software", "vulkan+gl software no-stencil"]);
        // Windows: DirectX 12 alone (graphics.rs), so the fallback never creates OpenGL there.
        let windows = attempts(Backends::DX12, false, Switch::Default);
        assert_eq!(keys(&windows), ["dx12", "dx12 no-stencil", "dx12 software", "dx12 software no-stencil"]);
        // WGPU_BACKEND=vulkan,gl: no attempt leaves its backends.
        assert!(attempts(ANY, true, Switch::Default).iter().all(|a| a.backends == ANY));
        assert_eq!(attempts(Backends::GL, false, Switch::Default).len(), 4, "OpenGL alone is already the first");
        // CADCRAFT_STENCIL: off is never on, on is never dropped.
        assert!(attempts(ANY, false, Switch::Off).iter().all(|a| !a.stencil));
        assert!(attempts(ANY, false, Switch::On).iter().all(|a| a.stencil));
        assert_eq!(attempts(ANY, false, Switch::On).len() * 2, linux.len());
    }

    /// A stencil failure tries the same adapter without the stencil buffer; any other failure skips
    /// that twin and tries the next adapter; past the last there is nothing.
    #[test]
    fn a_failure_picks_the_next_attempt_by_what_failed() {
        let list = attempts(ANY, false, Switch::Default);
        let at = |k: &str| list.iter().position(|a| key(a) == k).unwrap();
        let next_key = |from: &str, failure| next(&list, at(from), failure).map(|i| key(&list[i]));
        assert_eq!(next_key("vulkan+gl", Failure::Stencil).as_deref(), Some("vulkan+gl no-stencil"));
        assert_eq!(next_key("vulkan+gl", Failure::Adapter).as_deref(), Some("gl"));
        assert_eq!(next_key("vulkan+gl no-stencil", Failure::Adapter).as_deref(), Some("gl"));
        assert_eq!(next_key("gl no-stencil", Failure::Stencil).as_deref(), Some("vulkan+gl software"));
        assert_eq!(next_key("vulkan+gl software", Failure::Adapter), None);
        assert_eq!(next_key("vulkan+gl software no-stencil", Failure::Stencil), None);
        assert_eq!(next(&list, list.len(), Failure::Stencil), None);
        // CADCRAFT_STENCIL=1: a stencil failure has no twin to fall back to, so the next adapter.
        let on = attempts(Backends::DX12, false, Switch::On);
        assert_eq!(next(&on, 0, Failure::Stencil), Some(1));
        assert!(on[1].software);
    }

    /// Errors before the app exists are graphics failures; which kind decides the next attempt. The
    /// app's own errors and the windowing system's are not, so they end the start as before.
    #[test]
    fn start_errors_are_sorted_by_what_failed() {
        let no_adapter = eframe::Error::Wgpu(WgpuError::CustomNativeAdapterSelectionError("none".into()));
        assert_eq!(classify(&no_adapter), Some(Failure::Adapter));
        assert_eq!(classify(&eframe::Error::Wgpu(WgpuError::NoSurfaceFormatsAvailable)), Some(Failure::Adapter));
        let refused = || wgpu::Error::Validation { source: Box::new(std::fmt::Error), description: "refused".into() };
        assert_eq!(classify(&eframe::Error::Wgpu(WgpuError::ConfigureSurface(refused()))), Some(Failure::Stencil));
        assert_eq!(classify(&eframe::Error::Wgpu(WgpuError::CreateRenderer(refused()))), Some(Failure::Stencil));
        for failure in [Failure::Adapter, Failure::Stencil] {
            let failed = eframe::Error::AppCreation(Box::new(CheckFailed { failure, message: "black".into() }));
            assert_eq!(classify(&failed), Some(failure));
        }
        assert_eq!(classify(&eframe::Error::AppCreation("the app's own start".into())), None);
    }

    /// Only a graphics failure before the app exists is retried: once the app was created an error
    /// ends the start (the app can't be built twice), as does an error that isn't the graphics'.
    #[test]
    fn only_a_start_failure_before_the_app_exists_is_retried() {
        let list = attempts(Backends::DX12, false, Switch::Default);
        let gpu = eframe::Error::Wgpu(WgpuError::NoSurfaceFormatsAvailable);
        assert_eq!(retry(&list, 0, false, &gpu), Some(2));
        assert_eq!(retry(&list, 0, true, &gpu), None);
        let black = eframe::Error::AppCreation(Box::new(CheckFailed { failure: Failure::Stencil, message: "black".into() }));
        assert_eq!(retry(&list, 0, false, &black), Some(1));
        assert_eq!(retry(&list, 0, false, &eframe::Error::AppCreation("the app's own start".into())), None);
    }

    /// Each attempt takes its backends, its adapter and its stencil buffer.
    #[test]
    fn an_attempt_sets_its_backends_adapter_and_stencil_buffer() {
        let mut options = eframe::NativeOptions::default();
        for attempt in attempts(Backends::VULKAN | Backends::GL, false, Switch::Default) {
            apply(&mut options, attempt);
            let WgpuSetup::CreateNew(create) = &options.wgpu_options.wgpu_setup else { panic!("eframe creates its own wgpu setup") };
            assert_eq!(create.instance_descriptor.backends, attempt.backends);
            assert_eq!(create.native_adapter_selector.is_some(), attempt.software, "{attempt}");
            assert_eq!(options.stencil_buffer > 0, attempt.stencil, "{attempt}");
        }
    }

    /// The read-back is answered and passes on a working device, with and without a stencil
    /// buffer. The device is made as the app makes it: on Windows DirectX 12 alone with FXC
    /// (graphics.rs; an AMD driver crashes when OpenGL is created there, #31), and egui's limits for
    /// the adapter.
    #[test]
    fn the_check_passes_on_a_device_that_draws() {
        let mut options = eframe::NativeOptions::default();
        crate::graphics::configure(&mut options, if cfg!(windows) { None } else { Some(Backends::all()) }, None);
        let WgpuSetup::CreateNew(mut create) = options.wgpu_options.wgpu_setup else { panic!("eframe creates its own wgpu setup") };
        create.instance_descriptor.backends.remove(Backends::BROWSER_WEBGPU);
        let setup = WgpuSetup::CreateNew(create);
        let instance = pollster::block_on(setup.new_instance());
        let config = egui_wgpu::WgpuConfiguration { wgpu_setup: setup, ..Default::default() };
        let Ok(rs) = pollster::block_on(egui_wgpu::RenderState::create(&config, &instance, None, Default::default())) else {
            eprintln!("no graphics adapter here: the device check is left to machines with one");
            return;
        };
        let info = rs.adapter.get_info();
        for stencil in [None, Some(wgpu::TextureFormat::Stencil8)] {
            // `check` takes no answer as a pass; a working device must answer, or every start on it
            // would wait for the timeout.
            let started = std::time::Instant::now();
            let read = clear_and_read(&rs.device, &rs.queue, stencil);
            let elapsed = started.elapsed();
            assert_eq!(read, Ok(true), "{stencil:?} on {} ({:?}, {:?}) after {elapsed:?}", info.name, info.backend, info.device_type);
        }
    }

    /// The read-back passes only when every pixel came back cleared: a target the clear never
    /// reached still holds the zeros a texture starts as.
    #[test]
    fn the_check_fails_a_target_the_clear_did_not_reach() {
        let row = |pixel: [u8; 4]| pixel.repeat(CHECK_WIDTH as usize);
        assert!(read_back(&row(CHECK_COLOR)).is_ok());
        assert!(read_back(&row([250, 6, 251, 255])).is_ok(), "a driver's rounding");
        assert!(read_back(&row([0, 0, 0, 0])).is_err(), "never cleared");
        assert!(read_back(&row([255, 0, 255, 0])).is_err(), "another alpha");
        let mut one_off = row(CHECK_COLOR);
        one_off[CHECK_COLOR.len() * 7 + 1] = 200;
        assert!(read_back(&one_off).is_err(), "one pixel the clear missed");
        assert!(read_back(&row(CHECK_COLOR)[..8]).is_err(), "a short read");
        assert!(read_back(&[]).is_err());
    }

    /// A target that didn't come back cleared blames the adapter without the stencil buffer and the
    /// stencil buffer with it; no answer is a pass, and isn't waited for twice.
    #[test]
    fn a_failed_pass_names_what_failed() {
        let stencil = Some(wgpu::TextureFormat::Stencil8);
        let failure = |black_with: Option<bool>| {
            passes(stencil, |format| if black_with.is_none_or(|with| with == format.is_some()) { Err("black".into()) } else { Ok(true) })
                .map_err(|e| e.failure)
        };
        assert_eq!(failure(Some(false)), Err(Failure::Adapter), "black without the stencil buffer");
        assert_eq!(failure(None), Err(Failure::Adapter), "black either way");
        assert_eq!(failure(Some(true)), Err(Failure::Stencil), "black only with it");
        let mut asked = Vec::new();
        let unanswered = passes(stencil, |format| {
            asked.push(format);
            Ok(false)
        });
        assert!(unanswered.is_ok());
        assert_eq!(asked, [None], "no second wait after no answer");
        let mut asked = Vec::new();
        let answered = passes(stencil, |format| {
            asked.push(format);
            Ok(true)
        });
        assert!(answered.is_ok());
        assert_eq!(asked, [None, stencil], "both passes when the first answered");
    }

    /// The test switch names attempts by position and step, and nothing else trips it.
    #[test]
    fn the_fault_switch_names_one_step_of_one_attempt() {
        assert!(fault::listed(Some("0:stencil"), 0, "stencil"));
        assert!(fault::listed(Some(" 2:adapter , 0:draw"), 0, "draw"));
        assert!(!fault::listed(Some("0:stencil"), 1, "stencil"));
        assert!(!fault::listed(Some("10:draw"), 1, "draw"));
        assert!(!fault::listed(Some("0:stencils"), 0, "stencil"));
        assert!(!fault::listed(None, 0, "draw"));
    }

    /// The log and the status bar tell the attempts apart.
    #[test]
    fn an_attempt_names_what_it_tries() {
        let list = attempts(ANY, false, Switch::Default);
        let names: std::collections::BTreeSet<String> = list.iter().map(ToString::to_string).collect();
        assert_eq!(names.len(), list.len());
    }
}
