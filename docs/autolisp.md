# AutoLISP

CADCraft runs AutoLISP routines (`.lsp` files). What is here and what is not yet:
[gaps.md](gaps.md) (E1).

## Loading and running

- **APPLOAD** (Tools > Load Application…, alias `AP`) opens a file browser filtered to `.lsp`
  files, starting in the folder the last one came from (kept in the preferences), and runs the
  chosen file. Cancelling the browser does nothing. A picked file loads as a typed name does, so a
  routine it starts that asks for a point waits for it. A desktop without a file browser asks for
  the name on the command line; the web has no file system, so it says to drop the `.lsp` file on
  the window and loads it from its contents. Only `.lsp` files are loaded; anything else is
  refused.
- **`(load "name")`** loads a file by path, with `.lsp` added when the name has none. A file
  APPLOAD loaded is found again by its name, also on the web where there is no file system.
- **`(defun c:NAME …)`** defines a command: type `NAME` at the command line. Built-in commands
  keep their names.
- **At the command line**, `(expression)` evaluates and shows the value, and `!variable` shows a
  variable. Space types a space while a `(...)` expression is open, and Space or Enter after its
  closing parenthesis evaluates it. Typed at a command's prompt (not a free-text one), an
  expression's value answers it: `CIRCLE 0,0 (* 2 r)`. The prompt waits for that value: one that
  takes more than 20 million steps (its callbacks included) stops with an error, so run long
  routines at `Command:` instead. In the window the expression runs a slice per frame, and Esc
  stops it together with the command it was typed in; anything else typed or clicked meanwhile
  comes after its value. Without a window (scripts, MCP, the CLI) it runs to its end first.
- **Programmatically** (scripts, the control channel, MCP, the CLI): `lisp {code, inputs?}` and
  `appload {path} | {name, text | data}` run to the end and return `{value, output, error?}`.
  `appload` also returns `commands`, the `c:` commands the file defined, and a JSON call never
  opens a file dialog. `inputs` answer `get…` calls in order (numbers, strings, `[x, y]` points);
  a call with none left gets nil. `getangle` and `getorient` read an input as the same answer at
  their prompt and return radians: `45` is 45 typed (in AUNITS), `"0.5r"` and `"50g"` carry their
  unit, a point is a point picked, `null` is Enter. A string is that text typed: `""` is Enter,
  and coordinates (`"1,1"`, `"@1,1"`, `"1<45"`) are a point in the current UCS. An input they
  refuse is reported in `output` and the next one is taken.

### At startup

CADCraft loads LISP from its **support folder**, `support` in the settings folder (on Windows
`%APPDATA%\CADCraft\support`, on macOS `~/Library/Application Support/CADCraft/support`, on
Linux `~/.config/cadcraft/support`; created at first start):

- `acad.lsp` once per session, into the first drawing; with `ACADLSPASDOC` set to 1, into every
  drawing;
- `acaddoc.lsp` into every drawing opened or created;
- then `S::STARTUP`, when they define it.

`(autoload "file" '("CMD1" "CMD2"))` in a startup file makes `CMD1` and `CMD2` commands that load
`file` (from the support folder too) the first time they are typed. Startup files run to the end
without asking for input. A drawing's own folder is never searched: an `acaddoc.lsp` that came
with a downloaded drawing does not run.

Each drawing has its own variables and functions. A routine is one undo step, whatever commands
it runs. A routine that waits for input (`getpoint`, `pause`) lets the window work meanwhile;
Esc stops it with "Function cancelled", which `*error*` receives. A long loop runs a slice per
frame, so the window stays live and Esc stops it too, also inside a function that `vl-sort`,
`vl-remove-if`, `vl-remove-if-not`, `vl-member-if`, `vl-every` or `vl-some` calls.

A script (SCRIPT, `cadcraft-cli run --script`, the control channel's and MCP's `script`) lets a
routine it starts or answers run on to its end, or to the input it waits for, before it gives its
next input, since that input answers the routine or comes after it. The headless MCP server
(`cadcraft-cli mcp`), which has no frames, runs a routine typed at its command line on the same
way. Nothing can stop such a routine by hand, so one that takes more than 500 million steps stops
with an error, as a programmatic call does. In the window, a script holds the window until it
ends, its routines included.

### DCL dialogs

