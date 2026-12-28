//! `cadcraft-cli`: headless CADCraft. The subcommands and their options are the clap types in
//! `args.rs`; `cadcraft-cli --help` lists them.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::ffi::OsString;
use std::io::Write;

use cadcraft_engine::Session;
use serde_json::json;

mod args;
mod commands;
mod convert;
mod error;
mod info;
mod mcp;
mod output;
mod perf;
mod roundtrip;
mod run;
mod sample;
mod template;

#[cfg(test)]
use args::Framing;
use args::{Command, parse};
use clap::CommandFactory;
use commands::commands;
use convert::convert;
use error::{CliError, Result};
use info::info;
use mcp::mcp;
use output::Streams;
#[cfg(test)]
use output::{export_window, model_views, write_atomic};
use perf::perf;
use roundtrip::roundtrip;
use run::run_cmds;
#[cfg(test)]
use run::{fill_last, returned_handle};
use sample::sample;

fn install_io() {
    cadcraft_engine::cmd::file::set_io(cadcraft_engine::cmd::file::IoHooks {
        read: |b, name| cadcraft_io::read(b, name).map_err(|e| e.to_string()),
        write: |d, name| cadcraft_io::write(d, name).map_err(|e| e.to_string()),
        plot: Some(|d, space, opts| cadcraft_io::plotter::plot(d, space, opts).map_err(|e| e.to_string())),
    });
    // The same writers, with what an image draws short of the drawing (dashed lines past the
    // dash limit), so EXPORT, SAVEAS and PLOT can say so.
    cadcraft_engine::cmd::file::set_noted_io(cadcraft_engine::cmd::file::NotedIo {
        write: |d, name, options| {
            let background = match options.background {
                cadcraft_engine::cmd::file::ImageBackground::Transparent => cadcraft_io::svg::SvgBackground::Transparent,
                cadcraft_engine::cmd::file::ImageBackground::White => cadcraft_io::svg::SvgBackground::White,
            };
            cadcraft_io::write_framed_noted_with_svg(d, name, None, cadcraft_io::svg::SvgOptions { background, true_size: options.true_size })
                .map_err(|e| e.to_string())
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
    cadcraft_engine::cmd::file::set_dxf_compat_lost(cadcraft_io::dxf_compat_lost);
    cadcraft_engine::cmd::file::set_dwg_notes(cadcraft_io::dwg_notes);
}

/// `path` as text, for the engine and io calls that take a file name as a string.
fn unicode(path: &std::path::Path) -> Result<&str> {
    path.to_str().ok_or_else(|| error::CliError::NotUnicode(path.to_path_buf()))
}

fn open(s: &mut Session, path: &std::path::Path) -> Result {
    s.execute("open", &json!({ "path": unicode(path)? }))?;
    Ok(())
}

/// The command line's clap definition, for generating shell completions and man pages.
pub fn command() -> clap::Command {
    args::Cli::command()
}

/// Run the CLI on its arguments (without the program name). Returns the process exit code (0 ok,
/// 1 failure, 2 usage). clap reads the arguments as they are: a value that is not valid Unicode
/// is a usage error, never a panic as with `std::env::args()`.
///
/// Reading or writing DWG needs a conversion worker, which this function does not set up: the
/// binary calls `cadcraft_io::dwg_worker::use_own_worker()` first. A caller that converts only its
/// own, trusted files can call `cadcraft_io::dwg_worker::allow_in_process()` instead. With
/// neither, a DWG file gets "no worker is configured" and exit code 1.
pub fn run<I, T>(args: I, out: &mut dyn Write, err: &mut dyn Write) -> i32
where
    I: IntoIterator<Item = T>,
    T: Into<OsString>,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    // Help and `--version` (`help`, `-h`, `<subcommand> --help`, `-V`) come back as errors too,
    // for `out`, exit 0: the subcommand never runs.
    let cli = match parse(&args) {
        Ok(cli) => cli,
        Err(e) => {
            let to: &mut dyn Write = if e.use_stderr() { err } else { out };
            return match write!(to, "{}", e.render()).and_then(|()| to.flush()) {
                Err(w) if w.kind() != std::io::ErrorKind::BrokenPipe => {
                    let _ = writeln!(err, "error: can't write the output: {w}");
                    1
                }
                _ => e.exit_code(),
            };
        }
    };
    // The engine's hooks are set-once, so installing them on every call is harmless.
    install_io();
    match &cli.command {
        Command::Convert(a) => a.settings.apply(),
        Command::Run(a) => a.settings.apply(),
        Command::Mcp(a) => a.settings.apply(),
        Command::Sample(a) => a.settings.apply(),
        Command::Info(_) | Command::Commands(_) | Command::Perf(_) | Command::Roundtrip(_) => {}
    }
    let mut io = Streams::new(out, err);
    let result = match &cli.command {
        Command::Info(a) => info(a, &mut io),
        Command::Convert(a) => convert(a, &mut io),
        Command::Run(a) => run_cmds(a, &mut io),
        Command::Commands(a) => commands(a, &mut io),
        Command::Mcp(a) => mcp(a),
        Command::Perf(a) => perf(a.target.as_ref(), &mut io),
        Command::Sample(a) => sample(a, &mut io),
        Command::Roundtrip(a) => roundtrip(a, &mut io),
    };
    let mut code = 0;
    if let Err(e) = result {
        let usage = matches!(&e, CliError::Usage(_));
        io.errln(format_args!("error: {e}"));
        code = if usage { 2 } else { 1 };
    }
    io.finish();
    if io.stdout_failed() { 1 } else { code }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadcraft_engine::doc::Space;
    use cadcraft_engine::geom::{Bounds2, Vec2};

    fn scratch_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cadcraft-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    struct FailingWriter(std::io::ErrorKind);

    impl Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(self.0.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_write_of_help_exits_1_unless_the_pipe_is_closed() {
        let mut err = Vec::new();
        assert_eq!(run(["--help"], &mut FailingWriter(std::io::ErrorKind::StorageFull), &mut err), 1);
        assert!(String::from_utf8_lossy(&err).starts_with("error: "));
        assert_eq!(run(["--help"], &mut FailingWriter(std::io::ErrorKind::BrokenPipe), &mut Vec::new()), 0);
    }

    struct FailingFlush(std::io::ErrorKind);

    impl Write for FailingFlush {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(self.0.into())
        }
    }

    #[test]
    fn a_failed_flush_of_help_exits_1_unless_the_pipe_is_closed() {
        let mut err = Vec::new();
        assert_eq!(run(["--help"], &mut FailingFlush(std::io::ErrorKind::StorageFull), &mut err), 1);
        assert!(String::from_utf8_lossy(&err).starts_with("error: "));
        assert_eq!(run(["--help"], &mut FailingFlush(std::io::ErrorKind::BrokenPipe), &mut Vec::new()), 0);
    }

    #[test]
    fn write_atomic_replaces_file_and_leaves_no_staging_files() {
        let dir = scratch_dir("replace");
        let out = dir.join("a.dxf");
        write_atomic(&out, b"old").expect("create");
        write_atomic(&out, b"new").expect("overwrite");
        assert_eq!(std::fs::read(&out).expect("read"), b"new");
        assert_eq!(std::fs::read_dir(&dir).expect("list").count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_atomic_failure_keeps_destination_and_cleans_up() {
        let dir = scratch_dir("fail");
        let out = dir.join("target");
        std::fs::create_dir(&out).expect("dir as destination");
        std::fs::write(out.join("keep"), b"x").expect("seed");
        assert!(write_atomic(&out, b"new").is_err());
        assert_eq!(std::fs::read(out.join("keep")).expect("kept"), b"x");
        assert_eq!(std::fs::read_dir(&dir).expect("list").count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn b(x0: f64, y0: f64, x1: f64, y1: f64) -> Bounds2 {
        Bounds2::new(Vec2::new(x0, y0), Vec2::new(x1, y1))
    }

    fn sample_session() -> Session {
        let mut s = Session::empty();
        s.open_drawing(cadcraft_engine::sample::default_sample(), "Bracket", None);
        s
    }

    fn view_box(svg: &str) -> String {
        let i = svg.find("viewBox=\"").map(|i| i + 9).unwrap_or(0);
        svg[i..].split('"').next().unwrap_or("").to_string()
    }

    fn assert_near(a: Bounds2, e: Bounds2) {
        let d = (a.min - e.min).len().max((a.max - e.max).len());
        assert!(d < 1e-9, "{a:?} != {e:?}");
    }

    #[test]
    fn last_placeholder_takes_the_previous_handle() {
        let mut s = sample_session();
        let r = s.execute("line", &json!({"points": [[0, 0], [10, 0]]})).unwrap();
        let h = returned_handle(&s, &r).expect("LINE returns its handle");
        assert_eq!(fill_last(&json!({"handle": "{last}"}), Some(h)).unwrap(), json!({"handle": h.hex()}));
        // Nested, as in a selection list.
        assert_eq!(fill_last(&json!({"handles": ["{last}", "1"]}), Some(h)).unwrap(), json!({"handles": [h.hex(), "1"]}));
        // Only the exact token: a name or a sentence that merely contains it stays as written.
        for p in [json!("last"), json!("{last} "), json!({"name": "last"})] {
            assert_eq!(fill_last(&p, Some(h)).unwrap(), p);
        }
        // Nothing returned yet: an error, not a token passed to the command as a bad handle.
        assert!(fill_last(&json!({"handle": "{last}"}), None).unwrap_err().to_string().contains("{last}"));
    }

    /// Handles are read from a result by looking the strings up in the drawing: counts and names
    /// are not mistaken for handles, and `mview`'s `viewports` works like `handle`/`handles`.
    #[test]
    fn returned_handle_reads_only_real_handles() {
        let mut s = Session::empty();
        s.new_drawing(false);
        s.execute("layout.set", &json!({"name": "Layout1"})).unwrap();
        let r = s.execute("mview", &json!({"p1": [20, 20], "p2": [200, 150]})).unwrap();
        let h = returned_handle(&s, &r).expect("mview returns its viewport handle");
        assert!(r["viewports"].as_array().is_some_and(|a| a.iter().any(|v| v.as_str() == Some(h.hex().as_str()))), "{r}");
        assert_eq!(returned_handle(&s, &json!({"changed": 3, "name": "A1"})), None);
        // The most recent of several.
        let a = s.execute("line", &json!({"points": [[0, 0], [1, 0]]})).unwrap();
        let b = s.execute("line", &json!({"points": [[0, 0], [2, 0]]})).unwrap();
        let (ha, hb) = (returned_handle(&s, &a).unwrap(), returned_handle(&s, &b).unwrap());
        assert_eq!(returned_handle(&s, &json!({"handles": [ha.hex(), hb.hex()]})), Some(hb));
    }

    /// The references a sync reports as conflicts are a diagnosis, not what the command returned to
    /// act on: `{last}` stays with the handle before it (#4403).
    #[test]
    fn attribute_conflicts_are_not_returned_handles() {
        let mut s = Session::empty();
        s.new_drawing(false);
        let def = s.execute("attdef", &json!({"tag": "A", "default": "a", "at": [0, 0], "height": 1.0})).unwrap();
        let def = returned_handle(&s, &def).expect("ATTDEF returns its handle");
        s.execute("block", &json!({"name": "B", "base": [0, 0], "handles": [def.hex()], "keep": "delete"})).unwrap();
        let r = s.execute("insert", &json!({"name": "B", "at": [0, 0], "attribs": {"A": "one"}})).unwrap();
        let h = returned_handle(&s, &r).expect("INSERT returns its handle");
        s.doc_mut()
            .unwrap()
            .modify_entity(h, |e| {
                let cadcraft_engine::doc::EntityKind::Insert(i) = &mut e.kind else { panic!("not an insert") };
                let mut a = i.attribs[0].clone();
                a.text.value = "other".into();
                i.attribs.push(a);
            })
            .unwrap();
        for (id, p) in [
            ("attsync", json!({"name": "B", "check": true})),
            ("battman", json!({"name": "B", "action": "sync", "check": true})),
            ("attsync", json!({"name": "B"})),
        ] {
            let r = s.execute(id, &p).unwrap();
            assert!(r["conflicts"].to_string().contains(&h.hex()), "{id} names the reference: {r}");
            assert_eq!(returned_handle(&s, &r), None, "{id}: {r}");
        }
    }

    #[test]
    fn default_framing_is_extents() {
        // convert: nothing ran, always the extents.
        let s = sample_session();
        assert_eq!(export_window(&s, Framing::Auto, None).unwrap(), None);
        // run: commands that leave the view alone keep the extents framing.
        let mut s = sample_session();
        let before = model_views(&s);
        s.script("LINE 0,0 10,10\n\n").unwrap();
        assert_eq!(export_window(&s, Framing::Auto, Some(&before)).unwrap(), None);
        // A fresh drawing too.
        let mut s = Session::empty();
        s.new_drawing(false);
        let before = model_views(&s);
        s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
        assert_eq!(export_window(&s, Framing::Auto, Some(&before)).unwrap(), None);
    }

    #[test]
    fn zoom_window_frames_export() {
        let mut s = sample_session();
        let before = model_views(&s);
        s.execute("zoom", &json!({"mode": "window", "p1": [0, 0], "p2": [30, 20]})).unwrap();
        let w = export_window(&s, Framing::Auto, Some(&before)).unwrap().unwrap();
        // The CLI viewport is 3:2, so a 3:2 window is shown exactly.
        assert_near(w, b(0.0, 0.0, 30.0, 20.0));
        assert_eq!(export_window(&s, Framing::Current, Some(&before)).unwrap(), Some(w));
        // --view extents and --window override the zoom.
        assert_eq!(export_window(&s, Framing::Extents, Some(&before)).unwrap(), None);
        let explicit = b(1.0, 1.0, 2.0, 2.0);
        assert_eq!(export_window(&s, Framing::Window(explicit), Some(&before)).unwrap(), Some(explicit));
        // A taller window keeps its height; the 3:2 image adds room left and right.
        s.execute("zoom", &json!({"mode": "center", "center": [5, 5], "height": 4})).unwrap();
        assert_near(export_window(&s, Framing::Auto, Some(&before)).unwrap().unwrap(), b(2.0, 3.0, 8.0, 7.0));
    }

    #[test]
    fn zoom_object_frames_the_selection() {
        let mut s = sample_session();
        let before = model_views(&s);
        // The smallest entity with an area, selected then framed with ZOOM Object.
        let d = s.doc().unwrap();
        let bounds = |e: &cadcraft_engine::doc::Entity| cadcraft_engine::doc::entity_bounds(d, e, 0);
        let e = d
            .model
            .iter()
            .filter(|e| bounds(e).width() > 0.0 && bounds(e).height() > 0.0)
            .min_by(|a, b| bounds(a).width().total_cmp(&bounds(b).width()))
            .unwrap();
        let (h, eb, ext) = (e.handle, bounds(e), d.extents(&Space::Model));
        s.set_selection(vec![h]);
        s.execute("zoom", &json!({"mode": "object"})).unwrap();
        let w = export_window(&s, Framing::Auto, Some(&before)).unwrap().unwrap();
        assert!(w.contains(eb.min) && w.contains(eb.max));
        assert!(w.width() < ext.width() && w.height() < ext.height(), "{w:?} vs extents {ext:?}");
    }

    #[test]
    fn run_export_honours_zoom() {
        let dir = std::env::temp_dir().join(format!("cadcraft-cli-165-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let run_svg = |extra: &[&str], out: &str| -> String {
            let mut args: Vec<String> = ["run", "--sample"].iter().chain(extra).map(|a| a.to_string()).collect();
            args.extend(["--export".to_string(), path(out)]);
            assert_eq!(run(args, &mut Vec::new(), &mut Vec::new()), 0);
            std::fs::read_to_string(path(out)).unwrap()
        };
        let base = run_svg(&[], "base.svg");
        let zoomed = run_svg(&["--cmd", r#"zoom {"mode":"window","p1":[0,0],"p2":[30,20]}"#], "zoom.svg");
        let window = run_svg(&["--window", "0,0,30,20"], "window.svg");
        let forced = run_svg(&["--cmd", r#"zoom {"mode":"window","p1":[0,0],"p2":[30,20]}"#, "--view", "extents"], "forced.svg");
        assert_ne!(view_box(&zoomed), view_box(&base));
        assert_eq!(view_box(&zoomed), "0 0 30.000000 20.000000");
        assert_eq!(zoomed, window);
        assert_eq!(forced, base);
        // Hostile --window: a usage error, nothing written.
        let mut err = Vec::new();
        assert_eq!(run(["run", "--sample", "--window", "0,0,NaN,1", "--export", &path("bad.png")], &mut Vec::new(), &mut err), 2);
        assert!(String::from_utf8_lossy(&err).contains("--window"));
        assert!(!dir.join("bad.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    const QUAD_OBJ: &str = "g part\nv 0 0 0\nv 40 0 0\nv 40 0 30\nv 0 0 30\nv 0 25 0\nf 1 2 3 4\nf 1 2 5\n";

    #[test]
    fn export_writes_meshes_and_3d_images() {
        let dir = std::env::temp_dir().join(format!("cadcraft-cli-3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        std::fs::write(dir.join("in.obj"), QUAD_OBJ).unwrap();
        let go = |extra: &[&str], out: &str| -> i32 {
            let mut args: Vec<String> = ["run", &path("in.obj")].iter().chain(extra).map(|a| a.to_string()).collect();
            args.extend(["--export".to_string(), path(out)]);
            run(args, &mut Vec::new(), &mut Vec::new())
        };
        assert_eq!(go(&[], "out.obj"), 0);
        assert_eq!(go(&[], "out.stl"), 0);
        assert!(std::fs::read_to_string(dir.join("out.obj")).unwrap().contains("\nv "));
        assert!(std::fs::read_to_string(dir.join("out.stl")).unwrap().contains("facet"));
        // The plan view, a 3D png and a 3D svg; a preset and angles; `plan` undoes --view3d.
        assert_eq!(go(&[], "plan.png"), 0);
        assert_eq!(go(&["--view3d", "swiso"], "iso.png"), 0);
        assert_eq!(go(&["--view3d", "30,20"], "angles.svg"), 0);
        assert_eq!(go(&["--view3d", "swiso", "--cmd", "plan"], "back.png"), 0);
        let (plan, iso, back) =
            (std::fs::read(dir.join("plan.png")).unwrap(), std::fs::read(dir.join("iso.png")).unwrap(), std::fs::read(dir.join("back.png")).unwrap());
        assert_eq!(&iso[1..4], b"PNG");
        assert_ne!(plan, iso);
        assert_eq!(plan, back);
        assert!(std::fs::read_to_string(dir.join("angles.svg")).unwrap().contains("<svg"));
        // Orbit from a step also draws in 3D.
        assert_eq!(go(&["--cmd", "3dorbit"], "orbit.png"), 0);
        assert_ne!(std::fs::read(dir.join("orbit.png")).unwrap(), plan);
        // Hostile --view3d values are refused and write nothing.
        for bad in ["NaN,10", "10,100", "sideways", "1,2,3", ""] {
            let mut err = Vec::new();
            let code = run(["run", &path("in.obj"), "--view3d", bad, "--export", &path("bad.png")], &mut Vec::new(), &mut err);
            assert_ne!(code, 0, "{bad}");
        }
        assert!(!dir.join("bad.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn svg_background_flag_keeps_white_by_default_and_omits_the_rect_when_transparent() {
        const RECT: &str = r#"width="100%" height="100%" fill="white""#;
        let dir = std::env::temp_dir().join(format!("cadcraft-cli-svg-bg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().to_string();
        let run_svg = |args: &[&str], out: &str| -> String {
            let mut a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
            a.extend(["--export".to_string(), path(out)]);
            assert_eq!(run(a, &mut Vec::new(), &mut Vec::new()), 0);
            std::fs::read_to_string(path(out)).unwrap()
        };
        let default = run_svg(&["run", "--sample"], "default.svg");
        assert!(default.contains(RECT), "default SVG keeps the white page rectangle");
        let transparent = run_svg(&["run", "--sample", "--background", "transparent"], "clear.svg");
        assert!(!transparent.contains(RECT), "transparent SVG omits the white page rectangle");
        assert!(transparent.contains("<polyline"), "the drawing is still exported");
        // The engine EXPORT command takes the same option through the app's IO hooks.
        let via_cmd = path("via-cmd.svg");
        let cmd = format!(r#"export {{"path":"{}","background":"transparent"}}"#, via_cmd.replace('\\', "/"));
        assert_eq!(run(["run", "--sample", "--cmd", &cmd], &mut Vec::new(), &mut Vec::new()), 0);
        let svg = std::fs::read_to_string(path("via-cmd.svg")).unwrap();
        assert!(!svg.contains(RECT), "engine EXPORT background reaches the SVG writer");
        // convert accepts the same option and rejects it for a non-SVG output before writing.
        let mut err = Vec::new();
        assert_eq!(run(["convert", "in.dxf", &path("bad.png"), "--background", "transparent"], &mut Vec::new(), &mut err), 2);
        assert!(String::from_utf8_lossy(&err).contains("--background"));
        assert!(!dir.join("bad.png").exists());
        // An unknown background value is a clap usage error (exit 2).
        let mut err = Vec::new();
        assert_eq!(run(["run", "--sample", "--background", "foo", "--export", &path("foo.svg")], &mut Vec::new(), &mut err), 2);
        let msg = String::from_utf8_lossy(&err);
        assert!(msg.contains("--background") && msg.contains("foo"), "{msg}");
        assert!(!dir.join("foo.svg").exists());
    }

    #[test]
    fn commands_file_runs_entries_in_order_and_round_trips_more_than_sixty_entities() {
        let dir = scratch_dir("commands-file");
        let cmds = dir.join("commands.json");
        let entries: Vec<serde_json::Value> =
            (0..65).map(|i| json!({"command": "line", "params": {"points": [[f64::from(i), 0.0], [f64::from(i), 1.0]]}})).collect();
        // A UTF-8 BOM, as Windows editors often write, must not break parsing.
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(serde_json::to_string(&entries).unwrap().as_bytes());
        std::fs::write(&cmds, bytes).unwrap();
        let dxf = dir.join("many.dxf");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let args = ["run", "--commands", cmds.to_str().unwrap(), "--save", dxf.to_str().unwrap()];
        assert_eq!(run(args, &mut out, &mut err), 0, "{}", String::from_utf8_lossy(&err));
        let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
        assert_eq!(lines.len(), 65, "one JSON line per command result: {}", String::from_utf8_lossy(&err));
        let handles: Vec<cadcraft_engine::doc::Handle> = lines
            .iter()
            .map(|l| {
                let v: serde_json::Value = serde_json::from_str(l).expect("stdout must be JSON lines");
                cadcraft_engine::doc::Handle::parse_hex(v["handles"][0].as_str().expect("handle string")).expect("valid handle")
            })
            .collect();
        let doc = cadcraft_io::read(&std::fs::read(&dxf).unwrap(), "many.dxf").unwrap();
        for (i, h) in handles.iter().enumerate() {
            let e = doc.entity(*h).unwrap_or_else(|| panic!("missing handle {h:?} for entry {i}"));
            let cadcraft_engine::doc::EntityKind::Line(l) = &e.kind else {
                panic!("entry {i} ({h:?}) is not a Line: {:?}", e.kind);
            };
            let x = f64::from(i as u32);
            assert!((l.a.x - x).abs() < 1e-9 && l.a.y.abs() < 1e-9, "entry {i} start {:?} != ({x}, 0)", l.a);
            assert!((l.b.x - x).abs() < 1e-9 && (l.b.y - 1.0).abs() < 1e-9, "entry {i} end {:?} != ({x}, 1)", l.b);
        }
        let mut info = Vec::new();
        assert_eq!(run(["info", dxf.to_str().unwrap(), "--compact"], &mut info, &mut Vec::new()), 0);
        let v: serde_json::Value = serde_json::from_slice(&info).unwrap();
        assert_eq!(v["counts"]["Line"].as_u64(), Some(65), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_cannot_be_overwritten_by_save_or_export() {
        let dir = scratch_dir("commands-no-overwrite");
        let cmds = dir.join("commands.json");
        let body = br#"[{"command":"line","params":{"points":[[0,0],[1,0]]}}]"#;
        std::fs::write(&cmds, body).unwrap();
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let rel = sub.join("..").join("commands.json");
        let missing_sub = dir.join("nonexistent_sub");
        let missing_rel = missing_sub.join("..").join("commands.json");
        let alias = dir.join("alias.json");
        std::fs::hard_link(&cmds, &alias).unwrap();
        let missing_alias = missing_sub.join("..").join("alias.json");
        let cmds_s = cmds.to_str().unwrap();
        let rel_s = rel.to_str().unwrap();
        let missing_rel_s = missing_rel.to_str().unwrap();
        let alias_s = alias.to_str().unwrap();
        let missing_alias_s = missing_alias.to_str().unwrap();

        #[cfg(unix)]
        let sym = dir.join("sym.json");
        #[cfg(unix)]
        let sym_s = {
            std::os::unix::fs::symlink(&cmds, &sym).unwrap();
            sym.to_str().unwrap().to_string()
        };
        let cases: Vec<Vec<&str>> = vec![
            vec!["run", "--commands", cmds_s, "--save", cmds_s],
            vec!["run", "--commands", cmds_s, "--export", cmds_s],
            vec!["run", "--commands", cmds_s, "--save", cmds_s, "--in-place"],
            vec!["run", "--commands", cmds_s, "--export", cmds_s, "--in-place"],
            vec!["run", "--commands", cmds_s, "--save", rel_s],
            vec!["run", "--commands", cmds_s, "--export", alias_s],
            vec!["run", "--commands", cmds_s, "--save", missing_rel_s],
            vec!["run", "--commands", cmds_s, "--export", missing_rel_s],
            vec!["run", "--commands", cmds_s, "--save", missing_rel_s, "--in-place"],
            vec!["run", "--commands", cmds_s, "--export", missing_rel_s, "--in-place"],
            vec!["run", "--commands", cmds_s, "--save", missing_alias_s],
            #[cfg(unix)]
            vec!["run", "--commands", cmds_s, "--save", &sym_s],
        ];

        for args in cases {
            let mut out = Vec::new();
            let mut err = Vec::new();
            assert_eq!(run(args.clone(), &mut out, &mut err), 2, "{args:?}");
            let msg = String::from_utf8_lossy(&err);
            assert!(msg.contains("--commands"), "missing --commands in stderr for {args:?}: {msg}");
            assert!(out.is_empty(), "{args:?}");
            assert!(!missing_sub.exists(), "missing parent should not be created: {args:?}");
            assert_eq!(std::fs::read(&cmds).unwrap(), body, "{args:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_accepts_an_empty_array() {
        let dir = scratch_dir("commands-empty");
        let cmds = dir.join("empty.json");
        let dxf = dir.join("empty.dxf");
        std::fs::write(&cmds, "[]").unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(run(["run", "--commands", cmds.to_str().unwrap(), "--save", dxf.to_str().unwrap()], &mut out, &mut err), 0);
        assert!(out.is_empty(), "no command results");
        assert!(!String::from_utf8_lossy(&err).contains("error:"), "{}", String::from_utf8_lossy(&err));
        assert!(dxf.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_accepts_utf16_with_a_byte_order_mark() {
        let dir = scratch_dir("commands-utf16");
        let json = r#"[{"command":"line","params":{"points":[[0,0],[1,0]]}},{"command":"line","params":{"points":[[0,1],[1,1]]}}]"#;
        let le: Vec<u8> = [0xff, 0xfe].into_iter().chain(json.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let be: Vec<u8> = [0xfe, 0xff].into_iter().chain(json.encode_utf16().flat_map(u16::to_be_bytes)).collect();
        for (name, bytes) in [("le.json", le), ("be.json", be)] {
            let cmds = dir.join(name);
            std::fs::write(&cmds, bytes).unwrap();
            let mut out = Vec::new();
            let mut err = Vec::new();
            assert_eq!(run(["run", "--commands", cmds.to_str().unwrap()], &mut out, &mut err), 0, "{name}: {}", String::from_utf8_lossy(&err));
            assert_eq!(std::str::from_utf8(&out).unwrap().lines().count(), 2, "{name}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_reports_the_file_and_element_for_bad_json() {
        let dir = scratch_dir("commands-bad");
        let write = |name: &str, body: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let check = |p: &std::path::Path, needles: &[&str]| {
            let mut out = Vec::new();
            let mut err = Vec::new();
            assert_eq!(run(["run", "--commands", p.to_str().unwrap()], &mut out, &mut err), 2, "{needles:?}");
            let msg = String::from_utf8_lossy(&err);
            assert!(msg.contains("--commands") && msg.contains(p.file_name().unwrap().to_str().unwrap()), "missing path: {msg}");
            for n in needles {
                assert!(msg.contains(n), "missing {n:?}: {msg}");
            }
            assert!(out.is_empty());
        };
        check(&write("syntax.json", b"{"), &["invalid JSON"]);
        check(&write("not-array.json", b"{}"), &["expected a JSON array"]);
        check(&write("missing.json", br#"[{"command":"line","params":{"points":[[0,0],[1,0]]}},{"params":{}}]"#), &["[1]", "command"]);
        check(&write("params.json", br#"[{"command":"line","params":[]}]"#), &["[0]", "params", "JSON object"]);
        check(&write("entry.json", b"[42]"), &["[0]", "JSON object"]);
        check(&write("utf8.json", &[0xc3, 0x28]), &["UTF-8"]);
        check(&write("utf16-odd.json", &[0xff, 0xfe, b'[', 0, b']']), &["UTF-16"]);
        check(&write("utf16-surrogate.json", &[0xff, 0xfe, 0x00, 0xd8]), &["UTF-16"]);
        let missing = dir.join("missing-file.json");
        let missing_out = dir.join("should-not-exist-missing.dxf");
        let mut err = Vec::new();
        assert_eq!(run(["run", "--commands", missing.to_str().unwrap(), "--save", missing_out.to_str().unwrap()], &mut Vec::new(), &mut err), 1);
        let msg = String::from_utf8_lossy(&err);
        assert!(msg.contains("--commands") && msg.contains("missing-file.json"), "{msg}");
        assert!(!missing_out.exists(), "nothing is saved when the --commands file cannot be read");
        // A path that is not a regular file is the same kind of I/O failure.
        let mut err = Vec::new();
        assert_eq!(run(["run", "--commands", dir.to_str().unwrap()], &mut Vec::new(), &mut err), 1);
        assert!(String::from_utf8_lossy(&err).contains("--commands"), "{}", String::from_utf8_lossy(&err));
        // The file is validated before any drawing is opened or written.
        let saved = dir.join("should-not-exist.dxf");
        let bad = dir.join("early.json");
        std::fs::write(&bad, br#"[{"params":{}}]"#).unwrap();
        let mut err = Vec::new();
        assert_eq!(run(["run", "--commands", bad.to_str().unwrap(), "--save", saved.to_str().unwrap()], &mut Vec::new(), &mut err), 2);
        assert!(!saved.exists(), "nothing is saved when --commands fails validation");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_conflicts_with_inline_steps() {
        let dir = scratch_dir("commands-conflict");
        let cmds = dir.join("c.json");
        std::fs::write(&cmds, "[]").unwrap();
        for extra in [["--cmd", "line"], ["--script", "LINE"], ["--script-file", "a.scr"]] {
            let mut args = vec!["run", "--commands", cmds.to_str().unwrap()];
            args.extend(extra);
            let mut err = Vec::new();
            assert_eq!(run(args, &mut Vec::new(), &mut err), 2, "{extra:?}");
            let msg = String::from_utf8_lossy(&err);
            assert!(msg.contains("--commands") && msg.contains("cannot be used with"), "{msg}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_file_rejects_oversized_file_before_running() {
        let dir = scratch_dir("commands-oversize");
        let huge = dir.join("huge.json");
        let saved = dir.join("should-not-exist.dxf");
        std::fs::write(&huge, vec![b' '; template::MAX_COMMANDS_FILE_BYTES + 1]).unwrap();
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert_eq!(run(["run", "--commands", huge.to_str().unwrap(), "--save", saved.to_str().unwrap()], &mut out, &mut err), 2);
        let msg = String::from_utf8_lossy(&err);
        let limit = template::MAX_COMMANDS_FILE_BYTES.to_string();
        assert!(msg.contains("--commands") && msg.contains("huge.json") && msg.contains(&limit), "{msg}");
        assert!(out.is_empty());
        assert!(!saved.exists(), "nothing is saved when --commands exceeds the size limit");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
