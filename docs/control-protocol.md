# CADCraft control protocol

Start the desktop app with `--control PORT` (or `CADCRAFT_CONTROL_PORT=PORT`). It listens on
`127.0.0.1:PORT` for JSON lines: one request per line, one reply per line. A port given with
`--control` wins over the variable; a bare `--control` keeps the variable's port.

```json
{"id": 1, "method": "cmdline.input", "params": {"text": "circle 0,0 5"}, "token": "<session token>"}
{"id": 1, "ok": true, "result": {"prompt": "Command:", "output": ["Command: CIRCLE"], ...}}
```

Every request must carry the session `token`. Because loopback TCP cannot tell local operating
system users apart, the app writes an unguessable per-session token to an owner-only file when the
control server starts, and refuses (`unauthorized`) any request without a matching token. The file
is `cadcraft-control-<port>.token` in the per-user runtime directory (`$XDG_RUNTIME_DIR`, else
`~/.cache`; `%LOCALAPPDATA%` on Windows); its path is logged at startup. A client reads the token
from that file — which requires the desktop user's own filesystem access — and includes it on each
line. The MCP bridge (`cadcraft-cli mcp --connect`) does this automatically.

The server checks the token only once it has read the whole line, so until a request on a
connection has carried the right token, a line may be at most 64 KiB; a longer one gets an error
reply and the connection is closed. To send a longer request (a script, a drawing as base64) on a
new connection, first send a short one with the token, such as `ping`, and wait for its reply.
The MCP bridge does this too.

Any program can listen on the port while the app isn't, so a client can first ask the server to
prove it is the app, before it sends anything else on the connection:

```json
{"id": "h", "method": "hello", "params": {"nonce": "<32 to 128 hexadecimal digits>"}}
{"id": "h", "ok": true, "result": {"proof": "<64 hexadecimal digits>"}}
```

`hello` needs no token and doesn't count as showing it. The proof is HMAC-SHA-256 keyed with the
session token, over the bytes `cadcraft control server proof v1` and a newline followed by the
nonce, in lowercase hexadecimal. A client that computes the same value from the token file knows the
server holds the token; use a fresh random nonce each time. A `hello` without a valid nonce gets an
error and the connection is closed. On the `--control` server the MCP bridge sends a `hello` on every
new connection and sends nothing more to a server that can't prove it holds the token, or when it
can't read a token for the port. The window's agent server (below) doesn't answer `hello`: it signs
in with its own challenge handshake.

Errors come back as `{"id": …, "ok": false, "error": "message"}`. An unknown method's error points
to `control.methods`, which lists the methods the server answers.