`(load_dialog "name")` loads a DCL file under the same file-access rules as `load`. A rejected
file returns a negative integer; exhausting the run's text budget raises a Lisp error. Neither
adds a handle. `new_dialog`
prepares one definition, `start_dialog` shows it, and `action_tile`, `get_tile`, `set_tile` and
`mode_tile` run its actions and read or change its tiles: mode 0 enables a tile, 1 disables it,
and 2, 3 and 4 focus, select or highlight it. A tile the file declares `is_enabled = false;`
starts disabled, as do its children, until `mode_tile` enables it.

While a form is showing it owns the drawing input. Other app windows are drawn disabled, so
they change neither the drawing, the selection nor the session settings, and they work again
when the form ends. `ssget` still reads a selection a mode or a preselection gives it, but one
that would ask the user to select objects fails with a catchable error — "ssget cannot ask for a
selection while a DCL dialog is active" — instead of waiting for a selection the form cannot
deliver.

A form needs the desktop window. A headless session (the CLI, a headless MCP server, or a Lisp
library caller) refuses `start_dialog` with the catchable error "a dialog needs the CADCraft
desktop window", so a typed line cannot leave an invisible form waiting for input. The script and
blocking-call refusals keep their own messages.

Radio buttons that share one direct parent tile form a group: a radio row or column, or a plain
row or column, boxed or not. One button is on at a time. A button starts on only with the value
`1`; if a file starts more than one on, the last in source order stays on. A keyed parent holds
the selected button's key. `set_tile` on a button with `1` (or `true`) selects it, `0` (or
`false`) clears it, and on the parent's key selects the button that key names. A disabled button
or group takes no change. The desktop draws and operates the buttons; a button's own action runs,
otherwise its group's action runs with `$key` set to the group's key and `$value` to the chosen
button's key.

An image button is drawn like an image tile and can receive a slide through `start_image`,
`slide_image` and `end_image`. A click or a double-click, or Space while it has keyboard focus,
runs its action with `$key`, `$value`, `$x`, `$y` (its position in the tile's picture units, zero
based) and `$reason` (1 for a click or Space, 4 for a double-click). `mode_tile` and a disabled
parent stop it taking input.

The form's default button is the tile with `is_default = true`; without one, it is the standard OK
button (`ok_button`, including the OK inside `ok_only` and the `ok_cancel` family). Enter presses a
focused button, and otherwise presses the default button. Enter on a focused list row selects that
row as a click does, with the same multi-select handling; with `allow_accept = true` it then
presses the default button. In an `edit_box` Enter commits the field; with `allow_accept = true` it
then presses the default button. A `popup_list` or `image_button` with `allow_accept = true` does
the same. A double-click on a list box or image button commits it and presses the default button
only when the tile has `allow_accept = true`, and never in a `multiple_select` list box; without
that it only runs the tile's own action. If the form has no default button, or it is disabled,
Enter does nothing. Escape presses
the tile with `is_cancel = true`, otherwise the
standard cancel button (including the Cancel inside `ok_cancel`), otherwise `ok_only`'s OK; without
a cancel button, or with it disabled, Escape stops the routine as before. An open drop-down takes
its own Enter and Escape first. When a cancel button's action does not close the form, the form
closes with status 0 after the whole action, including any prompt inside it. A status the action
sets itself wins.

A label's `&` marks a keyboard shortcut letter and is not shown: `&Next` shows `Next`, and `&&`
shows one `&`. A lone or trailing `&` before a space stays as written. The marker is hidden for
compatibility only; it installs no keyboard shortcut yet. The stored tile value that Lisp reads
or writes keeps the marker.

An omitted `is_default` or `is_cancel` keeps the standard OK or cancel fallback. An explicit
`is_default = false` or `is_cancel = false` on that standard button opts it out; a file prototype
may inherit the explicit false.

A definition built on others (`name : base { }`) that lists no tiles of its own takes the child
tiles of the first base that has any. When the file lists those tiles, `name` is a cluster like
that base, so `: name { }` cannot refer to it.

A script cannot run while a form waits for a tile: it returns an error that a dialog is waiting
instead of silently discarding its input. A script still answers a callback's own prompts: a
space ends each answer, and only `(getstring T)` takes the rest of the line. Outside a string
answer, a parenthesized form stays one answer, as elsewhere in a script. Scripts run normally
after the form closes. Point modifiers (`from`, `m2p`, point filters, snap overrides, `<angle`)
don't apply while a callback asks for input.

A form sizes to its content, up to the main window less a small margin, and scrolls inside when
the content is bigger. The title bar and frame stay inside the main window, so every control,
including a tall form's exit buttons after scrolling, remains reachable.

A DCL file may end with a DOS end byte (`0x1A`) followed only by spaces, tabs, line ends, NULs or
more end bytes, in an included file too. A backslash before a character that is not one of the
known escapes is kept as written inside a quoted string.

