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

## AutoLISP object model (`vla-`, `vlax-` functions)

The everyday part of the object model (#2997), so routines that read and change drawings through
the object functions run here. It follows Autodesk's public AutoLISP/ActiveX reference: the
[property-handling functions](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-656BFB33-0F62-42BF-A211-20C481C946A9.htm),
[method invocation](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-BE140F3B-7FA8-47A5-B90E-A97CBFDF7502.htm),
[object handling](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-1197B695-C73C-4B4D-AD5D-8F8EB64FB253.htm),
[`vlax-ename->vla-object`](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-BD451263-76D5-4A93-B50A-3C27E89A0AD4.htm),
[`vlax-for`](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-9CB1C7DD-7E25-4F8C-8858-D79FEC043BEC.htm),
[safearrays](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP/files/GUID-FF4F04CC-9DEF-41C7-8C8A-20635DE22A41.htm),
[`vlax-3D-point`](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-4C3B6017-BA57-451D-8CF8-C8539E9517F6.htm)
and [`vlax-safearray-fill`](https://help.autodesk.com/cloudhelp/2027/ENU/AutoCAD-AutoLISP-Reference/files/GUID-7C2331B4-1A4D-40FF-B59A-D35F7942936B.htm).
(Autodesk documents ActiveX as Windows-only; CADCraft runs these functions on every platform.)

- **Objects:** `vlax-get-acad-object`, `vla-get-ActiveDocument`, `vlax-ename->vla-object`,
  `vlax-vla-object->ename`, `vlax-release-object`, `vlax-object-released-p`, `vlax-erased-p`,
  `vla-ObjectIDToObject`, `vla-get-ObjectID`, `vla-get-OwnerID`, `vla-get-ModelSpace`,
  `vla-get-PaperSpace`, `vla-get-Count`, `vla-Item` (0-based), `vlax-typeinfo-available-p`.
- **Generic access:** `vlax-get-property`, `vlax-put-property`, `vlax-invoke-method`,
  `vlax-property-available-p`, `vlax-method-applicable-p`, `vlax-dump-object`. Any `vla-get-X` and
  `vla-put-X` name this subset has works directly, also through `mapcar`, `apply`, `function` and
  callbacks. The methods are `vla-Regen`, `vla-ObjectIDToObject` and `vla-Item`; a bare property
  name such as `vla-Layer` is not a function (read it with `vla-get-Layer`). An unknown `vla-`
  name is not a function here: calling it is "no function definition". Resolving a `vla-` name binds no variable, so `boundp` is nil for it unless the routine has set
  a variable of that name (`boundp` asks only about variables). This subset has no `fboundp`.
- **Properties:** `Handle`, `ObjectID`, `OwnerID`, `Layer`, `Linetype`, `Color`, `Center`,
  `InsertionPoint`, `StartPoint`, `EndPoint`, `Radius`, `Height` and `TextString` (of a TEXT).
  Point properties are WCS (as `entget` gives them) and return a variant of a three-double
  safearray; a put takes that variant or a list of two or three numbers. The drawing leaves out a
  group that holds its default, so `Color` reads 256 (ByLayer) and `Linetype` "BYLAYER" when the
  entity's list gives neither. `Rotation`, `Thickness`, `Normal` and the text of an MTEXT are not
  properties here (a follow-up): a get, a put or `vlax-property-available-p` of `Rotation`,
  `Thickness` or `Normal` is the same error or nil as for any name that is no property; `TextString`
  on an MTEXT is reported as not available for this object. The entity is not touched. Putting a
  `Color` index replaces a true colour the entity had. Layer and linetype names compare without
  regard to case. A linetype the drawing has not loaded (the built-in BYLAYER, BYBLOCK and
  CONTINUOUS aside) and an empty layer name are refused before the entity is touched. A colour or linetype the entity's list does not carry yet is inserted right after
  its layer group, inside the entity's common part, because a group placed after the subclass
  marker is not read back (storytold/cadcraft#3964); the read-back after a put checks that the
  drawing kept the value. A value the drawing would turn into another one is refused before the
  entity is touched: a number that is not finite, a `Radius` or `Height` of zero or less, a
  `Height` below 1e-9 (the smallest the reader keeps), a `Color` outside 0 to 256, a layer name the
  drawing would refuse (`layer.new` does: empty, over 255 characters, control or reserved characters). `vla-put-Layer`
  with a layer the drawing does not have makes the layer, as `entmod` does (AutoCAD raises an
  error); the new layer is undone with the put. `vlax-property-available-p` takes the optional
  third argument: with it true, the property must also be one that can be changed, and the entity one a put does not refuse. An entity in a
  block definition is in the drawing (it is not erased, and its properties read); it has no owner
  collection here, so `vla-get-OwnerID` raises "the object is in a block definition", and a put raises
  an error that names the block definition (the entity is not changed: `entmod` reaches model space and layouts only).
- **Writes:** a put changes the entity through the same path as `entmod` (validation, the drawing
  change, and the undo of the routine or command it runs in). A put on an entity on a locked layer
  raises "the object is on a locked layer"; `entmod` itself does not refuse locked layers, so
  this check is specific to `vla-put`.
- **Read-back:** after the change, a put reads the property back. If the drawing does not keep
  the value, the put raises "the object's X could not be changed". That is an error, not a
  success, and the entity is put back as it was, so a refused put changes nothing (a justified
  text keeps its own insertion point in group 11: the drawing moves that one, so a put of its
  `InsertionPoint` that the drawing would not keep is refused).
- **What a put cannot carry:** the put goes through the entity's list, so an entity that holds
  what a list cannot say is refused before it is changed: a dimension with overrides, an image,
  a named plot style, and any kind whose list does not rebuild the entity (a 3D polyline, a
  region: `entmod` cannot change them either) raise "the object holds data an entity list cannot
  carry". A hatch is not refused: a put keeps its links to its boundary, as `entmod` does.
  `entmod` keeps an annotative object's scales and the positions kept for them, a block reference's
  attributes and a leader's style overrides. Attributes stay where they are when a block reference's
  `InsertionPoint` is put, as for `entmod`; this subset does not move them with the reference.
- **Errors:** an erased entity raises "the object has been erased" (for a read or a put); a
  released object raises "the object has been released". The Autodesk reference does not state
  these wordings, so the text is CADCraft's.
- **Release:** `vlax-release-object` releases the object reference it is given, not the entity.
  Another reference to the same entity, obtained later with `vlax-ename->vla-object` or
  `vla-ObjectIDToObject`, is usable, and `vlax-object-released-p` is nil for it. Two references
  obtained separately stay independent, and both are the same object for `equal`. The session
  keeps the number of each released reference, so a release counts against the run's memory
  budget like text does: a loop that makes and releases references stops with "out of memory". The session keeps at most about a million ObjectIDs and as many released references, and then refuses more. The text a `vla-get-` function returns counts like any function's result.
- **Vlax-for:** `(vlax-for item collection expr...)` runs `foreach` over a collection's objects
  (through CADCraft's own helper `cadcraft-vla-collection->list`, which is not a `vla-` name). The
  form calls the global `foreach` and that helper by name, so a routine that redefines either with
  `defun` breaks `vlax-for`.
- **Safearrays and variants:** `vlax-make-safearray`, `vlax-safearray-fill` (fills in place),
  `vlax-safearray->list`, `vlax-safearray-get-element`, `vlax-safearray-put-element`,
  `vlax-safearray-get-u-bound`, `vlax-safearray-get-l-bound`, `vlax-make-variant`,
  `vlax-variant-value`, `vlax-3d-point`, and the `vlax-vbInteger`, `vlax-vbDouble`, `vlax-vbString`,
  `vlax-vbLong`, `vlax-vbObject` and `vlax-vbVariant` type constants. A new array is filled with zero for the
  numeric types (`vlax-vbInteger`, `vlax-vbLong`, `vlax-vbDouble`), with "" for `vlax-vbString`, and with nil for
  objects and variants; any other type code is refused ("invalid safearray type"). The elements
  are not checked against the array's type. One-dimensional safearrays only: a second dimension
  is refused ("only one-dimensional safearrays are supported here"). A safearray's elements, and
  each variant (`vlax-make-variant`, and the point variants `vlax-3d-point` and the point
  properties return), and each ObjectID given out, count against the run's memory budget, as the
  text a routine makes does: a loop of large safearrays, of variants or of new ObjectIDs stops with
  "out of memory". Listing a collection (`vla-Item`, `vla-get-Count`, `vlax-for`) counts its
  entities as work for the step limit. A safearray cannot hold itself
  (directly, or through a variant, a list, a function body or another safearray):
  `vlax-safearray-put-element` and `vlax-safearray-fill` refuse it, so no cycle is made. The check
  visits each object once (the list given to `vlax-safearray-fill` is checked as one value),
  counts the nodes it visits as work for the interpreter's step limit, and refuses a structure of
  more than about a million nodes ("too large to check for a cycle"). Freeing a chain of
  variants, safearrays or lists any length long, and looking through a chain of variants for a
  safearray or a point, are done without recursion; printing cuts a deep value at a fixed depth.
- **ObjectIDs are local to the session and the drawing.** AutoCAD's ObjectIDs are its own
  numbers; CADCraft counts from 1 as each object is first asked for, and never reuses a number
  (a session keeps at most 1,048,576 of them, and after that a new object is refused with "no more ObjectIDs are available in this session"; the "out of memory" error is the run's own memory budget). `vla-ObjectIDToObject` takes such a number
  back to the object, in the drawing the number was given for; in another drawing it raises "no
  object has ObjectID".
- **PaperSpace is the current layout's paper space, not every layout's.** This is CADCraft's
  choice: `vla-get-PaperSpace` lists the entities of the layout the session is on (`layout.set`),
  and its `Count` and an entity's `OwnerID` follow that (the tab being displayed, also while a
  viewport is active). On the Model tab, it is the drawing's active layout. An entity on another layout has no owner collection here, so `vla-get-OwnerID` raises
  "the object is on a layout that is not the current one". The reference does not state this rule.
  A paper space ObjectID belongs to its layout (it is keyed by the layout's name): after a switch
  to another layout it does not resolve to that layout's PaperSpace, and `vla-ObjectIDToObject`
  raises "the layout of this object is not the current one". Two layouts' PaperSpace objects
  compare equal but have different ObjectIDs.
- **References follow handles, as enames do.** A reference or an ObjectID names an entity by its
  handle. The drawing does not give out again the handle of an entity an undo took away, so an old
  reference, ename or ObjectID to that entity never finds a later entity: a read or a put through
  the reference raises "the object has been erased", `vla-ObjectIDToObject` raises "no object has
  ObjectID", and `entget` of the ename is nil. A redo brings the entity back with its handle, and the
  saved reference is then live again. The object model adds no identity of its own on top of the
  drawing's.
- **Not here:** COM to other programs (`vla-GetInterfaceObject`, `vlax-get-or-create-object`)
  and the list-returning `vlax-get`/`vlax-put`/`vlax-invoke`. Text styles, blocks and attributes
  (`vla-GetAttributes`, `vla-Delete`, `vla-Move`, `vla-CopyObjects`, `vla-get-TextStyles`) follow
  in a second change.
- **Regen:** `vla-Regen` on the document refreshes the drawing; CADCraft redraws as it changes,
  so it changes nothing else.

## Testing against the corpus

The AutoLISP conformance corpus (#648) lives in its own repository. Point `CADCRAFT_LISP_CORPUS`
at it and run `cargo test -p cadcraft-engine --test it lisp_corpus::`; without the variable the test
says it was skipped.
