# cadcraft-cli

`cadcraft-cli` is headless CADCraft: it reads, converts and exports drawings, runs scripts and
commands, prints the command catalog, sends requests to the open app and serves MCP. It follows
[RFC-0012: Command-line conventions](https://github.com/storytold/craft-contrib/pull/18).

`cadcraft-cli --help` and `cadcraft-cli help <subcommand>` (or `<subcommand> --help`) are the
reference for every subcommand, flag and value; this page doesn't repeat them. Examples are in the
[README](../README.md#drive-it-from-agents-mcp-and-the-cli), MCP setup in [mcp.md](mcp.md),
scripts and the JSON command forms in [customization.md](customization.md).

## Conventions

| | |
|---|---|
| Exit codes | `0` success, `1` the command failed (including a file it could not read, such as a missing input drawing, `--script-file` or `--commands` file), `2` usage error. |
| Streams | Results on stdout. `info` and `commands` print pretty JSON, or one line with `--compact`; `run` prints one JSON line per `--cmd` or `--commands` entry result (JSON lines), and `send` its reply's result the same way; a command with no result (JSON `null`) prints no line. Errors (`error: …`), warnings and `wrote …` lines on stderr. `mcp` speaks MCP on stdout and writes nothing else there. |
| Usage errors | An unknown or repeated flag, a missing or malformed value (`--window`, `--view`, `--cmd` JSON, `--param` `K=V`, a sample name), flags that conflict (`--window` with `--view`) or that need another (`run --window` without `--export`, `--param` / `--params-file` without `--commands`) stop before any work, with exit 2. `--script`, `--script-file`, `--cmd`, `--param` and `run`'s files repeat and run in command-line order; the last `--param` for a key wins. Static `--commands` template validation also exits 2 before opening any drawing (see below). |
| `--commands` files | `run --commands F.json` runs a JSON array of `{"command": "...", "params": {...}}` entries in order like `--cmd` steps. It conflicts with `--script`, `--script-file`, `--cmd` and another `--commands`. `params` defaults to `{}` and must be an object; relative paths in `params` resolve in the CLI's working directory in a headless run and in the app's working directory with `--connect`. `command` is trimmed, and an empty or whitespace-only ID is a usage error. The file may be UTF-8 (an optional BOM is dropped) or UTF-16 with a little- or big-endian BOM (as Windows PowerShell 5.1 `>` and `Out-File` write), and may be at most 16 MiB. Every entry is validated before any drawing opens or `--save`/`--export` writes. A file that cannot be read exits 1; malformed content or an over-limit file exits 2. |
| Outputs that replace an input | `convert IN OUT` and `run FILE… --save OUT` / `--export OUT` refuse an OUT that is the same file as an input (any spelling or symlink of it): usage error, exit 2, nothing opened or written. `--in-place` allows it for drawings, never for the `--commands` or `--params-file` input (those are always refused). A save a script or `--cmd` runs is the engine's. |
| Values starting with `-` | Written with `=`: `--window=-10,-10,10,10`, `--export=-plan.png`. |
| SVG background | `--background white\|transparent` (and `PLOT` / `EXPORT`'s `background` option) controls the SVG page background only. `transparent` omits the full-page white rectangle; opaque drawing entities such as `WIPEOUT` still paint white as before. |
| Empty SVG | If model space contains entities but the SVG has no drawing geometry, `convert` and `run --export` warn on stderr and name the output file. A successful write still exits 0. Geometry outside the selected window counts because the SVG viewer clips it. A frameless wipeout's white mask is not drawing geometry: a mask-only page looks blank and earns the warning. |
| Paths | Read as given, including names that aren't valid Unicode. The engine opens files by text name, so such a name is reported as an error (exit 1) where a drawing is opened; an output takes any name whose extension is ASCII. |
| Completions and man pages | The Linux packages install them. To generate them yourself: `cargo run -p cadcraft-cli --example man-and-completions -- <out-dir>`. |

## Running steps in the open app

`run --connect HOST:PORT` sends `run`'s drawings and steps to a desktop app started with
`--control PORT` instead of running them headless, so each call edits the drawing on screen and
the next call finds it as the last one left it:

```sh
cadcraft-cli run --connect 127.0.0.1:7979 --script "circle 0,0 25"
cadcraft-cli run --connect 127.0.0.1:7979 --cmd 'line {"points":[[0,0],[100,50]]}' \
  --cmd 'properties.set {"handles":["{last}"],"color":1}'
cadcraft-cli run --connect 127.0.0.1:7979 --export view.png
```

Each step is one [control protocol](control-protocol.md) request, sent with the session token
as `mcp --connect` sends it: a file is `app.open`, `--metric` is `new {"metric":true}`, a
`--script` or `--script-file` is `cmdline.script`, a `--cmd` or an entry of a `--commands` file is
`engine.execute`, and `--save` is `app.save` (the app's Save As: the drawing takes the new name, but
not that of an image). `--export` writes a copy and the drawing keeps its name: `app.save` for an
image; for a drawing file, `document.bytes`, whose reply `run` writes to the file itself (a reply holds
at most 256 MiB, about 190 MiB of drawing). DXF, DWG and DWT exports refresh room labels in the
copy only. To save the open drawing to its own file, use `--save`.
With the Block Editor open, a drawing file holds the drawing and an image shows the block, as headless.
The app doesn't report changes BSAVE hasn't saved or a reference edit that is still open, so unlike
headless, `run` can't warn that a drawing file leaves the first out, nor refuse an `--export` during
the second: run BSAVE or REFCLOSE first.
Without a file or `--metric` the steps act on the drawing the app has open. Before the first
request, paths given as drawing arguments or to `--save` or `--export` are made absolute. Script
files are read, a `--commands` file and its parameters are checked, drawing files are checked to be
readable regular files, `--save` and `--export` must name a file type that can be written, and the
values of `run`'s own options are checked. The app checks a
command's parameters when that command runs, after the steps before it. The first refused or unanswered request
stops the run (exit 1, naming the step). A script's command-line output goes to stderr, as headless. So does
what the app's replies say a file left out: the notes from reading a drawing, and after a save
the objects the format doesn't keep, the app's other notes on the file (such as a dash pattern the
format shortens), a folder that had to be made, and fonts AutoCAD on Windows
doesn't have.

A run keeps to one connection. The control client opens a new connection by itself to resend a
read after a lost reply, and a restarted app would answer it: with another drawing open, and
with drawing ids that start at 1 again. So the run stops (exit 1) at the first request answered
on another connection than the one that answered its first request, and sends nothing more. The
steps before it may have run in the app that went away, so look at the drawing before running
the rest.

`{last}` is checked against the drawing the app has open. `ui.inspect` reports each open
drawing's `uid`, an id unique for the app's lifetime, so a file closed and opened again gets a new
one. Before each step, `run` reads the open drawing's id once, and if a command returns a handle, the
id is read again afterwards. If any read since the handle came back saw another drawing (opened or
switched to by a step, a click in the window or another client), or the id changed while the command
ran, the run fails rather than use the handle, also when the first drawing is open again, as headless.
So does a release whose `ui.inspect` has no `uid`. The ids are read only when some step uses a
remembered handle. The protocol has no drawing selector, so two switches are not caught: one in the
moment between that read and the step itself, and one away and back to the same drawing while a step
runs.

For the same reason every step, `--save` and `--export` act on the drawing that is open when the app
gets the request. If you or another client switch drawings during a run, later steps change the other
drawing and a save writes that one, so leave the drawing open until the run ends.

The handles a `--commands` file keeps with `as` and `append_to` follow the same rule: `{ref:name}` is
filled in only while the drawing they came from stays the open one.

In the open app `{last}` is the last value in a handle field of a command's result that reads
as a handle. Headless also checks that the object exists in the drawing; here the drawing is
the app's, so a name listed in such a field can count as one too. The block names of
`drawing.inspect`, for example, can join an `append_to` group, but they leave `{last}` as it was, as
that command only reports. Chain from the command that made the object.

Only the drawings, `--save` and `--export` paths are made absolute, and a path the app is sent must
be valid Unicode; the name of a drawing-file `--export`, which `run` writes itself, need not be. A
path inside a `--cmd`, a `--commands` entry or a script is the app's to resolve, in its own folder,
so give those absolute. The app uses its own settings and fonts: `--config-dir`, `--fontalt` and
`--fontfallback` apply to headless runs only.

`--sample`, `--window`, `--view` and `--background` are headless only, and so is the warning about
an empty SVG. As for `mcp --connect`,
`CADCRAFT_CONTROL_PORT` is not read: a variable must not turn a headless run into edits of the
open drawing.

From WSL, call the Windows `cadcraft-cli.exe` (WSL runs Windows programs), not a Linux build: the
app listens on Windows' loopback, which WSL's default networking doesn't reach, and writes its token
under `%LOCALAPPDATA%`. Relative paths and Linux paths work from a folder inside WSL, since the
`.exe` then runs in `\\wsl.localhost\<distro>\…`. From a folder on a drive (`/mnt/c/…`), a Linux path
such as `/home/me/plan.dxf` has no drive and would land on `C:`, so it is refused: give a relative
path or convert it with `wslpath -w`.

## Parameterized `run --commands` templates

`run --commands F.json` runs a JSON array of `{"command": "...", "params": {...}}` entries in order
(see [customization.md](customization.md) for command JSON forms). A template entry may use only
the keys `command`, `params`, `as` and `append_to`; `params` defaults to `{}` and must be a JSON
object. Relative paths in `params`, whether written in the template or supplied as parameter
values, resolve in the CLI's working directory in a headless run. With `--connect`, the CLI sends
those paths unchanged and the app resolves them in its own working directory. Plain command
arrays without template syntax behave as before, and `{last}` keeps its existing meaning.

### Parameters

- `--params-file F.json` reads a JSON object of parameters (UTF-8, UTF-8 BOM, or UTF-16 with a
  byte-order mark, as Windows PowerShell 5.1 writes with `>`), limited to 16 MiB.
- `--param K=V` adds or overrides a parameter; repeat it freely. A value valid as JSON is used as
  that JSON type (number, boolean, null, string, array or object); any other text is kept as a
  string. An explicit `--param` overrides `--params-file` on the same key; for repeated `--param`
  keys the last one wins.
- Parameter names are a letter or `_`, then letters, digits or `_`, at most 64 characters, and
  `pi` is reserved for the built-in constant, so `--param pi=...` and a `pi` key in
  `--params-file` are usage errors (exit 2). Both flags require `--commands`.

In an entry's `params`, a JSON string whose entire value is `{{name}}` takes that parameter's typed
JSON value (a number, boolean, string, array or object). Every other string is left literal,
including one with extra text around `{{name}}`.

A JSON string whose entire value is `{{expression}}` evaluates bounded pure arithmetic: `+`, `-`,
`*`, `/`, parentheses, numeric literals, numeric parameters and the constant `pi`. Examples are
`"{{width - t}}"` or `"{{(bay_width - 2 * post) / cols}}"`. `{{pi}}` is the constant; integral
results are emitted as JSON integers so commands expecting counts or integer values accept them.
Expressions are limited to 1024 characters and depth 64, and all statically resolved command
parameters together are capped at 16 MiB. Missing variables, non-numeric operands, syntax errors,
division by zero and `NaN`/`Inf` results are usage errors (exit 2) that name the entry index and
the variable/expression, checked before any drawing opens or any step runs. There is no eval,
looping or conditional syntax: use LISP for general logic.

### Named handle bindings and `{ref:name}`

An entry may carry `"as": "name"` to remember the last object handle the command returned, or
`"append_to": "group"` to append all handles it returned to a group. The two keys cannot be used
together on one entry. Binding names use the same rule as parameter names (the entry index is
reported on a bad name); `as` names cannot be redefined, and `append_to` may only extend a group,
not a single `as` binding. Both need the command to return at least one handle: a command that
returns none is a runtime error (exit 1) naming the entry and binding. Both also take handles
from a command that only reports on objects, such as `properties`, which leaves `{last}` as it was.

A later `params` string whose entire value is `{ref:name}` is replaced at run time: by the handle
string for an `as` binding, or by a JSON array of handles for an `append_to` group, so it can feed
`handles` of `arrayrect`, `arraypolar`, `mirror`, `copy`, `block`, `move` and similar commands.
`{ref:name}` must refer to a binding defined by an earlier entry (not the same entry or a later
one); unknown, malformed or out-of-order references are usage errors (exit 2). `as`, `append_to`,
binding-name checks and `{ref:name}` checks are all static, before any drawing opens.

Only placeholders written directly in the template are replaced. A string supplied through
`--param` or `--params-file` is literal data: even if its whole text is `{last}` or `{ref:name}`
(or nested inside a substituted array or object), it is passed to the command unchanged and is
never expanded or validated as a reference.

Bindings belong to the active drawing and are cleared when it changes (`new`, `open`,
`document.switch`, `close`, or a script that runs one), just like `{last}`; leaving and returning
to the same drawing inside one script also clears them. A `close` or `document.switch` that leaves
the same drawing active keeps them only when it is its own `--cmd` or `--commands` entry: one run by
a script or LISP routine always clears them. A later `{ref:name}` after a drawing switch has no
live handle and fails with exit 1 rather than using a stale handle.

### Exit codes and limits for templates

| Exit | Meaning |
|---|---|
| `0` | Success; outputs written. |
| `1` | An I/O failure reading `--commands` or `--params-file` (missing file, folder, other read error), a runtime command failure, a binding command returning no handle, or a stale `{ref:name}` after the active drawing changed. No `--save` / `--export` output is written after a failure. |
| `2` | Usage error: a file over 16 MiB, invalid UTF-8/UTF-16, invalid JSON or schema, an unknown entry key, a bad template/expression, a missing/non-numeric/out-of-order/unknown variable or reference, or resolved parameters over 16 MiB. Static validation runs before any drawing opens or step executes; nothing is saved or exported. |

`--commands` and `--params-file` reads are bounded to 16 MiB, and the combined statically resolved
parameters of all entries are capped at 16 MiB. An entry's `params`, including substituted
parameter values, may nest at most 128 levels; deeper is a usage error (exit 2). At run time two
more 16 MiB caps apply, each counted on its own: one to the parameters of all entries as
materialized after `{last}` / `{ref:name}` expansion, and one to the handles held in bindings.
Exceeding either is a runtime error (exit 1).

## One request to the open app: `send`

`cadcraft-cli send HOST:PORT METHOD [JSON]` sends one request to an app started with
`--control PORT` and prints the reply's result. The methods are in
[control-protocol.md](control-protocol.md); `control.methods` lists those the app answers.

```sh
cadcraft-cli send 127.0.0.1:7979 cmdline.input '{"text":"line 0,0"}'   # type at the command line
cadcraft-cli send 127.0.0.1:7979 cmdline.state                         # read the prompt
cadcraft-cli send 127.0.0.1:7979 cmdline.key '{"key":"escape"}'        # cancel the command
cadcraft-cli send 127.0.0.1:7979 ui.screenshot '{"path":"/tmp/window.png"}'
```

- The app must run on this computer under your account: `send` reads the session token from its
  owner-only file, and sends nothing until the app has proved that it holds the token.
- `JSON` is an object, `{}` when left out. Anything else, a missing method or an address without a
  port is a usage error (exit 2), and nothing is sent.
- A request the app refuses, or an app that doesn't answer, prints the error and exits 1. A line that
  the command line refuses (`cmdline.input`, `cmdline.key`) still exits 0, because the app took the
  request: check `error` in the result.
- When a reply is lost, `send` doesn't repeat a request that may have changed the drawing; the error
  says so. It may repeat one that only reads it, among them `ui.render` and `ui.screenshot`, which
  can then write their picture twice.
- The app resolves paths in `JSON` in its own folder, so give them in full.
- `CADCRAFT_CONTROL_PORT` isn't read: the address is always given.

## Environment variables

Variables are fallbacks for flags; `--help` shows each next to its flag. An empty value counts as
unset and the flag wins over the variable, except for `CADCRAFT_CONFIG_DIR` (see below).

| Variable | Flag | Subcommands |
|---|---|---|
| `CADCRAFT_CONFIG_DIR` | `--config-dir` (the settings folder; plotter configurations are in its `plotters` folder; empty means no settings folder) | `convert`, `run`, `mcp`, `sample` |
| `CADCRAFT_FONTALT` | `--fontalt` (FONTALT) | `convert`, `run`, `mcp`, `sample` |
| `CADCRAFT_FONTFALLBACK` | `--fontfallback` (FONTFALLBACK) | `convert`, `run`, `mcp`, `sample` |

The desktop app's are listed by `cadcraft --help`; its one flag fallback is
`CADCRAFT_CONTROL_PORT` for `--control`, where a bad value is a usage error that names the
variable.

One variable is not a flag fallback: **`CADCRAFT_CAP_HEIGHT`** pins the cap height a
metric-compatible substitute font is scaled by, so text on a substitute keeps the size of the
font it stands in for (`LiberationSans=715.8;LiberationSans-Bold=715.8`; each entry names the
substitute's PostScript name and the cap height to give it, in font units at 1000 units per em —
the height of the "A" of the font it replaces, not the substitute's own; entries without a name or with
a height below 1 or not finite are dropped). It is a packaging hook for installations whose
substitutes lack the original's cap height, and applies to every subcommand. Without an entry, a
TrueType text's height is the top of the outline of its font's "A", then
the font's OS/2 cap height, then the height of its "H", then an estimate from the ascent.

## Not followed yet

- **`CADCRAFT_CONFIG_DIR` is the one flag fallback where an empty variable doesn't count as
  unset** (RFC-0012 rule 1.7): empty (or `--config-dir ""`) means no settings folder, as it did
  before the port.
- **No variable for `mcp --connect`.** Photocraft's `mcp --bridge` falls back to its
  `*_CONTROL_PORT` variable. Here an exported `CADCRAFT_CONTROL_PORT` would silently switch `mcp`
  from a headless session to the running app, so `--connect` stays a flag only.
- **The desktop app on Windows** is built without a console, so a usage error in its launch flags
  isn't visible there; the app exits with code 2.
- **The `string-error` ast-grep rule** covers the CLI code only. The engine's file hooks
  (`cadcraft_engine::cmd::file::IoHooks`) still return `Result<_, String>`, so `install_io` maps
  errors to strings at that boundary.
- **No AGENTS.md line for the ast-grep scan.** RFC-0012 asks an app's AGENTS.md to have coding
  agents run the scan before pushing (`ast-grep scan -c lint/ast-grep/sgconfig.yml`); CI runs it
  on every PR that touches the CLI code.
- **`perf` prints a text table**, with no `--json` (whether text listings get one is an open
  question in RFC-0012).
- **Saves a command or script runs** (`--cmd 'saveas {…}'`, a script's `SAVEAS`) are the engine's
  and are not checked against the opened drawings; only `--save` and `--export` are.