## The language

Integers are 32-bit and wrap as AutoLISP's do; any real makes arithmetic real. A whole number
past that range read from text (source, `read`, `atoi`) or JSON, or made by `fix` or `gcd`, is a
real instead. Variables are dynamically scoped: a function's arguments and its locals (after `/`)
are bound while it runs. Symbols are case-insensitive. Reals print with six significant digits.

Nothing a routine does can crash the program: deep recursion is the error "internal stack limit
reached", malformed source is a reader error, and every built-in checks its arguments.

## Built-in functions

- **Forms:** `quote` `'` `function` `setq` `set` `if` `cond` `while` `repeat` `foreach` `progn`
  `and` `or` `defun` `defun-q` `lambda` `eval` `apply` `mapcar` `load` `autoload` `exit` `quit`
- **Numbers:** `+ - * / rem 1+ 1- abs min max sqrt exp log sin cos atan expt fix float gcd
  logand logior lsh ~ = /= < > <= >= zerop minusp numberp`
- **Lists:** `car cdr` and the `c…r` combinations up to four levels, `cons list append reverse
  length nth last member assoc subst acad_strlsort`, `vl-position vl-remove vl-sort
  vl-remove-if vl-remove-if-not vl-member-if vl-every vl-some vl-list-length vl-consp`
- **Predicates:** `atom listp null not type eq equal boundp vl-symbolp`
- **Strings:** `strcat strlen substr strcase itoa atoi atof chr ascii read wcmatch`,
  `vl-string-search vl-string-subst vl-string-trim vl-string-left-trim vl-string-right-trim
  vl-string-translate vl-string->list vl-list->string vl-prin1-to-string vl-princ-to-string
  vl-symbol-name vl-symbol-value vl-filename-base vl-filename-extension vl-filename-directory`
- **Strings, more:** `vl-string-position vl-string-elt vl-string-mismatch`
- **Numbers, more:** `boole`
- **Geometry:** `polar distance angle inters trans` (`trans` between the WCS (0), the current UCS (1), display coordinates (2, 3: the WCS in a plan view) and an object's OCS (an entity name or an extrusion direction); `getpoint` and friends answer in the current UCS and `command` takes UCS points, while entity lists stay in world coordinates)
- **Curves:** `vlax-curve-getStartParam vlax-curve-getEndParam vlax-curve-getStartPoint
  vlax-curve-getEndPoint vlax-curve-getDistAtParam vlax-curve-getParamAtDist
  vlax-curve-getPointAtParam vlax-curve-getPointAtDist vlax-curve-getParamAtPoint
  vlax-curve-getDistAtPoint vlax-curve-getClosestPointTo vlax-curve-getClosestPointToProjection
  vlax-curve-getFirstDeriv vlax-curve-getSecondDeriv vlax-curve-getArea vlax-curve-isClosed
  vlax-curve-isPeriodic vlax-curve-isPlanar`, on lines, arcs, circles, polylines (2D and 3D),
  ellipses and splines, given by entity name. Parameters are AutoLISP's: a line's is the
  distance along it, an arc's or a circle's the angle, a polyline's the vertex index (plus the
  fraction of the segment after it), an ellipse's or a spline's its own. Ellipses and splines
  are exact too: lengths and areas are integrated along the curve itself, the same lengths
  LENGTHEN measures.
- **Output and files:** `princ prin1 print prompt terpri alert open close read-line write-line
  read-char write-char findfile`
- **Menus and status line:** `grtext` shows nothing (there is no status line or screen-menu box)
  and returns its text. `menucmd` returns nil for menu actions, which have no menu to act on;
  `"M=text"` returns the text, but a DIESEL expression (`$(...)`) is not evaluated yet: it returns
  nil and says so on the command line.
- **Files and folders:** `vl-file-copy` (never over an existing file; appends with its third
  argument) `vl-file-delete vl-file-rename vl-file-size vl-file-systime` (local time: 7 elements on Windows,
  8 with milliseconds elsewhere) `vl-file-directory-p vl-directory-files` (sorted) `vl-mkdir`. On the web, where there is no
  file system, they answer nil.
- **Environment:** `getenv setenv`. What `setenv` sets lasts while CADCraft runs; `getenv` falls
  back to the operating system's variables.
- **Object snaps:** `osnap` (`"_end,_mid"`, the same names as at a prompt), within the aperture.
- **Names:** `getcname` (`"line"` gives `"_LINE"`, `"_line"` gives `"LINE"`), `snvalid`,
  `atoms-family`
