# CADCraft and AI agents (MCP)

CADCraft speaks the [Model Context Protocol](https://modelcontextprotocol.io) over stdio.

## Set it up

From the root of a CADCraft checkout (clone `https://github.com/storytold/cadcraft` first), install
the CLI, so `cadcraft-cli` is on your `PATH` (Cargo puts it in `~/.cargo/bin`):

```sh
cargo install --path apps/cadcraft-cli --locked
```

Or build it there with `cargo build --release -p cadcraft-cli` and give your MCP client the absolute path
of `target/release/cadcraft-cli` (`cadcraft-cli.exe` on Windows); the client does not look in the
build folder.

You don't run the server in a terminal: register it with your agent tool as a stdio MCP server, and
the client starts it. `cadcraft-cli mcp` refuses to start without both `--automation-read-root DIR`
and `--automation-write-root DIR`, the folders the agent may read from and write to, whatever the
window's agent settings say. The one exception is `--connect PORT`, which works inside the agent
folders of the open window that takes agents on that port. There are three setups.

### In the open CADCraft window, inside your folders

The agent works in the drawing you have open, and you watch it there.

1. Let agents in. Without the suite's `AI-MCP` flag: in CADCraft, open **Options › AI Agents** and
   turn on **Let AI agents use this window** (off by default), with **Allow Agent Control** on (it
   is on by default; off refuses agents). With the `AI-MCP` flag that checkbox is not shown: turn on
   **ArtCraft Launcher › Settings › AI agents** instead. The window
   then serves agents on `127.0.0.1`, with a token only your account can read, and publishes the
   port in `agent-connection.json` in CADCraft's settings folder. **Control Port** is optional: 0,
   the default, picks any free port. Only you can turn this on: an agent's request or input
   can't change these settings, and an agent can't write `agent-settings.json`, the file they are
   saved in, even inside its write folder. Turning it off in one CADCraft window stops the other
   open windows too, within a few seconds.
2. Register `cadcraft-cli mcp` with both roots, by the binary's absolute path:

```json
{
  "mcpServers": {
    "cadcraft": {
      "command": "/path/to/cadcraft-cli",
      "args": [
        "mcp",
        "--automation-read-root", "/work/project",
        "--automation-write-root", "/work/project/out"
      ]
    }
  }
}
```

The CLI reads `agent-connection.json` before every tool call, so the configuration holds no port
and no token and keeps working when CADCraft restarts. Agent requests in the window may open and save
files only inside the window's agent folders (Options › AI Agents, by default
`Documents/ArtCraft/Agents/CADCraft`), and the server uses the window only while those folders lie
inside the roots: the read folder inside a read root or a write root, the write folder inside a
write root. It asks the window which folders it holds agents to (`agents.folders`) before every call,
rather than reading the saved settings, which another CADCraft window may have changed. Otherwise it
works without a window, inside the roots, for the rest of the MCP session.
A call already sent is judged on the answer before it: changing the agent folders in the window
takes effect from the next call. A CADCraft older than the CLI can't answer the question, so each
call fails until CADCraft is restarted.
The `agent_folders` tool names the folders the session has. While CADCraft is closed, Options › AI
Agents › When CADCraft is closed decides (`--when-closed launch|headless|error` overrides it): open
CADCraft and wait for it, work without a window inside the roots, or answer with an error that asks
to open it. While agents are not allowed, plain `mcp` works without a window, inside the roots.

A session that has gone without a window stays that way for the rest of the MCP session, so the
drawing doesn't change under the agent: letting agents in or opening CADCraft afterwards doesn't move
it to the window. Restart the MCP client (or reconnect the server in it) to reach the window.

### In the open CADCraft window, inside its agent folders (`--connect`)

```sh
cadcraft-cli mcp --connect 127.0.0.1:7979
```

`--connect HOST:PORT` needs no roots, and takes none: it works in the CADCraft window on this
computer that takes agents on PORT (HOST is `127.0.0.1`, `localhost` or `::1`; any other is
refused), and the window holds every request to its agent folders (Options › AI Agents). Set a fixed
**Control Port** there so the configuration can name it. The server refuses to start, and says
why, when no window takes agents on that port: when CADCraft is closed, when agents aren't let in,
when the window serves agents on another port, and when the app on that port was started with
`cadcraft --control PORT`, whose control channel keeps agents inside no folders. `--lazy` reaches
the window at the first tool call instead of at startup, and `--launch` also opens CADCraft at a call
that finds no window and waits for it to take agents on PORT. Without an address
`cadcraft-cli mcp --connect` exits with an error instead of falling back to a headless session.

