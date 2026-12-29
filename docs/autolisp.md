# AutoLISP

CADCraft runs AutoLISP routines (`.lsp` files). What is here and what is not yet:
[gaps.md](gaps.md) (E1).

## Loading and running

- **APPLOAD** (Tools > Load Application…, alias `AP`) opens the Load Application dialog to load a
  `.lsp` file (with a file browser starting in the last-used folder, kept in preferences), inspect
  the `c:` commands defined in the active drawing, and manage the **Startup Suite**. With
  `FILEDIA` set to 0, or via **`-APPLOAD`**, it prompts for the file path on the command line. A
  loaded file runs interactively so a routine that asks for a point waits for it. The web has no
  file system, so APPLOAD says to drop the `.lsp` file on the window and loads it from its
  contents. Only plain-text `.lsp` files are loaded; compiled add-ons (`.fas`, `.vlx`, `.arx`,
  `.dll`) and other formats are refused with an explanation.
- **`(load "name")`** loads a file by path, with `.lsp` added when the name has none. A file
  APPLOAD loaded is found again by its name, also on the web where there is no file system.
- **`(defun c:NAME …)`** defines a command: type `NAME` at the command line. Built-in commands
  keep their names.
- **A shortcut for a command.** Tools ▸ Customize ▸ Keyboard Shortcuts... lists the commands the
  drawing's LISP defines and gives them keys (JSON: `ui.shortcuts {"set": {"c:name": "F4"}}`). The
  shortcut is kept with the preferences; in a drawing that does not define the command, the key only
  says so. To have it in every drawing, load the file at startup.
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
  `appload {startup: "list" | "add" | "remove" | "clear", path?}` manages the Startup Suite
  headlessly (persisted to `<settings>/startup-suite.json` in the desktop app and `cadcraft-cli
  run` when a settings folder is active; in-memory only when no settings folder is attached, such
  as `--config-dir=` or an isolated headless `cadcraft-cli mcp` session).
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
- every `.lsp` file listed in the **Startup Suite** (`<settings>/startup-suite.json`), in list
  order, into every drawing opened or created (in the desktop app and in headless `cadcraft-cli
  run` when a settings folder is active; pass `--config-dir=` to `cadcraft-cli run` to disable it,
  and note that `cadcraft-cli run` loads only the Startup Suite, not `acad.lsp`/`acaddoc.lsp`, so
  relative `(load ...)` calls in user scripts continue to resolve from the working folder);
- then `S::STARTUP`, when any of them define it.