A line that is not a JSON object with a string `method` (an HTTP request, text that isn't JSON,
bytes that aren't UTF-8) gets one error reply and the server closes the connection; nothing sent
after it runs. Blank lines are skipped.

The server bounds what a client can hold: 16 connections at once (more get an error line and are
closed), 256 MiB per request line (64 KiB until the connection has shown the token; longer closes
the connection), on the `--control` server 10 seconds from connecting to the first request with the
token (then the connection is closed, whatever it has sent), 64 queued requests (more are
answered `{"ok": false, "error": "busy: …", "state": "not-run"}`), and 10 minutes idle or 30 seconds
per blocked reply write before the socket is closed.

The server waits up to 60 s for the app to answer a request. After that it replies with a timeout, and
`state` tells whether sending the request again is safe:

- `{"id": …, "ok": false, "error": "timeout", "state": "not-run"}`: the app had not started the request.
  It is cancelled and will never run, so sending it again is safe.
- `{"id": …, "ok": false, "error": "timeout", "state": "may-have-run"}`: the app had already started it.
  It may still change the drawing. The server discards the late reply. Wait for the operation
  to finish and check the affected state in the same drawing and space before retrying.
  A `drawing.inspect` summary alone cannot tell you whether a MOVE ran. Pass
  `{"entities": true}` to `drawing.inspect` and compare the affected handles' geometry with
  the original positions. To search beyond the first page, call `engine.execute` with
  `{"command": "entities", "params": {"offset": 0, "limit": 200}}`. Increase `offset` by
  `returned` until you find the handles or reach `count`. Stop on an empty page.
  For a layer change, pass `{"layers": true}` to `drawing.inspect`.
  If you cannot establish that the edit did not run, do not repeat it.

The table below describes top-level control-protocol methods: names for the request's `method`
field. `engine.commands` returns a separate command catalog, not a list of additional methods.

| Method | Params | What it does |
|---|---|---|
| `cmdline.input` | `{text}` | Type a line at the command line exactly like a user. Starts commands by name/alias and answers prompts (points `x,y`, `@dx,dy`, `@d<a`, distances, keywords, empty = Enter). Spaces act as Enter except at text prompts. Put a name with spaces in double quotes (`"Wall Exit",Doors`; wildcards work inside them too; quotes that hold no name, a comma, or a space at either end, or are followed by text other than a comma, are read as typed, as one input, unless they hold a comma or are not closed: then a space inside them ends the input) where these commands ask for one: `-LAYER`, `LAYMCH`, `LAYMRG`, `LAYDEL`, `COPYTOLAYER`, `VPLAYER`, `-PURGE`, `-RENAME` and `SETVAR CLAYER`. |
| `cmdline.script` | `{text}` | Run a multi-line script (like `.scr` files). |
| `cmdline.key` | `{key: "enter"\|"escape"}` | Press Enter or Escape. Replies like `cmdline.input`: the state, `output`, and `error` when Enter was refused. |
| `cmdline.state` | | Current prompt, keywords, accepted input kinds, history tail. |
| `engine.execute` | `{command, params}` | Run any command with JSON parameters. Never opens a dialog. `command` is an alias of this method, with the same parameters and result. |
| `engine.commands` | | Every command: id, label, menu path, shortcut, aliases, params doc, enabled. |
| `drawing.inspect` | `{entities?, layers?, linetypes?, textStyles?, dimStyles?, blocks?, layouts?, limit?}` | Drawing summary (counts by type, extents, numbers of layers/styles/blocks/layouts, current layer, selection, view, undo, and what reading the file left out: `skipped` records by section, `readNotes` in words). `entities: true` adds up to `limit` entities (default 200) with handles and geometry; `layers: true`, `linetypes: true`, `textStyles: true`, `dimStyles: true`, `blocks: true`, `layouts: true` each add that full list. |
| `ui.inspect` | | UI state, canvas rect, view, cursor and snap, performance counters (`uiFrames`, `passIndex` included); `closePrompt`: the drawing a "Save changes?" prompt is asking about (null when none); and actual egui keyboard focus (`focus.id`, `focus.label`, `focus.role`). |
| `ui.elements` | `{label?, role?, focused?}` | Observed toolbar, tab, drafting and layer-palette controls from the latest UI frame. Filters match exactly. Each entry has its real egui `id`, label, role, rectangle `[x,y,width,height]`, enabled/visible/selected state and current focus. |
| `ui.menu.list` / `ui.menu.invoke` | `{command}` | The menu tree; invoke an item like a click (interactive). |
| `ui.pointer` | `{x, y, space?: "world"\|"screen", button?, action?: "click"\|"move"}` | Click in the drawing area (world coordinates by default). Right button = Enter. |
| `ui.click` / `ui.move` | `{x, y, button?, shift?, ctrl?}` | Real egui pointer events in screen points (reach every widget). |
| `ui.drag` | `{x, y, to: [x, y], button?}` | Real press, move and release (drag the command line's top edge, the ViewCube ring…). |
| `ui.key` / `ui.text` | `{key, cmd?, shift?, alt?}` / `{text}` | Synthetic keyboard input. |
| `ui.set` | UiState fields | Show/hide palettes, toolbars, command line, ViewCube…; `theme: "system"\|"light"\|"dark"` (also `engine.execute` with `ui.theme {theme}`); `ui.inspect` reports the theme shown (`theme`: light/dark). `animations: "system"\|"on"\|"off"` (also `ui.animations {animations}`) shows or hides animation effects (dialog and menu fades, smoothed scrolling), `system` following the operating system's setting; `ui.inspect` reports whether they show (`animations`: true/false). `saveFormat: "dxf"\|"dwg"` (also `ui.saveformat {format}`) is the format Save As suggests for new drawings; `saveVersion: "2000"`…`"2018"` (also `ui.saveversion {version}`) the version it saves them in (SAVEAS also takes `version` and `binary` directly). |
| `ui.resize` | `{width, height}` | Resize the window. |
| `ui.focus` | | Activate the native window. Does not assign focus to a widget. |
| `ui.screenshot` | `{path?}` | PNG of the window (needs a presented frame). Bounded: at most 4 queued/in-flight/completed requests, 64 MiB per image and 64 MiB total (completed but undrained images still count), an 8 s deadline, and cancellation when the document or keyboard focus changes while the request is outstanding. A queued request adopts the settled window size when issued. After issue, a change in window size, scale, OS window focus, minimization or occlusion cancels it. Every reply carries `request`; failures include `ok:false,error`. Files are written only after the deadline and identity checks pass. Without `path`, each request gets a unique PNG in a private owner-only per-process directory under the temp dir (created exclusively; an existing symlink is never followed), so concurrent app instances cannot collide; the caller owns those files and should remove them when done. In the web build there is no file system: `path` is ignored and the PNG comes back inline (`pngBase64`, `width`, `height`, `bytes`). |
| `ui.render` | `{path?, width?, height?, fit?, window?, background?, plot_style?}` | Headless render. `fit` (default true) frames the whole drawing; `false` uses the current view; `window` `[[x0, y0], [x1, y1]]` shows just that area (drawing units). `background`: `"dark"` (the canvas; the default without a plot style), `"white"` (the default with one, as a plot prints on paper), `"paper"` or `"#rrggbb"`; colour 7 is drawn white on a dark background and black on a light one, as on a plot. `plot_style`: a plot style table, built-in (`monochrome.ctb` prints every colour black, `grayscale.ctb` grey; `default.ctb`, `default.stb`, `monochrome.stb`) or one the drawing holds; `"none"` (or `""`) draws every object with its own properties, also in a layout whose page setup shows plot styles (without `plot_style` such a layout draws with its table, as on screen). An unknown `background` or `plot_style` is refused. Replies `{pngBase64, width, height, bytes, path?}`. |
| `app.open` / `app.save` / `app.quit` | `{path}` | File operations. |
| `control.methods` | | Every method this server answers: `{method, params, description}`. Headless (`cadcraft-cli mcp`) lists only the methods it serves. |
| `ping` | | Replies `"pong"`. A cheap health check. |

To fit the entire model when opening drawings, call `engine.execute` with
`{"command":"options","params":{"ZOOMONOPEN":1}}` before opening the file.
Use `0` (the default) to restore the saved model view when available. With either value,
a layout keeps its saved sheet view. When the file has no view for that sheet, OPEN
reports `saved_view: false`. The desktop fits the visible content again when it knows
the canvas size, unless you already changed the view.

With the option on, the desktop fits Model at its actual canvas size the
first time it is shown. If no model geometry has bounds after loading references or
repairing the drawing, a usable saved view is kept. Saving writes the current view, so
saving immediately after a fit replaces the previous saved view with the fitted one.
Changing this setting leaves open drawings at their current zoom. NEW uses the template's
starting view. Without one, it fits the model on the first frame. An empty template
still opens on its drawing limits.

To run a command listed by `engine.commands`, put its id in `params.command` and its arguments
in the nested `params.params` object, using `engine.execute` as the top-level method. This
includes `open` and `document.bytes`, and the UI commands in the desktop app's catalog.
`drawing.inspect` is also an engine command, but has an explicit top-level method; a dotted
command id alone does not make it a protocol method.

For example, inspect the drawing and list commands directly, then open a drawing and get its
DXF bytes through `engine.execute` (one request per line):

```json
{"id":2,"method":"drawing.inspect","params":{}}
{"id":3,"method":"engine.commands","params":{}}
{"id":4,"method":"engine.execute","params":{"command":"open","params":{"path":"examples/apartment.dxf"}}}
{"id":5,"method":"engine.execute","params":{"command":"document.bytes","params":{}}}
```

The `open` example assumes the app was started from the repository root; otherwise use a path
to an existing drawing accessible to the app. `document.bytes` defaults to DXF and returns
base64-encoded bytes in the result's `data` field. The `command` alias can be used identically:

```json
{"id":6,"method":"command","params":{"command":"document.bytes","params":{}}}
```

Sending `open` or `document.bytes` as the top-level `method` returns an `unknown method` error:
the protocol dispatches methods explicitly and does not fall through to the command registry.
`app.open` is a top-level convenience method for opening a drawing with `{path}`.

To read selected objects as structured geometry in a single query, execute `entities` with
`selected: true` (a boolean; omitted/false keeps the unfiltered selection behavior):

```json
{"id":7,"method":"engine.execute","params":{"command":"entities","params":{"selected":true,"limit":1000}}}
```

Only selected entities in the active space are returned; an empty selection returns an empty
page. The selection filter combines with `type`, `layer` and `window` before `offset`/`limit`.
The existing response is unchanged: `count` is all matches, `returned` is the page size and
`entities` contains handles, layers and geometry. This query does not change selection, drawing
contents or undo history. `entities` is a command, not a top-level protocol method.

## Check dimension text

Choose **Dimension → Audit** or type `DIMAUDIT` to compare the text
on a drawing with the distances and angles its definition points measure. The check
leaves the drawing, view, selection and undo history alone. **Select and zoom** on a
result switches to its layout and shows that dimension. Hidden objects stay hidden.
Run the check again after editing the drawing or changing the filters.

The same check runs through `engine.execute`, the CLI or the [`audit_dimensions` MCP tool](mcp.md#tools).

```json
{"id":8,"method":"engine.execute","params":{"command":"dimaudit","params":{"tolerance":1,"layers":["DIM*"],"checkChains":true}}}
```

```sh
cadcraft-cli run plan.dwg --cmd 'dimaudit {"tolerance":1,"layers":["DIM*"],"checkChains":true}'
```

By default `checked` counts top-level dimensions in Model and every paper layout,
including hidden layers. Dimensions inside block definitions are outside this scan.
`inBlocks` counts the ones on the chosen layers, so that a clean result is not taken for
a complete one. Use `layout` for one tab and `layers` for any of up to 32 case-insensitive
patterns (`*` matches any run, `?` one character, `#` one digit).

| Result | How to read it |
| --- | --- |
| `flagged` | Numeric overrides that disagree with the geometry. `measured` is the unscaled length or angle in degrees. `expected` applies the dimension's linear factor in this space. `measuredText` uses its style and precision. `shown` is the visible override and `delta` is the absolute difference between `shownValue` and `expected`. |
| `review` | Notes such as `EQ`, suppressed text, ambiguous values and decorated placeholders such as `<> TYP`. An empty override or a plain `<>` uses the measurement and needs no review. `reason` is `units` for foot or inch marks whose unit is not known (see below) and `plane` for a dimension whose plane is tilted or faces down. |
| `nonAssociative` | With `checkAssociativity: true`, dimensions with no attachment that CADCraft can resolve to geometry. A partially attached dimension counts as attached. |
| `chains` | With `checkChains: true`, overall dimensions whose displayed value differs from the sum of their parts. `handle` identifies the overall dimension and `parts` lists up to 128 part handles. Check `partsTruncated` for longer chains. |

`tolerance` is the minimum nonzero difference in primary linear units after scaling.
`angleTolerance` is independent and measured in degrees. Both default to zero and include
the threshold. A label matching the style's rounded measurement passes. For example,
a span of 555 inches formats as `46'-3"`. An override of `46'-4"` differs by one inch
and appears at `tolerance: 1`. A discrepancy can be intentional. Inspect it before editing.

Foot and inch marks are converted to the units of the drawing (`INSUNITS`), so `25.5'` matches
a span of 25.5 in a drawing in feet and `1"` matches 25.4 in millimetres. Engineering and
architectural styles read one unit as an inch in any drawing. With other styles, a marked label
goes to `review` on a layout, when `DIMLFAC` is not 1, and when the drawing is not in inches,
feet, millimetres, centimetres or metres.

Dimensions are measured in plan view, as they are drawn. Ordinates are measured along the world
X and Y axes, so a correct label placed in a turned UCS can appear in `flagged`.

Continued and baseline dimensions have no stored chain ID. The check follows the shortest
unambiguous joined spans from one end of an overall dimension to the other. It requires at
least two numeric parts, matching endpoints, a common line, elevation, scale, layer and
layout. Gaps, tied alternatives and unreadable values can prevent a comparison.
`chainsChecked` counts completed comparisons. Rounding of individual parts can explain
a difference in a chain.

`offset` and `limit` page each list independently (default 200, maximum 500). Each list
has a total (`flaggedCount`, `reviewCount`, `nonAssociativeCount`, `chainCount`).
Set `limit: 0` for counts only. `truncated` means more rows are available. If `incomplete`
is true, inspect `selfCheck` for limits or skips before relying on the totals. The scan
stops at 5 million objects or 100,000 matching dimensions and allows a million chain
candidate visits. Overrides over 4096 bytes go to review. `textTruncated` marks excerpts.

To inspect a finding through automation, pass its own `layout` and `handle` to the
following commands. These commands change the current view and selection.

```json
{"id":9,"method":"engine.execute","params":{"command":"layout.set","params":{"name":"Model"}}}
{"id":10,"method":"engine.execute","params":{"command":"select","params":{"handles":["2F1A"]}}}
{"id":11,"method":"engine.execute","params":{"command":"zoom.object","params":{"handles":["2F1A"]}}}
```

## The agent server

While the ArtCraft Launcher's switch lets agents use CADCraft, the app runs a second server for them
on `127.0.0.1` (Options › AI Agents › Control Port; 0 is any free port) and publishes it in
`agent-connection.json` in the settings folder: `{"version", "pid", "port", "tokenFile", "app"}`.
The token is in `agent-control.token` beside it, kept across launches. This server is the shared one
of the Craft apps (`craft_automation::server`), so it differs from `--control`:

- A connection signs in first, within 10 s: `{"id": 0, "method": "auth.challenge", "params":
  {"clientNonce": "<hex>"}}` answers with `serverNonce` and `serverProof`, the app's proof that it
  holds the token; the client checks it and sends `{"id": 0, "method": "auth", "params": {"proof":
  "<hex>"}}`. Requests after that carry no `token`.
- A request line is at most 1 MiB; a timeout reply says in its `error` whether the request can still
  have run (`timeout: not run` is safe to send again).
- Every request runs inside the agent folders (`docs/mcp.md`): `app.open`, `app.save`, commands that
  read or write files, and the `path` of `ui.render` and `ui.screenshot` are refused outside them.

The methods and replies are the same as below. `ui.inspect` reports the agent link under `agents`:
`port`, `launchFlags` (`--control` manages the connection), `error`, `mcpFlag` and `allowed`.

## Extended data (xdata)

Other applications' extended data travels with an entity (it is read from the file, kept on
copies and written back with an APPID record for each application). `entities` leaves it out
unless asked: `xdata: true` adds an `xdata` object to each entity that has any, by application,
each group as a `[code, value]` pair typed by its code — strings for 1000, 1002 (`{` / `}`),
1003 (a layer name), 1004 (hex) and 1005 (a handle), a point `[x, y, z]` for 1010–1013 (its
1020 and 1030 groups folded in), numbers for 1040–1042, integers for 1070 and 1071. An
application name (or a list of names) instead of `true` keeps only the entities carrying that
application's data and shows just it. `properties` lists every application's data of the
objects it reports.

```json
{"id":8,"method":"engine.execute","params":{"command":"entities","params":{"xdata":"PE_URL","limit":100}}}
{"id":9,"method":"engine.execute","params":{"command":"properties.set","params":{"handles":["2A"],"xdata":{"ACME":[[1000,"D-07"],[1070,3],[1010,[1.5,2.5,0]]],"PE_URL":null}}}}
```

`properties.set` takes the same form: each application named is replaced by the groups given
(their `1001` left out) or removed by `null` (or an empty list); applications not named stay.
Names, codes, value types and ranges, brace nesting and sizes (16,384 groups per object, 255
bytes per string) are checked and a bad `xdata` changes nothing. The applications CADCraft
writes from its own model (`CADCRAFT`, `AcadAnnotative`, the layer transparency and
description applications) can't be set this way, nor can `ACAD` on a dimension, whose `ACAD`
run holds its dimension-style overrides (set those through `textHeight`, `arrowSize` and the
other dimension properties). On a leader the `DSTYLE` list of its `ACAD` run (a `1000 DSTYLE`
group followed by `1002 {`) holds its dimension-style overrides in the same way: `ACAD` data
with such a list is refused and nothing changes, while the rest of a leader's `ACAD` data can
be set and is kept beside the overrides. `ACAD` data on any other object is kept as it is. On a
hatch, `CADCRAFT_HATCH_FROZEN` (the frozen layers it is traced without) may only be given back as
it is: a call that would add, change or remove it is refused. The change is
one undo step, like any other property edit. In AutoLISP the same data is the `-3` group of `entget`, `entmod` and `entmake`
(see [autolisp.md](autolisp.md)).

The MCP server (`cadcraft-cli mcp --connect 127.0.0.1:PORT`) wraps this protocol; headless
(`cadcraft-cli mcp`) it serves the same methods from an in-process session.
MCP tool names are another interface: `execute` maps to `engine.execute`, `list_commands` to
`engine.commands`, and the MCP `open` tool to `app.open`. See [mcp.md](mcp.md).

`ui.key` queues real egui key events; its reply acknowledges the queue. Poll `ui.inspect` or
`ui.elements` for the resulting focus or state before sending the next action. Use Tab and
Shift-Tab to traverse controls and Enter/Space to activate them. The observed registry is not
the operating system's accessibility tree and does not establish physical input or screen-reader
acceptance. Unregistered controls still report their actual focus ID, with a null label/role.

The native host restores layout choices from `workspace-v4.json` and saves changes atomically.
On first use it can read the newest earlier file (`workspace-v3.json` down to `workspace.json`)
without replacing it. The web host likewise
reads the previous panel layout record if its versioned record is absent. Older builds keep
their own saved arrangement, so downgrading and upgrading does not destroy the new layout.
It stores palette/toolset visibility, selected toolset, collapsed groups, command-line history
height and related chrome choices. It does not store drawings, command buffers, dialogs or the
current Start tab. The default directory is `~/Library/Application Support/CADCraft` on macOS,
`%APPDATA%/CADCraft` on Windows, and `$XDG_CONFIG_HOME/cadcraft` or `~/.config/cadcraft` elsewhere.
Set `CADCRAFT_CONFIG_DIR` to a private directory for an isolated profile; an explicitly empty
value disables all settings reads and writes (workspace, logs, autosave, plotters). An invalid, oversized or newer-version file is
reported and left untouched, with persistence disabled for that launch. Repair or move that
file before restarting to resume saving workspace choices.

## Panel docking

Tool Sets, Layers, and Properties can be regrouped, split, floated within the app window, closed, and reopened. The drawing canvas stays visible and cannot be closed or turned into a tab. The document/session view is protected. Layouts, active tabs, panel visibility, and floating rectangles are saved with the app's existing UI preferences. These operations do not edit document contents.

Panel IDs: `toolSets`, `layers`, `properties`, `externalReferences`, `textStyles`. The protected center is `canvas`.

`ui.dock` accepts `operation`; basic per-panel operations also require `panel`. The advanced `resizeSplit` operation below uses a split `path` instead of a panel. Basic operations are `open`, `close`, `activate`, `float` (with finite positive `rect: [x, y, width, height]`), or `move` (with `target` and `zone: center|tab|left|right|top|bottom|above|below`, default `center`). Center and tab group with the target; side zones split beside it; above and below add a group in a floating window. `open` and `activate` show a hidden panel at its last place and select it. `ui.dock.reset` restores the default arrangement. Invalid moves return an error without changing the layout.

The QuickCalc palette (`quickCalc`) is not part of the default arrangement. Typed `QUICKCALC`/`QC`
and `ui.panel.quickcalc` explicitly open and activate it: it floats the first time and later
reopens at its saved location. **Window > QuickCalc** and **Ctrl/Cmd+8** invoke
`ui.toggle.quickcalc` instead, closing the panel when present and reopening it otherwise.
The shortcut also works with text-field focus. Toggling preserves the running drawing command
and pending command-line input. The expression, history and calculator variables survive
closing/reopening within the same session; they are not saved across application restarts.

The External References palette (`externalReferences`) is not part of the default arrangement
either. Typed `XREF`/`XR` opens and activates it. **Window > Reference Manager** (also
`ui.menu.invoke` with `xref`) opens it too, but closes it when it is present, as Window >
QuickCalc does; closing leaves the running command and command-line input alone. `xref` with
JSON parameters lists the references and never opens or closes the palette.

The Text Style Manager (`textStyles`) is an on-demand palette. Typed `STYLE`/`ST`,
**Window > Text Style Manager**, and `ui.panel.textstyles` raise the same panel in an active drawing.
It can remain open alongside the drawing, float on another monitor where the host supports
native floating windows, and be resized independently. Hiding it retains pending edits to the
selected style in the same drawing; changing drawings discards them. `style` with JSON parameters
continues to edit text styles through the engine, without opening a window. The explicit
`ui.panel.textstyles` command with `{}` returns an error on the Start tab, while opening a drawing,
or without a drawing; only typed or menu invocations can open the fallback dialog there.

Invoke these UI commands through `engine.execute`, for example `{"command":"ui.dock","params":{"operation":"float","panel":"layers","rect":[100,100,320,440]}}`.

Advanced `ui.dock` operations use the same validated transaction as pointer gestures:
`moveFloating` updates `rect`, `resizeSplit` accepts a boolean child `path` and
`size` (`{"Ratio":0.5}`, `{"FixedFirst":280}`, or `{"FixedSecond":280}`),
`setStackOpen` takes `open`, and `resizeStack` takes a point `height` or null.
A center or tab `move` can include `before` (panel ID or null to append) for tab order.
The equivalent `{"action": ...}` form accepts a serialized shared docking action;
this is also the form emitted by the renderer, and it takes every action of craft-ui's docking, group, column and window moves included. Protected-canvas and app-specific panel
rules apply equally to both forms.

## Command-line replies

The app and the headless session reply with the same fields.

`cmdline.state`, `cmdline.key` and `cmdline.input` return the command-line state:

| Field | Value |
|---|---|
| `prompt` | The prompt text (`"Command:"` when idle). |
| `running` | The id of the running command, or `null`. |
| `keywords` | The current prompt's options. |
| `accept` | The kinds of input the current prompt accepts, or `null` when idle. |
| `buffer` | Text typed in the command line but not yet submitted (always `""` headless). |
| `history` | The last 20 history lines. |
| `historyExpanded` | Whether the history is expanded (always `false` headless). |

`cmdline.input` adds:

- `output`: the history lines the input added. This includes the error message when the line was refused.
- `error`: the error message, only when the line was refused: an unknown command, or an input the running command refused. A running command asks again and takes the next input of the line, so it may have ended all the same: check `running` before you send the line again. The input may be one inside a script the line started (`SCRIPT`, or a LISP routine that runs one before the reply is sent), not the submitted line: the line itself was taken, and the script may have changed the drawing, so do not send it again on `error` alone. The app works a long LISP routine out over the next frames, so its reply to the line is provisional: it does not say whether the command accepted the routine's value. A refusal that comes then, of the value or of a script the routine runs, is never in `error`. If a `cmdline.input`, `cmdline.script` or `cmdline.key` Enter request comes next and settles the routine, that reply's `output` has the refusal (still not `error`). Other requests can settle it too, such as a `ui.pointer` click, but their replies have no `output`: look in the `history` (`state.history` in a `ui.pointer` reply). If the frames emitted the refusal before the next request, it is in no `output`, only in the `history`, which holds just the last 20 lines, so later lines push it out. After a LISP value that may still be running, read `running` and `prompt` from the state rather than expecting a refusal in a reply. Many prompts still report a refusal only in `output`, or not at all, so a reply without `error` does not prove that the input was accepted.

A refused line still replies `"ok": true`, because the text was typed. Check `error`.

`app.open` without a string `path` fails with `"missing path"` before any command runs.

## Interface language

Select a language with `engine.execute` and the UI command `ui.language`:

```json
{"id":1,"method":"engine.execute","params":{"command":"ui.language","params":{"lang":"uk"}}}
```

Supported values are `auto`, `en`, `uk`, `pt-BR`, `de`, `es`, `cs`, `ru`, `fr`, `zh`, `zh-TW`, `it`, `ko`, `sv`, `ar`, `hu`, `tr`, `bs`, `el`, `ka`, `ta`, `nl`, `pt-PT` and `bn`.
Chinese needs an installed CJK font, Arabic an installed Arabic font, Tamil an installed Tamil font
or the `Taml` face from craft-fonts, Bangla an installed Bangla font or the `Beng` face; Korean needs a font covering the Korean interface from the
optional craft-fonts input or the operating system; Georgian needs the `Geor` face from craft-fonts (an installed font
does not count). Without a suitable font, the saved choice is
retained and the result's `shown` is `en`. `ui.set` also accepts
`{"interfaceLanguage":"uk"}`; `ui.inspect` reports the saved choice in its UI state.
Invalid choices leave the current language unchanged. Menus, command labels and prompt text
returned by the control channel retain their English source text. See [localization.md](localization.md).

## 3D mouse

The 3D Mouse settings (Tools ▸ 3D Mouse…) are read and changed with the UI command `ui.spacemouse`,
through `engine.execute`. Without parameters it opens the dialog; either way it replies with the
settings, the device `status`, `device` and `detail`, and `highestButton` (the highest button number
the device has reported this session, 0 before any press).

```json
{"id":1,"method":"engine.execute","params":{"command":"ui.spacemouse","params":{"settings":{
  "enabled": true, "panSpeed": 0.8, "zoomSpeed": 1.6, "reverseZoom": false,
  "invertPanX": false, "invertPanY": false,
  "buttons": {
    "1": {"command": "zoom", "params": {"mode": "extents"}},
    "2": {"command": "ui.spacemouse.calibrate"},
    "3": {"command": "undo"}
  }}}}}
```

`settings` replaces all the settings: a field left out gets its default, and the update is refused
as a whole (`ok: false`, nothing changes) if any part is invalid. This includes `buttons`: a call
that omits `buttons` resets the bindings to their defaults, so send the current table to keep
custom bindings. Sensitivities are 0.1 to 3.0.
`buttons` is the complete table of device buttons, numbered from 1 up to 32 as in the dialog's
Buttons section. A button that is missing or `null` does nothing, and `"buttons": {}` clears them
all. The defaults are button 1 = `zoom` with `{"mode": "extents"}` and button 2 =
`ui.spacemouse.calibrate`, what the buttons did before they were configurable.

A binding is `{command, params?}`. `command` is the id of an engine command (see `engine.commands`)
or a UI command, case-insensitive; `params` is an optional JSON object of at most 4096 bytes and 8
levels. Without `params` (or with `{}`) a press starts the command as a menu or toolbar click would:
Close, Close All and Save ask about unsaved changes first, and interactive commands such as `line`
begin their prompts. With `params` a press is a programmatic call that runs the command with exactly
those parameters, as `engine.execute` would. Either way an error appears on the status line. A
binding cannot run the 3D mouse settings or navigation (`ui.spacemouse`,
`ui.spacemouse.navigate`), `ui.quit`, `ui.noop` or the recent-file commands (`ui.recent.*`, including
`ui.recent.clear`). Presses run only while `enabled` is on and the app
could navigate (window focused, no dialog or popup open, a drawing shown, not on the start tab). The
exception is a button bound to `ui.spacemouse.calibrate`, which skips that whole check: it also works
while a dialog is open, the window is unfocused, the start tab is showing or `enabled` is off. When
several buttons are pressed together, a press does nothing once an earlier one has opened an
unsaved-changes prompt or a dialog, calibrate excepted. The Calibrate button of the dialog and the `ui.spacemouse.calibrate` command do not depend on the table,
so clearing every binding never removes recalibration.

Settings other than the defaults are saved with the interface preferences.
