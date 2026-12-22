 # File-format parity

> **Last reviewed:** 2026-10-10 · **Last updated:** 2026-12-20 · **Change:** minor (preserve dimension links on save. Previously: the corpus baseline: what it records and how to run and update it; previously minor: re-audit against main 9a1c0919: PDFIMPORT (#3419), SHX fonts (#1944), dynamic block reference actions (#3424), proxy graphics, the DIMENSION rows merged into one, raster pyramid, crate locations, io test count; percentages and hours not re-scored; previously: re-audit against main 7cee28580: justification, ATTDEF and CLASS rows; file-test count; previously: an entity's xdata is readable and editable through `entities`, `properties.set` and AutoLISP's `-3` group; previously: R2000 DXF CLASS records without instance counts, so AutoCAD LT 2026 opens them; previously: attribute value edits refresh exported baselines; previously: LAYOUT SAveas writes a layout as a DWT template; previously: re-audit against main 41d9b5e95: acadrust 0.6.5, ACIS data, dynamic block, SCRIPT and SHX rows, io test count; previously: DIMASSOC objects for angular, diametric and radial dimensions) · **Target:** Autodesk AutoCAD 2027

Every format AutoCAD 2027 reads or writes, with CADCraft's support, fidelity and tests. Work
items are in [gaps.md](gaps.md#file-formats); the weighted score feeds
[target-app-parity.md](target-app-parity.md).

**Headline (estimated):** file formats ≈ **30%** of AutoCAD's. Opening the commonest 2D DXF/DWG
drawings works, but saving is lossy: everything CADCraft doesn't model is dropped, and no test
uses a real third-party file. DXF and DWG save at 2000–2018 (2018 by default, #421). Remaining: **≈ 170–280 Opus 5.5 hours**:
≈ 40–60 h for DXF/DWG fidelity (the part that decides beta), ≈ 110–180 h for the other formats
below, and ≈ 20–40 h for 3D exchange formats that wait for 3D modelling.

## How this was measured

- CADCraft: read from `crates/io` (`dxf_read.rs`, `dxf_write.rs`, `pdf.rs`, `pdf_read.rs`,
  `svg.rs`, `svg_read.rs`, `raster.rs`, `tests.rs`) on 2026-10-10 and again on 2026-12-04 (main 9a1c0919, code only). The DXF tag reader and writer (`craft-dxf`) and the DWG conversion (`craft-dwg`) are no longer in this repository: they are craft-libs crates pinned in the root `Cargo.toml`, so their code was not read in this pass. Nothing was run (the measurement pass
  did no builds).
- AutoCAD: the formats in its Open/Save As/Import/Export/Attach/Plot dialogs, from Autodesk's
  published documentation and the menu tree in `xtask/data/menu-catalog.txt`. The installed
  AutoCAD 2027 for Mac bundle was inspected by listing names only (clean-room rule: nothing
  inside it is read): `Resources/Support` lists `acad.lin`, `acadiso.lin`, `acad.pat`,
  `acadiso.pat`, `acad.mln`, `.dct` spell dictionaries, `.pss` and `.shx` files, which confirms the
  supporting formats below exist in the target. None of them may be copied.
- No AutoCAD-produced file is committed or used as a fixture. A real-file corpus needs owner
  action (see [gaps.md](gaps.md)): files made by people who license them to us, kept in a
  separate `storytold/cadcraft-corpus` repo.

## DWG, version by version

AutoCAD 2027 opens every DWG version from R2.0 onward and saves 2018 (AC1032, still the current
DWG format), 2013, 2010, 2007, 2004, 2000 and R14. CADCraft reads DWG by converting it to DXF
with the `acadrust` 0.6.9 crate (failsafe mode since 0.6.4: an object record it can't decode is left out and a note says so, #859; if the file's header or section map can't be read, or it isn't a DWG, the file is rejected) and reading that DXF; saving uses an internal R2000 DXF as a
bridge, not as the output DWG version. The bridge converts it to the chosen DWG version
(2000/2004/2007/2010/2013/2018, #421): SAVEAS `version`, else the drawing's own version as
selected below, at least 2004 unless 2000 is explicitly asked for. New drawings therefore
save as 2018 (AC1032), not R2000. The 2004 minimum retains true colours, transparency,
table styles and gradients that R2000 DWG cannot represent.
The bridge repairs two acadrust gaps in 2010+ DWG (measured with 0.6.3): merged table cells and table-style
title/header suppression.

| DWG version | Code | AutoCAD 2027 | CADCraft read | CADCraft write | Tested how |
|---|---|---|---|---|---|
| R11/R12 | AC1009 | read | **yes** (#4313): `craft_dwg::is_dwg` accepts the magic and acadrust 0.6.9's legacy dispatch (`AC1009`/`AD1009`) reads it with no version gate | no | synthetic read (`r12_ac1009_dwg_reads`, #4313) |
| R1.0–R2.6, R9, R10 | MC0.0–AC1006 | read | **no** outside `AC1009`: `is_dwg` needs an `AC10` magic (rejects `MC0.0`); acadrust's dispatch also names `AC1006` (R10) but nothing proves it, and refuses `AC1002`/`AC1004` | no | — |
| R13 | AC1012 | read | acadrust claims support; untested | no | none |
| R14 | AC1014 | read, write | acadrust claims support; untested | **no** | none |
| 2000–2002 | AC1015 | read, write | yes via bridge | yes, when asked for (no true colours, transparency or table styles: the format has none) | synthetic round trips (`dwg_at_every_version_reads_back`, `dwg_roundtrip_keeps_non_ascii_text`) |
| 2004–2006 | AC1018 | read, write | via bridge | yes | `dwg_at_every_version_reads_back`, `dwg_roundtrip_keeps_extension_data` |
| 2007–2009 | AC1021 | read, write | via bridge | yes | `dwg_at_every_version_reads_back` |
| 2010–2012 | AC1024 | read, write | via bridge | yes | `dwg_at_every_version_reads_back`, `ac1024_dwg_with_many_entities_opens` |
| 2013–2017 | AC1027 | read, write | via bridge | yes | `dwg_at_every_version_reads_back` |
| 2018–2027 | AC1032 | read, write (default) | via bridge; untested on real files | yes (default for new drawings) | `dwg_at_every_version_reads_back` (synthetic only) |
| Web build | — | — | **no** (error: "save as DXF") | no | — |

Everything lost in the DXF read/write paths below is also lost through DWG, plus whatever
`acadrust`'s own DXF output omits (proxy objects and custom objects: not measured; ACIS data of solids is kept, #781). User
report #57: a 10 MB DWG failed after about two minutes; limits now stop runaway conversions
early (#175), but the throughput problem remains. DGN line style components that no line style
definition uses (leftovers of DGN imports, hundreds of thousands in some drawings) are left out
on read with a note, so such files no longer exceed the DXF limit (#1482). **DWG ≈ 30% read,
≈ 15% write.**

## DXF, version by version

New drawings have `$ACADVER` AC1032 (`crates/doc/src/header.rs`) and default to 2018 DXF
and DWG. Without an explicit save version, `io::save_version` keeps an opened drawing's
`$ACADVER` when supported; older versions map to 2000, newer versions to 2018, and a missing
or invalid code defaults to 2018 (`crates/io/src/lib.rs`, `craft_dxf::Version`). DWG
uses the version carried through its DXF read bridge, with the 2004 minimum described above.
In the app's Save dialog, File ▸ Default Save Format (also Options ▸ Open and Save,
`saveVersion`, default 2018) sets the version Save As and Export write, for opened drawings
too; Save (QSAVE) of an opened file keeps its own version,
subject to supported-version mapping and the DWG minimum.
CLI, script and engine SAVEAS/QSAVE JSON saves do not read this UI preference; MCP honours it only when
driving the app's Save dialog.
SAVEAS `version` overrides this choice and remembers it for later saves. DXF output uses
R2000 structure with the selected `$ACADVER`, version-specific groups and UTF-8 text from
2007; that structure does not mean every saved file declares AC1015.

| DXF version | AutoCAD 2027 | CADCraft read | CADCraft write |
|---|---|---|---|
| R12 (AC1009), ASCII | read, write | yes: no version gating; old-style POLYLINE/VERTEX read (polyface meshes flattened to 3D polylines) | **no** |
| R12 binary | read, write | **no** (binary parser expects R13+ 2-byte group codes) | no |
| R13–R2018, ASCII | read, write each of 2000/2004/2007/2010/2013/2018 | yes, one reader for all versions | yes, each of 2000–2018 (#421): R2000 structure with that `$ACADVER`; UTF-8 text from 2007; CLASS instance counts (91) from 2004 only (#635; with them, AutoCAD LT 2026 stops responding on an R2000 file) |
| R13–R2018, binary | read, write | yes | yes, each of 2000–2018 (SAVEAS `binary`; a binary file stays binary on QSAVE) |
| Code pages (`$DWGCODEPAGE`, ANSI_932/936/949/950/125x) | yes | yes (#505): ASCII and binary DXF before 2007 decode from their code page (ANSI_874/932/936/949/950/1250–1258, DOS437/850/852/866, ISO 8859, Macintosh); a file that is valid UTF-8 reads as UTF-8; Johab and other DOS code pages read as ANSI_1252 (`craft-dxf`) | before 2007 writes text in the declared code page (the one read from the file, else `ANSI_1252`), characters outside it as `\U+` escapes; an unknown code page, or ASCII DXF whose code page bytes would also read as UTF-8, gives pure ASCII with escapes (#169); a double-byte character whose trail byte is `\` (Shift-JIS, Big5, GBK) is escaped where `U+` or `M+` follows it |
| `\U+`/`\M+` escapes | yes | yes (`\M+` since #505; Johab `\M+4` stays literal) | `\U+` yes |

### DXF content: read and write by object type

| Content | Read | Write | Notes |
|---|---|---|---|
| LINE, POINT, CIRCLE, ARC, ELLIPSE, LWPOLYLINE (widths, bulges, elevation), SPLINE, RAY, XLINE | yes | yes | round-trip tests |
| POLYLINE 2D/3D | yes | yes (as LWPOLYLINE / 3D POLYLINE) | polyface and polygon meshes flattened: lossy |
| TEXT, MTEXT, ATTDEF, INSERT + ATTRIB | yes; multiline attributes (embedded MTEXT) read and drawn | yes; multiline attributes written as embedded MTEXT (DXF 2007 and later; older versions: one line); changed attribute values refresh justified baselines, including small width changes | ATTDEF prompt kept (#137); Verify, Preset and Lock position modes kept (#876); unchanged values retain imported-font placement; a justified TEXT's insertion point (group 10, which AutoCAD takes from a DWG as it is) is computed as AutoCAD computes it: Middle (M) centred on the string's own extents, bottom justifications at a TrueType face's descent (#2229) |
| DIMENSION (all 7 kinds) | yes | yes, with anonymous `*D` blocks; their text keeps the diameter sign as `%%c`, so SHX styles plot it (#1645) | a reopened dimension's `*D` block is regenerated under its name, unreferenced ones dropped (#495); DIMASSOC objects written for every associated kind — linear/aligned, angular, radial/diametric, ordinate and arc length — and read back without CADCraft's xdata (#1651); angular block text honors DIMDSEP, including per-dimension overrides (#1646) |
| LEADER | yes | yes | |
| MULTILEADER | yes (#459) | yes, native MULTILEADER with MLEADERSTYLE (#459) | several landings per multileader are folded into one; per-object overrides and annotative scale contexts not kept |
| HATCH pattern / solid | yes | yes; associative hatches keep their boundary objects in blocks too, and the boundary carries the hatch reactor (stretched dynamic blocks drag the fill in AutoCAD) | |
| HATCH gradient | yes | yes (#162, fixes #80) | |
| SOLID, TRACE, 3DFACE | yes | yes | |
| ACAD_TABLE | yes; cell text from AutoCAD files is readable (cell height, style scale, MTEXT; #806) | yes (entity + block) | |
| VIEWPORT | yes | yes; frozen-layer lists kept (#150), also as standard group 341 layer handles that other programs read; view twist (51) | DWG: the DXF→DWG converter does not yet write group 341 (frozen layers survive a CADCraft round trip via xdata); VP layer colour overrides lost (#99, PR #197) |
| IMAGE | yes, with IMAGEDEF | yes, with IMAGEDEF and IMAGEDEF_REACTOR | the picture is loaded from its file and drawn (#1756); brightness and contrast are kept but not applied (FF10) |
| WIPEOUT | yes | yes (#147, fixes #79) | Implicit or explicit closure in memory; explicit closing point on save. Same logical grips and edit results before/after DXF/DWG round trips (#2256). |
| MLINE (+ MLINESTYLE), HELIX, TOLERANCE | yes (#510, #420) | yes | |
| REGION | other programs' REGIONs (ACIS data) kept as Unknown; the ACIS data of 2013+ files (`ACDSDATA`) is kept with them (#781) | our regions are written as closed polylines tagged with CADCraft xdata (#510; ACIS has no public spec) | |
| 3DSOLID, BODY, SURFACE, MESH, SHAPE, UNDERLAY, OLE2FRAME, LIGHT, CAMERA, SECTION, POINTCLOUD, proxy entities | kept as Unknown (raw tags); a proxy entity read from DXF is drawn from the proxy graphics its file carries (`crates/doc/src/entity/proxy.rs`; #2697, #3435, #3437) | written back as read, with their CLASS records (#528); 3DSOLID, REGION and BODY keep their ACIS data (`ACDSDATA`) in files of 2013 and later, in DXF and DWG (#781); a proxy entity's class number (group 91) is renumbered to its class's place in the written CLASSES (#1812); the other kinds are **dropped by DWG save** (acadrust) | only their layer follows edits (a proxy entity stays on its layer when the layer table changes) |
| Header variables | all read | 36 written | AutoCAD writes about 280 |
| Tables: LAYER (+ transparency, description), LTYPE, STYLE, DIMSTYLE, BLOCK_RECORD | yes | yes | |
| Tables: VPORT, VIEW, UCS, APPID | yes | yes: saved viewport configurations (#504) with each tile's view twist (51), named views, UCSs | UCS elevation lost |
| Objects: LAYOUT, DICTIONARY, XRECORD, TABLESTYLE, DIMASSOC | yes | yes | See dimension links below. |
| Objects: GROUP, MLINESTYLE, MLEADERSTYLE, IMAGEDEF, SCALE | yes | yes (groups #417, scale list #468) | |
| Objects: VISUALSTYLE, PLOTSETTINGS, materials, field objects and other unmodelled objects | kept raw (#528) | written back as read; a proxy object (ACAD_PROXY_OBJECT) keeps its class: its group 91 is renumbered to the written CLASSES, which keep the class it names, and one whose number names no class is dropped (#1812) | not editable |
| Foreign xdata, extension dictionaries, reactors, unmodelled objects, colour books | kept raw (#528); an entity's xdata is part of the entity, so COPY, MIRROR, ARRAY and paste keep it on the copies (EXPLODE pieces don't); a renamed layer, block, linetype, text style or dimension style keeps its own; readable per application through `entities {xdata}`, `properties` and AutoLISP `entget` (`-3`) | written back, handles remapped, references to deleted objects dropped; an entity's xdata is editable (`properties.set {xdata}`, `entmod`, `entmake`), with an APPID record written for each application | through DWG: xdata on table records and blocks, entity colour books and reactors, custom-class objects lost (acadrust) |
| Objects: dynamic block data (ACAD_EVALUATION_GRAPH, BLOCK…PARAMETER, BLOCK…ACTION, grips) | read into a model (`dynblock`, `blocks.dynamic`): parameters, visibility states, value sets, stretch and lookup actions; references: their dynamic block, values and custom properties (`blocks.reference`, Properties ▸ Custom); kept raw (#528) | written back as read; a changed reference is written as AutoCAD writes it (a new anonymous block with its `AcDbBlockRepBTag`, the objects' `AcDbBlockRepETag`, the reference's representation data) | visibility states, lookups (both ways), distances and positions can be changed (`blocks.reference.set`, Properties ▸ Custom, #860, #878), running the stretch and move actions that follow, and their grips show and drag (#883); polar, XY, angle, position, flip, base point and alignment parameters and the rotate, flip, scale, array and polar stretch actions are applied too, with their grips (#3424, which lands #963, #993, #1030, #1098, #1699, #1723 and #1752; `crates/doc/src/dynblock/apply.rs`; the new grips were not looked at on screen, as gaps.md F3 says); no authoring; DWG open and save keep it too (checked with an AutoCAD dynamic block; PR #1000, which kept the C++ class names the file gives, was closed without merging; whether DWG keeps them since is not checked) |
| Handles and owners | entity handles kept; others regenerated | consistent | stable across CADCraft re-saves (#495); other programs' table and object handles renumbered once |

**Dimension links.** When CADCraft can reproduce every pick, DXF and DWG
saves use the standard writer. A blank pick behaves like a stored one and
can be written at its actual coordinates.

Otherwise CADCraft keeps imported DIMASSOC references that pass ownership
and path checks, including nested inserts and perpendicular picks with a
linked or free last point. Only a dependent last point can omit its source
(group 331). It keeps its Z value and has no subentity type or marker
(73 or 91). A blank free endpoint supplies no position for the right-angle
check. A real point moves with the group.
If a dimension owns a record with active picks but a path fails validation,
saving warns about the lost link and still writes any supported end.
Zero flags alone cause no warning.

In model and paper space, the writer fills vacant slots on linear, aligned,
arc-length, two-line angular and three-point angular dimensions with supported
links. Each retained pick stays with its dependent points in slot order.

CADCraft writes retained point groups in order and supplies zero for
omitted optional numeric groups so a DWG save keeps each point intact.
Missing X or Y is allowed only for a blank endpoint. Otherwise the
record is dropped and saving warns about the lost link.

For linear and aligned dimensions, MOVE, uniform SCALE, ROTATE and MIRROR
carry the saved points when the dimension and all its sources transform
together. Moving an insert carries its nested path. Mirrored copies refer
to the copies of the geometry. Rotation and reflection are limited to
direct lines, points, lightweight polylines and inserts. Viewport paths
are excluded from group transforms.

In retained records, a stored (0,0) is blank when the corresponding dimension
origin is elsewhere. If the origin is also (0,0), the pick is real.
A dependent point can use a uniquely matching editable origin. Without
a known origin, only endpoint snaps 1 and 13 treat (0,0) as blank.
Group transforms compare the values before the edit and leave blanks
at (0,0). The save check uses the current origin for a blank pick and
skips the position check if that origin is unknown. Moving an editable
end independently can write its new coordinates. A line start moved
to (0,0) uses code 13.
Without an edge number, (0,0) cannot identify a polyline vertex, so
CADCraft no longer picks the nearest one and leaves the link uneditable
even when the vertex really is at (0,0).

Only editable links follow their sources live. On save, a dependent last
point that matches one editable link by source and snap follows that link.
For radial and diameter dimensions, saving can also refresh a direct
centre pick from its circle or arc even when the link is not editable.
Other saved picks stay put. If a source changes and a saved pick no longer
fits, the dimension can be out of date. Saving keeps the original reference
and warns that the dimension was not updated. A perpendicular foot may
lie on the line's extension after sliding or shortening the line. When
the last point is known, the line from it to the foot must still be
perpendicular to the source. A nearest pick only needs to stay on the
segment. An endpoint or midpoint must stay at that specific point.

The check covers planar lines and numbered straight lightweight polyline
edges (start, end, midpoint, nearest and perpendicular), points and circle
or arc centres, including paths through ordinary inserts. It cannot verify
every snap. In particular, intersections, tangencies, curved edges, 3D,
viewport paths and insert arrays are outside this check. Each save compares
with the geometry at open, carried along by whole-group transforms. Saving
again repeats the warning. Reopening starts a new comparison, so an existing
mismatch alone produces no warning.

Moving an origin off its object or erasing a source can invalidate a retained
record. Saving then reports lost imported links and writes only supported
links that still match their objects. Creating a copy without all its sources
does not count as a loss. DIMDISASSOCIATE removes all links and DIMREASSOCIATE
replaces them. Undo and redo restore the corresponding links and warnings.

When REFCLOSE saves an edited xref, it counts each surviving dimension
that loses editable or retained links once. Erased dimensions do not count.
If a retained pick no longer fits its source, REFCLOSE gives the same
“not updated” warning as SAVE and keeps that link out of the loss count.

WBLOCK and -WBLOCK exports of selected objects or a named block omit the
retained records. The lost-link warning counts each affected dimension
in the output once, including existing losses and dimensions in referenced
block definitions. These exports
can also leave editable links pointing at old handles. WBLOCK of the whole
drawing uses the ordinary save checks.

BSAVEAS can reuse the original block's entity handles. Erasing a source
in the copy and saving it can also discard the original dimension's link.
The tests use synthetic drawings (`dimassoc_kept`, `mixed_dimassoc`).

**DXF ≈ 50% read, ≈ 30% write** (estimated; weights: common 2D entities 50%, annotation objects
20%, tables/objects 15%, foreign data preservation 15%).

## Other formats

| Format | AutoCAD 2027 | CADCraft | Hours to parity (est.) |
|---|---|---|---|
| DWT templates | open, save | NEW/QNEW from `.dwt` and `.dxf` templates, SAVEAS `.dwt` (#552); LAYOUT SAveas writes one layout and the named objects it uses as a `.dwt` (`layout.saveas`) | 0–1 |
| DWS standards | open, save, CHECKSTANDARDS | no | 6–10 |
| PDF output (PLOT, EXPORTPDF) | multi-sheet, layers, searchable text, hyperlinks | vector PDF with lineweights, real text in embedded TrueType subsets, layers (OCG), several sheets per file and hyperlinks (#567, #571); object transparency as PDF alpha when "Plot transparency" is on (the option isn't saved in DXF/DWG: no public plot layout flag) | 1–2 |
| PDF import (PDFIMPORT) and PDF underlays (PDFATTACH) | yes | **partial**: PDFIMPORT (alias PDFI, #3419, which lands #3375; `crates/io/src/pdf_read.rs`, [pdf-import.md](pdf-import.md)) imports one page as lines, polylines, solid hatches and text; raster images, Type 3 glyphs, gradient and pattern fills are not imported, each named in a read note. PDFATTACH: **no** (no command in `crates`) | not re-estimated (was 15–25) |
| Raster images attach (PNG, JPEG, TIFF, BMP …) | yes | **partial** (#956): IMAGEATTACH (JSON form) reads PNG, JPEG, BMP and TIFF; drawn on screen and in PNG output with rotation, clip boundary and fade; drawn from a pyramid of levels cut into tiles (`crates/ui-egui/src/canvas/images.rs`, #2505, which lands #1756): the level is the smallest with a pixel for every screen pixel (a zoomed-out scan is averaged down, which reduces aliasing; not measured), and tiles are uploaded as they come into view and let go above a texel cap; zoomed in past the file's own resolution it shows the file's own pixels, interpolated, with no more detail; reloaded on open, a missing file stays a crossed-out frame. Not yet: PDF and SVG output of the picture, prompts and dialog, detach/reload/unload, IMAGECLIP, IMAGEADJUST, images stored in the drawing | 14–22 |
| PNG / JPEG / BMP / TIFF export | PNGOUT, JPGOUT, BMPOUT, TIFOUT | PNG; SVG too (AutoCAD doesn't export SVG) | 1–2 |
| DWF/DWFx export, DWF underlay | yes | no | 10–15 |
| DGN import/export/underlay | yes | no (needs a public spec; owner decision) | 25–40 |
| WMF, EPS, ACIS SAT, STL, FBX, IGES/STEP (Windows), 3DS | various | no; most are 3D and wait for M11 | 20–40 |
| SHX fonts (`.shx`, big fonts) | read | shape fonts, big fonts and unifonts are read (`crates/fonts/src/shx`, #1944) and drawn for TEXT, MTEXT, attributes, dimensions and tables, found by file name beside the drawing, in `CADCRAFT_SHXPATH`, through a font map or from `.shx` files opened in the web app; FONTALT applies; big-font cells for wide East Asian characters (#861). Not checked against AutoCAD's own `.shx` files; see [gaps.md](gaps.md) (FF8) for what is left | see gaps.md (FF8) |
| Linetype (`.lin`) and hatch pattern (`.pat`) files | load user files | user files load (#552); linetype shape (SHX) elements are skipped | 1–2 |
| Plot styles (`.ctb`, `.stb`), plotter configs (`.pc3`), `.pmp` | yes | plot style tables in our own JSON format ([plot-styles.md](plot-styles.md)) and kept in the drawing; plotter devices with papers and printable areas in our own JSON format ([plotters.md](plotters.md), #564); binary `.ctb`/`.stb`/`.pc3`/`.pmp` not read (no public spec) | 4–8 |
| Scripts (`.scr`) | SCRIPT | the SCRIPT command runs a `.scr` file (#693), as do the CLI, MCP and control channel | 0–1 |
| Aliases (`.pgp`), CUI(x), workspaces | yes | user alias files and ALIASEDIT (#552); no CUI(x) or workspaces | 4–8 |
| SVG import (`.svg`, `.svgz`) | yes (via scripts) | OPEN reads shapes, paths, groups and Inkscape layers into entities (#636); no CSS classes, `use`, fills, text or images (what the drawing loses is named in a note on open, #627) | 2–4 |
| AutoLISP (`.lsp`, `.fas`, `.vlx`), `.dll`/`.arx` plug-ins | yes | `.lsp` loads (APPLOAD, `(load)`, a dropped file; #758); no Visual LISP ActiveX (`vlax-`), DCL dialogs or reactors; `.fas`/`.vlx` are compiled and undocumented; no `.dll`/`.arx` | see [gaps.md](gaps.md) (E1) |
| Data extraction (`.csv`, `.xls`) and data links | yes | DATAEXTRACTION/EATTEXT to CSV or a table (#433); table data links read CSV (#534); no `.xls`, no `.dxe` templates | 3–5 |
| eTransmit (`.zip` packages) | yes | no | 4–6 |

## Tests

`crates/io/src/tests.rs` has 197 tests (`#[test]` count, 2026-12-04, main 9a1c0919; `crates/io/tests` adds integration tests, not counted here) (round trips of entities, styles, associativity, tables,
constraints, non-ASCII text, DWG round trips, hostile input). **All inputs are synthetic**:
inline strings or our own writer's output. No test opens a file made by another program, and no
external validator runs in CI (ezdxf's audit was run by hand once, 2026-10-06). The next step is
a licensed real-file corpus with an open → save → re-open → compare test per file, and checking
our output in AutoCAD black-box.

### Corpus baseline

`cargo xtask corpus ../cadcraft-corpus` opens, saves and reopens every drawing of a checkout of
`storytold/cadcraft-corpus` and reports what each round trip lost, added or changed (it reports;
only `CADCRAFT_CORPUS_STRICT=1` fails, on a file that does not open, save or reopen). A baseline
turns the report into a check: `crates/io/corpus/baseline.json` holds, per corpus file and route,
whether it opens and saves, the records the writer cannot write, and the lost, added and changed
counts per category. Counts only, no detail text, so rewording a detail or renumbering a handle
does not change it.

```sh
# check a run: fails on a regression
cargo xtask corpus ../cadcraft-corpus --baseline crates/io/corpus/baseline.json
# after a fix, or when the corpus changed: rewrite the baseline, read the diff, commit it
cargo xtask corpus ../cadcraft-corpus --baseline crates/io/corpus/baseline.json --update-baseline
```

- **Regression (fails):** a file that no longer opens, a route that no longer saves or reopens, any
  panic (even if the baseline was written with it; the DWG library's own caught panics, "failed on this file" and "worker stopped", count), a file whose census did not run, a lost, added or changed count above the
  baseline's, a new type the writer cannot write, a corpus file with no baseline row, or a baseline
  row whose file is not in the corpus.
- **Better than the baseline (said, not failed):** the same counts below the baseline's. Lower the
  baseline in the same pull request as the fix, so a later regression is caught from the new level;
  `--baseline-exact` fails on this too.
- **A new corpus file** fails until its rows are in the baseline: `--update-baseline`, then read
  what the file loses in the diff. Accepting a loss is a visible change to the file.
- A baseline run needs the whole folder, both routes and the file census, so `--baseline` refuses a
  single file, `--same-format`, `--no-census` and `--tolerance`. It also fails when the walk could
  not read the folder in full (an unreadable subfolder, a folder past the limits), and refuses a
  baseline file inside the report folder, which the run rewrites.

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-20 | minor | DXF and DWG retain checked dimension references through saves and group transforms, with fallback for broken links (#2096). |
| 2026-12-14 | minor | Tests: the corpus baseline (`crates/io/corpus/baseline.json`, `cargo xtask corpus --baseline FILE`): a run fails on a file or route that does worse than recorded, and how to update it. Percentages and hours not re-scored |
| 2026-12-04 | minor | Re-audit against main 9a1c0919 (code only, nothing run): PDF import row (PDFIMPORT landed, #3419 which lands #3375; PDFATTACH still missing); SHX fonts are read and drawn (#1944); dynamic block reference actions and grips (#3424); proxy entities drawn from their proxy graphics (#2697, #3435, #3437); three duplicate DIMENSION rows merged into one; raster pyramid noted (#2505, which lands #1756); DXF and DWG code now lives in craft-libs, so the paths are corrected; io test count 86 → 197. Percentages and hours not re-scored |
| 2026-10-30 | minor | Raster images: the picture is loaded from its file when a drawing opens and drawn on screen and in PNG output (#1756, viewport part; based on #1029) |
| 2026-10-30 | minor | An entity's xdata is exposed: `entities {xdata: true or "APP"}` and `properties` list it typed by group code, `properties.set {xdata}` replaces or removes one application's data (checked as hostile input), AutoLISP `entget` takes the application list and returns the `-3` group, `entmod`/`entmake` take it, `regapp` registers names; the APPID table is written as before |
| 2026-10-29 | minor | R2000 DXF: CLASS records written without group 91 (instance count), which came with the 2004 format; AutoCAD LT 2026 stopped responding on every R2000 DXF CADCraft saved (checked black-box in AutoCAD LT 2026) |
| 2026-10-26 | minor | CC-046: ATTEDIT and -ATTEDIT value changes invalidate derived justified baselines before DXF/DWG export; preserve alignment anchors, unchanged values and Aligned/Fit endpoints. Review follow-up: baseline recomputation preserves insertion elevation independently of alignment elevation. The shared writer correction also applies to justified TEXT. Independent of attribute editor UI; reverting the follow-up restores elevation loss on recomputation, while reverting the value setter restores stale XY baselines. |
| 2026-10-25 | minor | LAYOUT SAveas (`layout.saveas`) writes a layout as a drawing template: its page setup and paper space objects, no model space objects or other layouts, and only the named objects they use |
| 2026-10-25 | minor | Clarify default 2018 (AC1032) saves, opened-drawing version selection, explicit overrides and the DWG 2004 minimum; distinguish R2000 DXF structure and the internal DWG bridge from output versions |
| 2026-10-24 | minor | Re-audit against main 41d9b5e95: acadrust 0.6.5, ACIS data, dynamic block, SCRIPT and SHX rows, io test count |
| 2026-10-22 | minor | DXF/DWG save: angular, diametric and radial dimensions get standard DIMASSOC objects (one centre reference to the circle for radial/diametric, the definition points for angular), so AutoCAD follows their geometry; the standard objects of those kinds are read back too, without CADCraft's xdata (#1651) |
| 2026-10-19 | minor | DXF/DWG save: angular dimension block text honors DIMDSEP, including per-dimension overrides (#1646) |
| 2026-10-19 | minor | A file's own arrowhead blocks with standard names (AutoCAD's `_Dot`, `_DotSmall`), named only by a dimension style, are kept and saved as they were instead of being replaced by CADCraft's solids; PURGE keeps arrowhead blocks dimension styles name |
| 2026-10-19 | minor | Pre-2007 DXF saves write text in the file's code page (`Ação` as ANSI_1252 bytes, not `A\U+00E7\U+00E3o`); characters outside it stay `\U+` escapes |
| 2026-10-20 | minor | DIMENSION: the `*D` block's MTEXT, and the MTEXT EXPLODE leaves, hold the diameter sign as `%%c` instead of the decoded U+2300, which no SHX font has, so other programs plotted diameter dimensions in an SHX style without the sign (#1645) |
| 2026-10-21 | minor | Proxy objects and entities keep their class through a save: group 91 renumbered to the written CLASSES (the class it names is kept), a proxy whose number names no class dropped (#1812) |
| 2026-10-17 | minor | DWG read: DGN line style components no line style definition reaches are left out before the DXF bridge, with a read note; an 83 MB site plan with 888,483 of them (1.2 GB of DXF, over the limit) now opens (#1482) |
| 2026-10-13 | minor | RENAME keeps a layer's, block's, linetype's, text style's or dimension style's xdata, extension dictionary and reactors; a renamed dynamic block stays dynamic |
| 2026-11-03 | minor | View twist (group 51) read and written for each tiled viewport (VPORT) and each layout viewport (VIEWPORT); named views' twist (VIEW group 50) now applied on Restore; a twisted view's centre (VIEWPORT and VPORT group 12, VIEW group 10) is read and written in display coordinates, turned by the twist |
| 2026-10-12 | minor | PDF output: object transparency plotted as PDF alpha (`/ExtGState` `/ca` `/CA`) when the page setup's or the plot's "Plot transparency" is on; PNG plots blend it, SVG uses `opacity`; plots without it are unchanged byte for byte |
| 2026-10-12 | minor | DXF/DWG save: the Model layout's plot settings are written as CADCraft plots model space, drawing extents scaled to fit (PLOTSETTINGS 74 = 1, 75 = 0), instead of plot type 5 "Layout information", which other programs' Plot dialogs can't use for model space |
| 2026-10-12 | minor | VIEWPORT frozen layers also written and read as AutoCAD's group 341 layer handles, so third-party viewers honour per-viewport freezing in DXF (DWG converter gap noted) |
| 2026-10-12 | minor | HATCH: associative hatches inside blocks keep their source objects; boundaries carry `{ACAD_REACTORS}` |
| 2026-10-12 | minor | Dynamic block grips: grip objects read by graph id; a drag is saved as AutoCAD saves a Properties change |
| 2026-10-12 | minor | Dynamic block references: visibility states can be changed and are saved as AutoCAD saves them |
| 2026-10-12 | minor | Dynamic block references: definition, values and custom properties read (`blocks.reference`, Properties ▸ Custom) |
| 2026-10-12 | minor | Dynamic block data row: parameters and actions read into a model (`blocks.dynamic`); kept by DXF and DWG save |
| 2026-10-12 | minor | Multiline attributes (embedded MTEXT) read, drawn and written back instead of losing their text |
| 2026-10-11 | minor | Rows refreshed for merged work: code pages and `\M+` (#505), MULTILEADER (#459), IMAGE, MLINE/HELIX/REGION/TOLERANCE, VPORT/VIEW/UCS tables, modelled and raw objects, foreign data (#528), DWT templates and user `.lin`/`.pat`/`.pgp` files (#552), PDF output (#567, #571), plotter devices (#564), data extraction (#433, #534); weighted percentages not re-measured |
| 2026-10-11 | minor | DXF (ASCII and binary) and DWG saved at 2000–2018, 2018 by default (#421) |
| 2026-10-10 | minor | WIPEOUT and gradients written since #147/#162; other save losses remain (#201, #204, #208, #209, #213, #223) |
| 2026-10-10 | major | First file-format parity doc: DWG and DXF version by version, per-object read/write, other formats |