- **Errors:** `*error*`, `vl-catch-all-apply vl-catch-all-error-p vl-catch-all-error-message`
- **Drawing:** `command` (also `command-s`, `vl-cmdf`) with `pause`, entity names and `entsel`
  lists at prompts picking one object (a bare name picks at its DXF group 10 point, as in AutoCAD),
  a command left open for the next call, and `(command)` to cancel; `getvar setvar`; `entget entmake entmod entdel entlast
  entnext entupd handent regapp`; `ssget` (modes X, L, P, I, W, C, F, WP, CP, a point, or the user
  selecting; filters with wildcards and `-4` operators) `ssadd ssdel sslength ssname ssmemb
  sssetfirst ssgetfirst`; `tblsearch tblnext` (LAYER, LTYPE, STYLE, BLOCK, DIMSTYLE, APPID);
  `namedobjdict dictsearch dictnext tblobjname`, with `entget` and `handent` of the non-graphic
  objects they reach (table records, dictionaries, layouts and their plot settings); `textbox`
- **Input:** `initget getpoint getcorner getdist getangle getorient getreal getint getstring
  getkword entsel nentsel getfiled`. `getfiled` asks for the name at the command line, as with
  FILEDIA 0 (no dialog opens from LISP): a bare name gets the extension, Enter takes the default
  (nil without one), and unless flag 1 asks for a new file the file must exist. A new-file request
  asks “Replace it? [Yes/No]” before accepting an existing file unless flag 32 is set.
- **Units:** `rtos angtos distof angtof`
- **Angle variables:** `getvar` and `setvar` give and take ANGBASE, SNAPANG, POLARANG, HPANG,
  CHAMFERD and DIMJOGANG in radians, as in AutoCAD; the SETVAR command shows them in degrees.
- **No-ops:** `vl-load-com gc redraw textscr graphscr textpage acad-push-dbmod acad-pop-dbmod`;
  `ver`

Entity lists use the DXF group codes of CADCraft's DXF files: what `entget` returns is what a
DXF file holds for the object, plus `-1` (its name) and `410` (its layout). Angles (groups 50–58)
are in radians, as in AutoCAD, where the file holds degrees; `entmake`, `entmod` and `ssget`
filters take radians too. A block reference's list doesn't hold its attributes, and `entmod` of
it keeps them and their values. `entlast` and `entnext` see every change a routine makes, its
own `entmake`, `entmod` and `entdel` included. `(getvar "HANDSEED")` is the next handle the
drawing gives out, in hex.

Extended data (xdata) is the `-3` group, as in AutoCAD. `(entget ename '("APP" "PE_*"))` adds
`(-3 ("APP" (1000 . "text") (1070 . 3) (1040 . 2.5) (1010 x y z) (1005 . "2A") …) …)` for the
applications whose names match (any case, `wcmatch` wildcards; `'("*")` lists every
application); without the second argument the list holds no xdata. `entmake` puts a list's `-3`
group on the new entity. `entmod` keeps an entity's xdata unless the list has a `-3` group,
which replaces the data of the applications it names and removes one listed with no groups
(`(-3 ("APP"))`); other applications stay. Group codes, values and brace nesting are checked as
in a file (`entmod` and `entmake` answer nil to a bad `-3`). Data the drawing writes from its
own model is refused the same way: `ACAD` on a dimension, and on a leader an `ACAD` run with a
`DSTYLE` list (`(1000 . "DSTYLE") (1002 . "{") …`), which holds the dimension-style overrides;
the rest of a leader's `ACAD` data can be set and is kept. `(regapp "APP")` returns the name
when it is new and nil when the drawing already has that application's xdata (or `regapp`
registered it); saving writes an APPID record for every application with xdata anyway, and
`tblsearch "APPID"` lists them.