They wait while a command is waiting for input, and LISP files named at launch wait with them. When
CADCraft is started with a drawing, the startup files wait for it: they load into that drawing once it
has been read, rather than into the blank drawing shown meanwhile. A drawing you make or open
yourself before then is the first drawing, and takes `acad.lsp`.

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
- **Geometry:** `polar distance angle inters trans` (`trans` between the WCS (0), the current UCS (1), display coordinates (2, 3: the WCS in a plan view) and an object's OCS (an entity name or an extrusion direction); `getpoint` and friends answer in the current UCS and `command` takes UCS points, while entity lists stay in world coordinates, except that a circle, arc, solid or trace in a tilted plane lists group 10 to 13 in that plane's own coordinates, with its normal in group 210 (an arc's groups 50 and 51 are angles in that plane too; one facing straight down also lists its centre, its normal and its angles that way, as a saved file has them))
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
  `"M=text"` returns the text with its DIESEL expressions (`$(getvar,clayer)`) evaluated. A mistake
  is marked in the text: `$?` (a missing parenthesis or quote), `$(name,??)` (wrong arguments),
  `$(name)??` (no such function) or `$(++)` (the text or its value is over 16 KiB, or it calls too much). On the web the clock (`$(getvar,date)`,
  `$(edtime,0,...)`) is not available and gives the mark for wrong arguments.
- **Files and folders:** `vl-file-copy` (never over an existing file; appends with its third
  argument) `vl-file-delete vl-file-rename vl-file-size vl-file-systime` (local time: 7 elements on Windows,
  8 with milliseconds elsewhere) `vl-file-directory-p vl-directory-files` (sorted) `vl-mkdir`. On the web, where there is no
  file system, they answer nil.
- **Environment:** `getenv setenv`. What `setenv` sets lasts while CADCraft runs; `getenv` falls
  back to the operating system's variables. Under [automation roots](mcp.md#confining-file-access)
  `getenv` never reads the system: it answers only what `setenv` set under them in the same
  session, else nil. Those values are kept apart from the ones set without roots and last as long as
  that session.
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

`entmake` and `entmod` take a group 6 linetype only when it is ByLayer, ByBlock or a linetype
the drawing has, and answer nil otherwise: load a linetype before naming it. This includes
`(entmake (entget e))` of an entity whose linetype the drawing has no record of. `entmod` still
takes a list that keeps the entity's current linetype.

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
the rest of a leader's `ACAD` data can be set and is kept. On a hatch, `entmod` answers nil
to a `-3` group that would add, change or remove `CADCRAFT_HATCH_FROZEN` (the frozen layers it
is traced without). A hatch's list holds its pattern lines (group 78 and the 53, 43 to 46, 79
and 49 groups after it) as they are drawn, at the scale and angle of the list. `entmod` of a
list that still holds the hatch's own lines keeps the hatch's pattern, so a new scale (41) or
angle (52) changes the drawn lines and another pattern name (2) takes that pattern's lines, as
HATCHEDIT does (a name that no library, loaded file or other hatch of the drawing defines is a
new name for the hatch's lines); a list with other lines, and any list given to `entmake`, is
drawn with the lines it holds. After such a change the hatch is written with other lines than
the list has, so call `entget` again before the next `entmod` of that hatch: given the old list
once more, `entmod` draws the lines in it. A hatch's list doesn't hold the objects its loops
were made from, so `entmod` keeps them while the list leaves the hatch associative (71), every
loop with its outline and role (92) and the elevation it had; a list that changes any of those
leaves the hatch not associative. A hatch made by `entmake` is not associative either. A
multileader's list names no multileader style, text style or block and holds no attribute
values, so `entmod` keeps the ones the multileader has. It returns nil if the list supplies a
handle (340, 341, 343 or 344) that `entget` did not give, turns on block content (296), or
supplies a block attribute value (302). The 302 that opens a leader is valid. `entmod` also
returns nil if the list leaves a context, leader or leader line open or closes one without
opening it (301, 303 or 305, respectively). `(regapp "APP")` returns the name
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
angle that is beyond ±85° (STYLE's limits) once it is wrapped to -180° to 180° (a slant of 345°,
as a file may hold it, is -15°, and the style keeps -15°; the list returned is the one given,
and any whole number of turns is wrapped, so a number typed in degrees by mistake is read as
radians), or a value that isn't finite; a number in group 2, 3 or 4 or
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
are listed as a DXF file of the drawing holds them, pointers as entity names, group 5 (105 for a DIMSTYLE) as the
object's own name, and the angles of a text style, view or viewport in radians, as `entmake` reads them. Versions up to
0.22.1 listed these records' groups 50 and 51 (a text style's oblique angle, a view's twist, a
viewport's snap and twist angles) in degrees as the file holds them, so a script written for
that output reads a 30° twist as 0.52 now. To run on both, convert degrees with
`(* a (/ pi 180.0))` where the list is the old one, which a script can tell by reading a record
whose angle it knows (a view it made with `entmake`, say). Other records are listed as before. An object read from a file keeps that file's handle as its name, so
`(handent "112C")` with a layer's handle from the file finds it; one the file didn't have gets a
name of its own (from `7F00000000000000` up). The names of table records, blocks, the named
object dictionary and its dictionaries' entries stay the same while the drawing is open, also
when it changes; an object deeper down (an entry of a dictionary inside those) keeps its name
only until the drawing changes, after which the old name finds nothing. These lists are read-only for now: `entmod` doesn't take them, and `entmake` takes only a STYLE list (above), not another table record.

## Testing against the corpus

The AutoLISP conformance corpus (#648) lives in its own repository. Point `CADCRAFT_LISP_CORPUS`
at it and run `cargo test -p cadcraft-engine --test it lisp_corpus::`; without the variable the test
says it was skipped.
