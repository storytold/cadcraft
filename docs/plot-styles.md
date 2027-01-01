# Plot styles

A plot style table decides how objects print. CADCraft applies it to PDF plots (PLOT,
EXPORTPDF and anything that plots through them). It also applies it to a layout shown with
**Display plot styles** on: on screen and in the layout's PNG and SVG exports.

## Tables

| Kind | Picks the style by | Styles |
|---|---|---|
| Colour-dependent (`.ctb`) | index colour or exact RGB, falling back to the nearest index for other pen settings | `Color_1` … `Color_255` plus optional `#RRGGBB` entries |
| Named (`.stb`) | the object's **PlotStyle** property | `Normal` first, then any names |

A style can set these:

| Field | Meaning | "Use object" value |
|---|---|---|
| `color` | output colour, `"#rrggbb"` | absent / `null` |
| `grayscale` | print the colour as the grey of its luminance (Rec. 709 weights) | `false` |
| `screening` | ink intensity 0–100 %, mixing toward the white paper | `100` |
| `linetype` | linetype name (loaded, or from the built-in library; `Continuous` draws solid) | absent / `null` |
| `lineweight` | hundredths of a millimetre, 0–211; used when lineweights are plotted | absent / `null` |
| `end`, `join`, `fill` | line end, line join and area fill style | `object` |

Colour 7 prints black.

Open the Plot Style Manager with `STYLESMANAGER`. Use **New...** to create a colour-dependent
table or a named table. Click a column heading to sort, drag a divider to
resize a column or use **Fit columns** to restore automatic widths.

For a colour-dependent table, the drawing's true colours appear automatically above the
indexed colours, in the dock and in the dialog opened from Page Setup or Plot. They include the
colours of a proxy object's graphics and of a dimension's own block. **Show only used colors** filters the rows.
Click a swatch in the **Color** column and choose **Index Color** or **True Color**.
Index colour 7 is stored as black (`#000000`), the colour it prints in on paper.
For example, setting `#3478B6` to print as `#BF1460` in PDF and SVG leaves `#3478B7`
and indexed objects unchanged. The source can come from a layer or a block.
Editing a selected row applies the change to the selected styles.

**Remove** restores the default behaviour. Without an exact entry, a true colour keeps
its own colour and uses the nearest index style's grayscale, screening, linetype,
lineweight, end, join and fill settings. Adding an entry copies those settings once.
The command equivalent is `style: {"name":"#3478B6","color":"#BF1460"}` with action
`set`. Use `removeStyle: "#3478B6"` to remove the entry.

### Line ends, joins and fill patterns

- **`end` and `join`** shape lines wider than 0.25 mm on paper (from lineweights). The line
  is drawn as its filled outline: `butt` ends at the end point, `square` reaches half the
  width past it, `round` adds a half circle and `diamond` a point. `miter` joins meet in a
  point (bevelled past 10 half widths), `bevel` cuts the corner, `round` rounds it and
  `diamond` points out one half width. `object` is round, as lines are drawn anyway.
- **`fill`** replaces the solid fill of filled areas: 2D solids, traces, wide polylines,
  solid hatches and filled text. `solid` and `object` keep it solid. The patterns are
  CADCraft's own definitions, measured on paper and anchored to the sheet's origin. They
  repeat every 1 mm:

| Fill | Pattern |
|---|---|
| `checkerboard` | 0.5 mm squares, every other one filled |
| `crosshatch` | horizontal and vertical bars, 0.2 mm wide |
| `diamonds` | 0.35 mm squares turned 45°, every 0.7 mm |
| `horizontalBars`, `verticalBars` | bars a third of the repeat wide |
| `slantLeft`, `slantRight` | `\` and `/` bars a third of the repeat wide |
| `squareDots` | 0.2 mm squares every 0.5 mm |

Wipeouts are never patterned. A plot that would need more than two million pattern cells keeps
the remaining areas solid. Layouts draw these while the display list is built. A model-space
plot draws them at its plot scale.

### Built-in tables

These are CADCraft's own definitions, not copies of any vendor's files.

| Table | What it does |
|---|---|
| `default.ctb` | keeps every object property |
| `monochrome.ctb` | prints every colour black |
| `grayscale.ctb` | prints every colour as the grey of its luminance |
| `default.stb` | `Normal` (object properties), `Black`, `Screened 50%`, `Thick` (0.50 mm) |
| `monochrome.stb` | `Normal` prints black; `Screened 50%` prints black at 50 % |

A table kept in the drawing shadows a built-in table of the same name.

### The plot styles folder

Tables can also be kept as files on the computer, so every drawing can use them. The folder is
`plotstyles` in the CADCraft settings folder (`CADCRAFT_CONFIG_DIR`, else
`~/Library/Application Support/CADCraft` on macOS, `%APPDATA%\CADCraft` on Windows and
`~/.config/cadcraft` on Linux). The web build keeps them for the session.

- Each table is one file in the format below, named after the table plus `.json`:
  `studio.ctb.json` holds `studio.ctb`. The file name wins over the `name` inside, so renaming
  the file renames the table. A file without `.ctb`/`.stb` gets its kind's ending; a file whose
  ending doesn't match its kind is skipped, as is any file we can't read. Saving a change to a
  table moves it to the file named after it (`studio.json` becomes `studio.ctb.json`). The first
  1000 files by name are read. STYLESMANAGER `list` reports the skipped files in `warnings`.
- The folder is read when CADCraft starts and each time the Plot Style Manager opens.
- A layout that chooses a folder table takes a copy of it into the drawing. From then on the
  drawing plots with its copy: editing, renaming or deleting the file doesn't change it, and the
  drawing plots the same on a computer without the file. Choosing the table again keeps the copy
  the drawing has.
- A plot (not a preview) with a folder table also takes a copy into the drawing.
- Model keeps one page setting of its own, its plot style table: a plot from Model, Apply to
  Layout in the Plot dialog, or the Properties palette in Model remember it in the drawing
  (`pagesetup` with `layout: "Model"` and only `plotStyleTable`), and the next Model plot starts
  from it. It is saved in the DXF with Model's page setup.
- Saving to DWG or DXF also copies into the drawing any folder table a layout or Model uses that
  it doesn't have yet, so the saved file always carries every table it needs.
- A table is looked up in the drawing first, then in the folder, then among the built-in ones.
  The Plot Style Manager lists a name the drawing and the folder both have twice, once for each.
- Changes to the folder are written at once and can't be undone; changes to the drawing's tables
  can.

## Named plot styles

Layers have a plot style name (default `Normal`). Objects have `ByLayer` (the default), `ByBlock`
or a style name. `ByLayer` takes the layer's style. On layer 0 inside a block, that is the block
reference's layer. `ByBlock` takes the block reference's style. A name the table doesn't have
prints as `Normal`. A colour-dependent table ignores the property.

## Commands

- `pagesetup {layout, plotStyleTable, displayPlotStyles}` sets the layout's table and the
  Display plot styles flag. Without a layout, it reports the built-in tables in `plotStyleTables`.
- `plot` / `exportpdf {plotStyleTable}` replaces the page setup's table for one plot. `"None"`
  plots object colours.
- `plotstyle {name, handles?}` sets the objects' plot style. With nothing selected, it sets the
  current plot style for new objects (`CPLOTSTYLE`). Without `name`, it reports the current
  style and the named styles.
- `layer.set {name, plotStyle}` sets a layer's plot style.
- `stylesmanager {action, …}` manages the tables: `list` (each table's `source`: `folder`,
  `drawing` or `builtin`; the folder's place in `folder`), `get`, `new` (`kind`, `from`,
  `fromWhere`, `description`, `where`, and `freeInDrawing` to refuse a folder name the drawing holds, as `rename` also takes), `set` (`style: {name, …fields}`, `removeStyle`, `description`; it
  replies with the table's name and only what changed; `where: folder` writes the folder's
  file), `rename` (`to`), `delete` (`where`), `load`
  (`path` or `text`, `where`), `save` (`path`, or returns `text`) and `reload` (read the folder
  again). `where` is `folder` or `drawing`: `new` and `load` default to the drawing; `get`, `set`,
  `rename` and `delete` to the drawing's table, else the folder's file. Renaming the file leaves
  the drawings' copies and layouts as they are; renaming the drawing's table moves its layouts. Typed or chosen from **File ▸ Plot Styles...**,
  it opens the dockable Plot Style Manager palette. Its **New...** window asks the name, the kind, the
  table to start from, a description and where to save it; **Rename...** and **Delete...** work
  on the folder's file or the drawing's table, and the folder's place is shown at the bottom, with **Open folder** to show it in the
  system's file manager.
- The plot style table menus of **Page Setup**, the **Plot** dialog and the **Properties**
  palette (a layout's table, or Model's) end with **New...**, which opens the manager's New window
  and then uses the new table there, and have an **Edit...** button that opens the manager on the
  chosen table. Closing the manager brings back the dialog it was opened from; the Plot dialog
  keeps its settings, with the new table chosen.

## Table files

Tables are saved in our own format: UTF-8 JSON with a format marker. Fields left at "use the
object's" are omitted.

```json
{
  "cadcraftPlotStyleTable": 1,
  "name": "office.stb",
  "description": "Office pens",
  "kind": "named",
  "styles": [
    { "name": "Normal" },
    { "name": "Pen 5", "color": "#000000", "screening": 40, "lineweight": 35, "linetype": "HIDDEN", "end": "round" }
  ]
}
```

- `kind` is `colorDependent` or `named`.
- `end` is one of `object`, `butt`, `square`, `round` or `diamond`.
- `join` is one of `object`, `miter`, `bevel`, `round` or `diamond`.
- `fill` is one of `object`, `solid`, `checkerboard`, `crosshatch`, `diamonds`, `horizontalBars`,
  `slantLeft`, `slantRight`, `squareDots` or `verticalBars`.
- `color` may also be written `[r, g, b]`.
- A colour-dependent table with exact RGB entries is written with marker version `2`, so a
  CADCraft that only reads version `1` refuses the file instead of dropping those entries. Other
  tables keep version `1`; both versions are read.

Reading fixes hostile values:

- Screening is capped at 100 and lineweights at 211.
- A colour-dependent table always gets 255 styles named `Color_n`, followed by up to 1024 unique RGB entries.
- A named table gets unique style names (at most 1024), with `Normal` first.
- Files over 4 MB are refused. A table whose file would be larger is not saved or exported,
  so a file written here can always be read back.

Binary `.ctb`/`.stb` files are not read. We haven't found a public specification of that format.

## In DXF files

- The page setup's table is PLOTSETTINGS group 7, and Display plot styles is plot layout flag 2
  (group 70).
- Plot style names follow the DXF Reference. The named object dictionary entry
  `ACAD_PLOTSTYLENAME` is an `ACDBDICTIONARYWDFLT` whose entries name `ACDBPLACEHOLDER` objects
  (default `Normal`). Layers and objects point at them with group 390. An object without a 390
  is `ByLayer`. `ByBlock` isn't written, so it reads back as `ByLayer`.
- Tables kept in the drawing travel in the `CADCRAFT_PLOTSTYLES` XRECORD (JSON) of the named
  object dictionary, and in `CADCRAFT_PLOTSTYLES_2`, `_3` and so on after it. A record is at most
  64 MiB, the most that is read back, and tables that would not fit go on in the next one. The
  first 1,000 tables of the drawing that can be read back are kept; the rest are not written. A
  table without a name is not one of them.
- Tables without exact RGB entries come first, as payload version `1`. Tables with them follow in
  records of their own, as version `2`. A CADCraft that only reads version `1` reads the first
  record alone, and only when that is version `1`: it keeps the tables there, and when it saves
  the drawing the others are gone.
- If a file holds two tables of one name (in any letter case, ignoring spaces around the name),
  the first is used. So a table that comes after one of the same name with exact RGB entries
  stays after it, also as version `2`.
