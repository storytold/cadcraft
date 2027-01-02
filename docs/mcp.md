# CADCraft and AI agents (MCP)

CADCraft speaks the [Model Context Protocol](https://modelcontextprotocol.io) over stdio.

## Drafting skill

The [CADCraft drafting skill](skills/cadcraft-drafting/SKILL.md) provides task-oriented
CLI and MCP workflows for planning, drawing, editing, checking and exporting. It
uses the [Agent Skills format](https://agentskills.io/specification); no model or
runtime is bundled.

Copy the whole `skills/cadcraft-drafting` directory from this documentation into
your client's skill location. For example, the project skill directories for
[Codex](https://developers.openai.com/codex/skills) and
[Claude Code](https://code.claude.com/docs/en/skills) are `.agents/skills/` and
`.claude/skills/`, respectively. Other clients may offer an import action or use
a different directory. Follow the client's own instructions, then activate
`cadcraft-drafting` for a drafting task. Install CADCraft and configure the MCP
server separately if you want to use MCP; the skill itself grants no file access.

## Start it

The ArtCraft Launcher adds CADCraft to your AI apps: turn on **ArtCraft Launcher › Settings › AI
agents**. It writes the MCP client entries itself (one `ArtCraft` entry in Claude Desktop, Claude
Code, Cursor and LM Studio); CADCraft writes no client configuration of its own.

```sh
# What the launcher's entry runs: the open CADCraft window while the launcher lets agents use it,
# otherwise a headless drawing session.
cadcraft-cli mcp

# Never the window: an in-process drawing session.
cadcraft-cli mcp --headless
```

The Linux AppImage bundles the CLI: `CADCraft.AppImage cli <args>` runs `cadcraft-cli <args>`, so
`/path/to/CADCraft.AppImage cli mcp` works wherever `cadcraft-cli mcp` appears here.

### Agents in the open window

While the launcher's switch names CADCraft (the suite's `AI-MCP` flag is on), the open app serves its
control channel on `127.0.0.1` for agents and publishes where in `agent-connection.json` in its
settings folder (`CADCRAFT_CONFIG_DIR`, a portable copy's `CADCraftData`, else `%APPDATA%\CADCraft`,
`~/Library/Application Support/CADCraft` or `~/.config/cadcraft`), with its token in
`agent-control.token` beside it (owner-only). When the switch turns off the server stops and the file
goes, without a restart.

Plain `cadcraft-cli mcp` reads that file before every tool call, so the MCP client's configuration
holds no port and no token, and CADCraft may open, quit or change port while the client stays
connected:

- **CADCraft open:** the call goes to its window. The client signs in with a challenge handshake:
  CADCraft first proves it holds the token, and the token itself never crosses the wire, so a
  program that took the port of a CADCraft that quit gets nothing.
- **CADCraft closed, agents allowed:** Options › AI Agents › When CADCraft is closed decides, or
  `--when-closed launch|headless|error`: open CADCraft and wait for it (up to 45 s), work without a
  window, or an error saying to open it. A session that went headless stays headless, so the drawing
  doesn't move under the agent.
- **Agents not allowed** (switch off, or no `AI-MCP` flag): a headless session, as `mcp` always was.

Agent requests in the window are held to the folders of **Options › AI Agents**: files are opened
only from the read folder (or the write folder) and saved only in the write folder, with the same
checks as the headless roots below. An empty folder setting is the default agent folder,
`Documents/ArtCraft/Agents/CADCraft` (made when first used). A folder that can't be used grants no
access through it (with neither usable, every file is refused, never none); a usable write folder
still allows reads inside it. What an agent's queued input (`ui.click`, `ui.key`, `ui.text`) or a
LISP routine it started does in later frames is held to the same folders. A headless session made because CADCraft is closed uses the
same folders unless `--automation-read-root` / `--automation-write-root` name others. The
`agent_folders` tool tells the agent which folders it has (`read_folder`, `write_folder`; with several roots of a kind, `read_folders` or `write_folders` lists them all) and whether
files outside them are refused (`confined`).

Only you change these settings, in the Options dialog: the `options` command has no such keys, and
the tab refuses changes while an agent's request or input is being handled, so an agent can't widen
its own folders. The tab also shows whether agents can connect and on which port. With several CADCraft windows on
the same settings folder, the first one takes the agents; another takes over when it closes.
`cadcraft --control PORT` keeps its own server for the whole run; the tab then says the launch
options manage the connection. A Nightly build takes no agents this way.

### `--connect` (deprecated)

`cadcraft-cli mcp --connect HOST:PORT` still bridges to an app started with `--control PORT` for
one more release, and prints a deprecation line on stderr; plain `mcp` replaces it. `--lazy` reaches
the app at the first tool call instead of at startup, and `--launch` also opens CADCraft (macOS)
with that control port at a call that finds nothing. Without an address `cadcraft-cli mcp --connect`
exits with an error instead of falling back to a headless session. The `--control` server is held
to no folders (#1585).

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
  temporary file would sit beside it, outside the root.
- Give the same folder twice for both. A root left out grants none of its *own* access: a read
  root allows no writes, while a write root still allows reads inside it (files the agent wrote it
  can read back). Without either flag nothing changes.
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
- While the roots are in force, LISP `getenv` does not read the process's variables. It answers
  only what `setenv` set under the roots in the same session, else nil.
- SHX fonts beside an opened drawing are searched, and each file the search would open there is
  checked against the roots first, whatever its name: a font that is a link leading out of the
  roots is skipped, and the rest of the folder is still used.
- The server itself still reads the system's fonts, from the system font folders and
  `CADCRAFT_SHXPATH`. Their paths come from the server's setup, never from the agent, but a font file
  named by a drawing can decide which of them is read.
- The roots must be existing folders; a missing one stops the server with an error. Each flag
  takes one folder (`--flag <dir>` or `--flag=<dir>`) and may be given again for another.

The flags confine the headless server. `--connect` with them is an error, since the server would
otherwise talk to an app that isn't confined; the app's `--control` channel does not take them yet
(#1585). The open window holds agents to its own folders instead (Options › AI Agents, above).
Headless, the server writes the files itself, so every check happens here.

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
| `inspect_drawing {entities?, layers?, linetypes?, textStyles?, dimStyles?, blocks?, layouts?, limit?}` | The default summary includes counts by type, extents, numbers of layers/styles/blocks/layouts, current layer, selection, view, undo labels, `skipped` and `readNotes`. `entities: true` adds up to `limit` entities (default 200) with handles and geometry. `layers: true`, `blocks: true`, … each add that full list. In a connected session both the CLI and the window must support the requested inspection flags. |
| `execute {"command": "shapes", "params": {type?, layer?, window?, crossing?, limit?, offset?, tolerance?}}` | Facts about the closed shapes — closed polylines, circles, full ellipses, closed splines: perimeter, area, centroid, winding, the first self-intersection and coincident vertices, exact with arcs and bulges. Other matches are counted under `skipped` with the reason. `selfCheck` says what was found, analysed and skipped, the caps hit with their values (`limit`, `crossingSegments`) and implausible values (perimeter past 10× the bounding-box diagonal, area larger than the drawing extents, each past a 1e-9 relative tolerance for rounding; with no visible objects there are no extents, so no area bound applies). |
| `execute {"command": "shapes", "params": {type?, layer?, window?, crossing?, limit?, offset?, tolerance?}}` | Facts about the closed shapes — closed polylines, circles, full ellipses, closed splines: perimeter, area, centroid, winding, the first self-intersection and coincident vertices, exact with arcs and bulges. Other matches are counted under `skipped` with the reason. |
| `execute {"command": "usage", "params": {type?, limit?, offset?}}` | Read-only cross-reference of the layers, blocks, text styles and linetypes: for each, the objects in model space and layouts that use it, the objects in block definitions that use it, whether it is used only inside block definitions, and whether it is empty or unused. `summary` counts each kind and `unused` lists what PURGE would offer, in table order. One scan reads at most 5,000,000 objects; a larger drawing sets `incomplete: true` with an `incompleteReason`, because counts, statuses and summaries then omit the objects past the limit. |
| `execute {"command": "loops", "params": {tolerance?, maxPairs?, limit?, offset?}}` | Implied closed loops from loose LINE and ARC chains: each closed loop with its member handles, perimeter, area and winding, exact with arcs; each open chain with the endpoint gap, its location (`at`, `ends`) and length; and branch junctions (three or more ends meeting), reported but not resolved. `tolerance` defaults to 1e-9 × the extents diagonal; the quadratic endpoint pairing stops at `maxPairs` (default 1,000,000) and reports `capped` with `pairTestsNeeded` instead of guessing from a partial pairing. |
| `query_entities {type?, layer?, selected?, brief?, window?, crossing?, xdata?, limit?, offset?}` | Filtered entities with handles and geometry. `selected: true` restricts results to the current selection in the active space; an empty selection returns no entities. Omitted/false queries all entities in that space. `brief: true` returns handle, type, layer and a minimal geometry — a block reference as `block`/`insert`/`rotation`/`scale` and `{TAG: value}` attributes (a map by tag: repeated tags keep the last value; a MINSERT adds `cols`/`rows` and the spacings), a line as its endpoints, TEXT/MTEXT as insertion point and plain string; other kinds, polylines included, keep full geometry. Filters combine before paging. `window` `[[x0,y0],[x1,y1]]` finds objects whose geometry is inside it or crosses it (`crossing: false`: entirely inside). `xdata: true` adds each entity's extended data (see [control-protocol.md](control-protocol.md#extended-data-xdata)); an application name or a list of names filters entities and their data to those applications. `count` is every match, `returned` the page (`offset`, `limit`, default 500). Without `brief`, each attribute of an insert in `geometry.attribs` carries `effectiveLayer`, the layer it is on (its own, else its definition's unless that is `0`, else the insert's); `layer` filters the entities' own layer, so an insert on `0` matches `0` whatever layer its attributes are on. |
| `render {width?, height?, fit?, window?, background?, plot_style?}` | A PNG image of the drawing, or of just the area `window` `[[x0,y0],[x1,y1]]` (one sheet or room of a large drawing; 1600 px wide with the window's shape unless sized). `background`: `"dark"` (the canvas; the default without a plot style), `"white"` (the default with one, as a plot prints on paper), `"paper"` or `"#rrggbb"`; colour 7 is drawn white on a dark background and black on a light one, as on a plot. `plot_style`: a plot style table, e.g. `monochrome.ctb` (every colour black) or `grayscale.ctb`; `"none"` (or `""`) draws every object with its own properties, also in a layout that shows its own plot styles (without `plot_style` such a layout draws with its table, as on screen). An unknown value is refused. The result is an image content block (`content[0].type` is `"image"`), not text. |
| `find_text {contains?, query?, layer?, tag?, block?, layout?, window?, limit?, offset?}` | The readable texts — TEXT, MTEXT without formatting codes, block attributes, multileaders — with text, insertion point, height, rotation, style, layer and handle; filtered by content (`contains`, or `query` as an alias; any case; both together only with the same value, else an error), layer, attribute tag or block (wildcards `*` `?` `#`, comma-separated lists; both keep attributes only), a layout (insertion points inside the model area its viewports that are on show, through their twist and clip; layer visibility, such as a layer frozen in a viewport, is not checked), and a window around the insertion points. An attribute's `layer` is the layer it is on (its own, else its definition's unless that is `0`, else the insert's), and the `layer` filter compares that same value, so the rows returned for a layer all report it. Read-only (the `texts` command). |
| `new_drawing {metric?}`, `open {path}`, `save {path?, version?, binary?, portableFonts?, overwrite?}`, `cancel` | Omit `path` to save in place. A null or empty path is refused. Save As needs a file path and takes `version` (2000, 2004, 2007, 2010, 2013 or 2018, as a number or string), `binary` and `portableFonts` as `execute saveas` does. A `.svg`, `.png`, `.jpg` or `.pdf` path exports and keeps the drawing's name and unsaved changes. Opening another copy reports the existing index. `open` warns about a fresh drawing lock held by another instance. |
| `execute {"command": "document.list"}` | Lists each open drawing's `index`, `uid`, `path`, `title`, `modified` and `current`. Pass both `index` and `uid` in the params of `close` or `document.switch` to refuse the action if another drawing has taken its place. The `uid` is an opaque string. Each copy and each running window has its own identity. List the drawings again after a mismatch. `close` returns `{closed, discarded}`. |
| `agent_folders` | The folders this session may open from (`read_folder`) and save to (`write_folder`), and whether files outside them are refused (`confined`). A headless session given several roots of a kind names the first there and lists them all in `read_folders` or `write_folders`. |
| `screenshot`, `ui_inspect`, `ui_click {x, y}` | Only when connected to the app. |

Resources: `cadcraft://drawing` (the `inspect_drawing` summary — counts, extents, list sizes, selection; entities and full lists only via the tool's opt-in parameters) and `cadcraft://commands` (catalog).

If a reply is lost and an edit may have run, check the affected objects in the same drawing
and space before retrying. For example, after a MOVE, use `query_entities` to compare the
geometry at the original handles. Counts and extents can stay the same even when the objects
moved. For a layer change, use `inspect_drawing {"layers": true}`. Retry only if you can
confirm the edit did not run.

Arguments are checked against each tool's input schema. An unknown tool, `arguments` that aren't an
object, a missing required argument, a wrong type or an unsupported `save` version is a JSON-RPC
error `-32602` (invalid params), so `command_line {}` never presses Enter by accident.
A tool that runs and fails (a bad point, an unknown command) returns a result with
`isError: true` and the message.

### Saving a locked drawing

If another instance holds a fresh drawing lock, `save` refuses to write the file and names
the holder. This also applies to `execute` with `qsave` or `saveas`, whether headless or
connected to a window. A window ignores its own lock. Save to a different path to keep both
copies. Pass `overwrite: true` only if you mean to replace the file despite the lock or a
change on disk. The same permission is required if a lock is outside the allowed folders or a
fresh lock cannot be read or decoded. In those cases the holder's details stay private.

These are advisory checks before and after the drawing is prepared. They do not reserve
the destination during the write. A drawing opened through a symbolic link gets its lock
beside the target, and a copy beside the link as well, where an older version looks. This
version cannot see a lock an older version keeps beside a link it was not given. When
sharing a drawing with an older version, open the same path in both windows or save
separate copies.

## A typical session

1. `command_line {"text": "rectang 0,0 100,60"}`
2. `execute {"command": "circle", "params": {"center": [10, 10], "radius": 4}}`
3. `command_line {"text": "dimlinear 0,0 100,0 50,-8"}`
4. `inspect_drawing {}` — verify counts; `entities: true` adds the entities with geometry.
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