`(textbox elist)` gives the smallest box around a TEXT described by an entity list (from `entget`,
or partial with at least group 1): its lower-left and upper-right corners relative to the
insertion point, unrotated and measured as left-justified, around the text as it is drawn
(control codes such as `%%u` included). Groups left out take the current text style and its
height (TEXTSIZE when the style's is 0), width factor and obliquing; a list that is not a TEXT
gives nil.

Block definitions can be read: `(tblsearch "BLOCK" name)` gives the block's first entity in group
-2, `entnext` goes from one entity of a definition to the next (nil after the last) and `entget`
lists them (without a layout, group 410). So a routine can read what a block stores, such as the
text of a dimension's `*D` block. `entmod` and `entdel` don't change a definition's entities.

`entmake` defines blocks: a BLOCK list (2 name, 70 flags, 10 base point, 4 description) begins a
definition, the entities made after it go into the block instead of the drawing, and an ENDBLK
list adds the block (redefining one of the same name) and returns its name. Flag 1 with a `*U`
name makes an anonymous block, named when it ends. A BLOCK while a definition is open, an
xref (flag 4), an invalid name, a block that inserts itself and a block being edited in place
(REFEDIT) return nil. A definition stays open across routines until ENDBLK, but a routine that
fails drops the one it began.

`entmake` of a STYLE list adds a text style and returns the list: 2 name, 70 flags (4 vertical),
40 height, 41 width factor, 50 oblique angle (radians, like every angle in a list), 71 generation
flags (2 backwards, 4 upside down), 3 font file and 4 big font. Without a font file it takes the
typeface of the `ACAD` xdata of a `-3` group (as AutoCAD stores a TrueType style), else the
default font; `AcadAnnotative` xdata in the `-3` group sets the annotative flag. Dimensions that
use the style's name are redrawn, as when STYLE makes it. It returns nil and changes nothing for
a missing group 70 or a name that is empty, invalid or already in use (any case); a shape-file
record (70 bit 1); a height below 0, a width factor not above 0 or above 100, or an oblique
angle beyond ±85° (STYLE's limits), or a value that isn't finite; a number in group 2, 3 or 4 or
text in a numeric group; a `-3` group that is bad or names an application other than `ACAD` and
`AcadAnnotative`; and a drawing that holds 100,000 text styles.

An INSERT in the drawing (not one inside a block definition) has its attributes as records
after it, and `entnext` reaches them: from the block reference to its first ATTRIB, from an
ATTRIB to the next, and from the last one to the SEQEND (group `-2`, its reference's name), then
on to the next main entity or nil. `entget` of an ATTRIB lists its groups with `-2` (its
reference) beside its name (group `-1`). CADCraft keeps no handle of its own for these records (a
DXF file's are the writer's), so their names are not handles: such a name is an entity name
(`type` gives `ENAME`) that no object of any drawing can ever have, printed as the reference's
handle, a dot and a number (`<Entity name: 2a.5>`). `handent` never returns one, and its list has
no group 5. `entmod` of an ATTRIB takes its value (group 1) only, as one undo step, and leaves its
tag, place, flags and properties as they are; any other edit, including one of the layout, owner,
handle or other groups the entity can't set, a `SEQEND` list, `entdel` and `entmake` of one
return nil and change nothing. `entupd` of one returns its name while it holds. A selection set
holds objects of the drawing only: `ssadd`, `ssdel` and `ssmemb` of such a name return nil, and
`command` given one picks nothing. `trans` does not take a record name: the coordinate system
has to be a number, an entity name or an extrusion direction, and a record name is an argument
error. `eq` and `equal` are true only for the same record name, the one a later walk returns
while that record holds, and they are false for another record and for an entity name. A fuzz
distance does not change that result. A name holds while its reference keeps that record in its
place with that tag: erasing the reference (also when OOPS or `entdel` brings it back), ATTSYNC,
-BLOCKREPLACE, opening and closing the Block Editor, Undo, Redo, a change taken back (a
refused or failed command) and a command that puts an earlier drawing back (MOCORO's Undo, a
grip copy's Undo, and the other restores of a saved drawing) end it (erasing another object
does not), and a name that ended names nothing (nil), never another record. A drawing holds at
most 65,536 such names at once; at the limit `entnext` gives no new one (nil) until names end
and make room.

Non-graphic objects (the named object dictionary and its dictionaries, layouts, table records)
are listed as a DXF file of the drawing holds them, pointers as entity names and group 5 (105 for a DIMSTYLE) as the
object's own name. An object read from a file keeps that file's handle as its name, so
`(handent "112C")` with a layer's handle from the file finds it; one the file didn't have gets a
name of its own (from `7F00000000000000` up). The names of table records, blocks, the named
object dictionary and its dictionaries' entries stay the same while the drawing is open, also
when it changes; an object deeper down (an entry of a dictionary inside those) keeps its name
only until the drawing changes, after which the old name finds nothing. These lists are read-only for now: `entmod` doesn't take them, and `entmake` takes only a STYLE list (above), not another table record.

## Testing against the corpus

The AutoLISP conformance corpus (#648) lives in its own repository. Point `CADCRAFT_LISP_CORPUS`
at it and run `cargo test -p cadcraft-engine --test it lisp_corpus::`; without the variable the test
says it was skipped.