### Without a window (`--headless`)

```sh
cadcraft-cli mcp --headless --automation-read-root /work/project --automation-write-root /work/project/out
```

In an MCP client's JSON configuration that is (`command`: `cadcraft-cli` when it is installed on
your `PATH`, else the binary's absolute path):

```json
{
  "mcpServers": {
    "cadcraft": {
      "command": "/path/to/cadcraft-cli",
      "args": [
        "mcp", "--headless",
        "--automation-read-root", "/work/project",
        "--automation-write-root", "/work/project/out"
      ]
    }
  }
}
```

`--headless` makes the server an in-process drawing session of its own; it needs no open CADCraft
window and never uses one. The roots must be existing folders, and each flag may be repeated for
another folder. The agent may open files only inside a read root (or a write root) and save only
inside a write root; see [Confining file access](#confining-file-access). The `agent_folders` tool
tells the agent which folders it has (`read_folder`, `write_folder`; with several roots of a kind,
`read_folders` or `write_folders` lists them all) and whether files outside them are refused
(`confined`).

## Confining file access

```sh
cadcraft-cli mcp --automation-read-root /work/project --automation-write-root /work/project/out
```

The two flags, each of which may be repeated to give more folders (PhotoCraft, VectorCraft and the other Craft apps take the same ones, so one client
configuration works across the suite) keep the agent to the folders you give it:

- Every file a command **reads** must lie inside **a read root or a write root**: `open`,
  `recover`, `compare`, `script`, `import`, `insert`, `xattach` and every xref it loads, `new`
  templates, `appload` and LISP `load`/`open`, support files (`linetype`, `hatch.patterns`,
  `aliasedit`, `reinit`), data links, plot style and plotter configuration files named by a path,
  and the shared plotter settings folder.
- Every file a command **writes** must lie inside **a write root**: `save`/`qsave`/`saveas`
  (including the temporary file and `.bak` written beside the destination), `export`, `plot`, `publish`,
  `pdfbook`, `wblock`, data extraction, table export, plot style and plotter saves, the shared
  plotter settings folder, and `render {path}`. The write root itself is refused: a save's
  temporary file would sit beside it, outside the root. A file named `agent-settings.json` (in any
  case) is refused too: it holds the consent to agents and the agent folders.
- Give the same folder twice for both. Both flags are required (without `--connect`); each grants
  its *own* access: a read root allows no writes, while a write root also allows reads inside it
  (files the agent wrote it can read back).
- A path is made absolute against the server's working directory, then its links are followed: a
  file or folder link that leads out of a root is outside it. For a file that doesn't exist yet,
  its nearest existing folder's links are followed and the rest must be plain names, so `..` below
  a folder that doesn't exist is refused, as is a link that leads nowhere. The result is compared
  with the root by whole folder names, exactly: `/work2/x` is not inside `/work`, and on Windows
  a folder's own case comes from the file system, so a case-sensitive folder's `Root` is not
  `root`. On Windows a UNC path (`\\server\share`, `\\?\UNC\...`, including `\\host@SSL\...`) is
  refused before it is opened unless a root is on that same server and share. A device path
  (`\\.\...`) is refused unless a root uses the same device, and a verbatim path that isn't a
  disk is refused unless a root uses the same prefix. Device names (`CON`, `NUL`, `COM1`,
  `LPT¹`…) are refused too.
- A path you write must also stand under the write root: a link outside it pointing in is refused,
  because a drawing's `.bak` goes beside the link and a delete removes the link.
- A refused path in a tool other than `command_line` is an ordinary tool error with `isError: true`
  that the agent can read and correct, for example `automation path rejected: outside the write root
  /work/project/out: /etc/x.png`, `automation path rejected: outside the read root (or the write
  root): /etc/x.png`, `automation path rejected: the write root itself cannot be written:
  /work/project/out`, `automation path rejected: UNC paths are refused unless a root is on the
  same server and share: \\203.0.113.5\s\x.dwg`, or `automation filesystem access is not granted:
  write authority is absent: /work/project/out/x.png`.
- A refused path in a `command_line` line is not a tool error: the reply is an ordinary result, with
  the refusal in its `error` field (and echoed in `output`) and without `isError`. A command that
  reports the refusal at its own prompt and finishes, as `-WBLOCK` does when the file it is about to
  write is refused, has no `error` field: the refusal is only in `output`. A client that drives
  `command_line` has to read `error` and `output`.
- A file a drawing names is held to the roots too: an image or xref saved with a path outside them is
  not loaded from there, and the answer doesn't say whether the file exists. As without roots, a file
  of the same name beside the host drawing is tried next, so when one is there and inside the roots
  it is loaded in its place: check what a reference loaded when it matters.
- A command runs under the roots only if it is classified (`crates/engine/src/file_access/commands.rs`):
  one nobody classified is refused, whatever it does. `drawingrecovery` is refused, and SAVEFILEPATH
  can't be changed, because both work on the server's autosave folder.
- SHX fonts beside an opened drawing are searched, and each file the search would open there is
  checked against the roots first, whatever its name: a font that is a link leading out of the
  roots is skipped, and the rest of the folder is still used.
- The server itself still reads the system's fonts, from the system font folders and
  `CADCRAFT_SHXPATH`. Their paths come from the server's setup, never from the agent, but a font file
  named by a drawing can decide which of them is read.
- The roots must be existing folders; a missing one stops the server with an error. Each flag
  takes one folder (`--flag <dir>` or `--flag=<dir>`) and may be given again for another.

The flags confine every session the server works in without a window, and the window is used only
while its agent folders lie inside them. `--connect` with them is an error: it works inside the
window's agent folders, which the window enforces. Headless, the server writes the files itself, so
every check happens here.

A path is checked, then opened: another program on the computer that swaps in a link between the two
can still win that race, and a hard link can't be told from a file. Use the operating system's
sandbox as well if other programs can change these folders.

## Tools

| Tool | What it does |
|---|---|
| `command_line {text}` | Type at the command line exactly like a person: `line 0,0 @10,0 @0,5 c`, `circle 5,2 1`, `offset 0.5`, `zoom e`. Spaces act as Enter; empty text is Enter. Returns the new prompt, keywords and output. |
| `script {text}` | A multi-line script (like `.scr` files). |
| `execute {command, params}` | Any command with JSON parameters, never a dialog. `list_commands` shows ids and parameter docs. |
| `list_commands {filter?}` | The command catalog; `filter` matches part of a command's id, label or an alias. |
| `inspect_drawing {entities?, limit?}` | Counts, extents, layers, styles, blocks, layouts, selection, undo history and entities. |
| `query_entities {type?, layer?, window?, crossing?, xdata?, limit?, offset?}` | Filtered entities with handles and geometry. `window` `[[x0,y0],[x1,y1]]` finds objects whose geometry is inside it or crosses it (`crossing: false`: entirely inside). `xdata: true` adds each entity's extended data as `{"APP": [[code, value], …]}`; an application name (or a list of names) keeps only the entities carrying that application's data and shows just it. `count` is every match, `returned` the page (`offset`, `limit`, default 500). |
| `execute {"command": "shapes", "params": {type?, layer?, window?, crossing?, limit?, offset?, tolerance?}}` | Facts about the closed shapes — closed polylines, circles, full ellipses, closed splines: perimeter, area, centroid, winding, the first self-intersection and coincident vertices, exact with arcs and bulges. Other matches are counted under `skipped` with the reason. `selfCheck` says what was found, analysed and skipped, the caps hit with their values (`limit`, `crossingSegments`) and implausible values (perimeter past 10× the bounding-box diagonal, area larger than the drawing extents, each past a 1e-9 relative tolerance for rounding; with no visible objects there are no extents, so no area bound applies). |
| `execute {"command": "shapes", "params": {type?, layer?, window?, crossing?, limit?, offset?, tolerance?}}` | Facts about the closed shapes — closed polylines, circles, full ellipses, closed splines: perimeter, area, centroid, winding, the first self-intersection and coincident vertices, exact with arcs and bulges. Other matches are counted under `skipped` with the reason. |
| `execute {"command": "usage", "params": {type?, limit?, offset?}}` | Read-only cross-reference of the layers, blocks, text styles and linetypes: for each, the objects in model space and layouts that use it, the objects in block definitions that use it, whether it is used only inside block definitions, and whether it is empty or unused. `summary` counts each kind and `unused` lists what PURGE would offer, in table order. One scan reads at most 5,000,000 objects; a larger drawing sets `incomplete: true` with an `incompleteReason`, because counts, statuses and summaries then omit the objects past the limit. |
| `execute {"command": "loops", "params": {tolerance?, maxPairs?, limit?, offset?}}` | Implied closed loops from loose LINE and ARC chains: each closed loop with its member handles, perimeter, area and winding, exact with arcs; each open chain with the endpoint gap, its location (`at`, `ends`) and length; and branch junctions (three or more ends meeting), reported but not resolved. `tolerance` defaults to 1e-9 × the extents diagonal; the quadratic endpoint pairing stops at `maxPairs` (default 1,000,000) and reports `capped` with `pairTestsNeeded` instead of guessing from a partial pairing. |
| `query_entities {type?, layer?, selected?, window?, crossing?, xdata?, limit?, offset?}` | Filtered entities with handles and geometry. `selected: true` restricts results to the current selection in the active space; an empty selection returns no entities. Omitted/false queries all entities in that space. Filters combine before paging. `window` `[[x0,y0],[x1,y1]]` finds objects whose geometry is inside it or crosses it (`crossing: false`: entirely inside). `xdata: true` adds each entity's extended data (see [control-protocol.md](control-protocol.md#extended-data-xdata)); an application name keeps only the entities carrying its data. `count` is every match, `returned` the page (`offset`, `limit`, default 500). |
| `render {width?, height?, fit?, window?, background?, plot_style?}` | A PNG image of the drawing, or of just the area `window` `[[x0,y0],[x1,y1]]` (one sheet or room of a large drawing; 1600 px wide with the window's shape unless sized). `background`: `"dark"` (the canvas; the default without a plot style), `"white"` (the default with one, as a plot prints on paper), `"paper"` or `"#rrggbb"`; colour 7 is drawn white on a dark background and black on a light one, as on a plot. `plot_style`: a plot style table, e.g. `monochrome.ctb` (every colour black) or `grayscale.ctb`; `"none"` (or `""`) draws every object with its own properties, also in a layout that shows its own plot styles (without `plot_style` such a layout draws with its table, as on screen). An unknown value is refused. The result is an image content block (`content[0].type` is `"image"`), not text. |
| `find_text {contains?, query?, layer?, window?, limit?, offset?}` | The readable texts — TEXT, MTEXT without formatting codes, block attributes, multileaders — with text, insertion point, height, rotation, style, layer and handle; filtered by content (`contains`, or `query` as an alias; any case), layer and a window around the insertion points. Read-only (the `texts` command). |
| `new_drawing {metric?}`, `open {path}`, `save {path?}`, `cancel` | Files and Escape. `save` to a `.svg`, `.png` or `.pdf` path exports: the drawing keeps its name and unsaved changes. |
| `agent_folders` | The folders this session may open from (`read_folder`) and save to (`write_folder`), and whether files outside them are refused (`confined`). A headless session given several roots of a kind names the first there and lists them all in `read_folders` or `write_folders`. |
| `screenshot`, `ui_inspect`, `ui_click {x, y}` | Only when connected to the app. |

Resources: `cadcraft://drawing` (inspect JSON) and `cadcraft://commands` (catalog).

Arguments are checked against each tool's input schema. An unknown tool, `arguments` that aren't an
object, a missing required argument or one of the wrong type is a JSON-RPC error `-32602` (invalid
params), so `command_line {}` never presses Enter by accident. A tool that runs and fails (a bad
point, an unknown command) returns a result with `isError: true` and the message.

## A typical session

1. `command_line {"text": "rectang 0,0 100,60"}`
2. `execute {"command": "circle", "params": {"center": [10, 10], "radius": 4}}`
3. `command_line {"text": "dimlinear 0,0 100,0 50,-8"}`
4. `inspect_drawing {}` — verify counts and geometry.
5. `render {}` — look at it.

To change properties the way the Properties palette does, find the object's handle first, for
example the dimension from step 3 with `query_entities {"type": "Dimension"}` (say its `handle`
is `"2F"`). Then `execute {"command": "properties.describe", "params": {"handles": ["2F"]}}`
lists the palette's rows for those objects: each row's `key` (what `properties.set` takes), its value (or `varies`), the value as
shown in the drawing's units, and whether it can be edited (with a `note` when not). Then
`execute {"command": "properties.set", "params": {"handles": ["2F"], "textHeight": 0.25}}`
changes it; on a dimension, style variables such as `textHeight` (or `DIMTXT`) become overrides of
that dimension, and the reply's `ignored` lists keys no selected object took.

The end-to-end test in `crates/mcp/src/tests.rs` runs a session like this and checks the result
only through MCP.
