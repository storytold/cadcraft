# Plotters

A plotter (output device) decides what a plot writes and on which paper sizes. Page setups
and plots pick a device and one of its papers. Each paper carries margins, which bound its
printable area. Layouts show the printable area as a dashed outline on the sheet.

## Devices

The built-in devices come first:

| Device | Output |
|---|---|
| `CADCraft PDF` | vector PDF |
| `CADCraft PNG` | raster PNG on white paper at the device resolution (300 dpi) |
| `CADCraft JPEG` | raster JPEG, as PNG; the file records its resolution, so it opens at the paper's size |
| `CADCraft SVG` | vector SVG |

They offer the standard sizes:

- ISO 216 A0–A6 and B0–B6
- JIS B4–B6 (JIS P 0138) by explicit name: `B4 (JIS)`/`JIS B4`, `B5 (JIS)`/`JIS B5` and
  `B6 (JIS)`/`JIS B6` (257×364, 182×257 and 128×182 mm). The bare `B4`/`B5`/`B6` stay the ISO
  sizes (250×353, 176×250 and 125×176 mm)
- Japanese stationery: Japanese Postcard (はがき, 100×148 mm), Japanese Double Postcard (往復はがき,
  148×200 mm), Japanese Envelope #3 (長形3号, 120×235 mm), Japanese Envelope Kaku #2 (角形2号,
  240×332 mm) and 四六判 (127×188 mm)
- ANSI A–E and Legal
- ARCH A–E and E1

Metric sheets (ISO and JIS) have 5 mm margins, inch sheets have quarter-inch (6.35 mm) margins.
A page setup with the device `None` plots to PDF on the page setup's paper, as before. Paper names
resolve case-insensitively and ignore spaces, hyphens and parentheses (`B5 (JIS)`, `b5-jis`,
`はがき`).

`B4`/`B5` keep meaning the ISO sizes, so a drawing or caller that used them doesn't change; a plot
that means JIS B4/B5 says `B4 (JIS)`/`B5 (JIS)`. A drawing keeps the sheet size it stored.

User devices are files in our own format, kept in the `plotters` folder of the CADCraft
settings directory:

| System | Folder |
|---|---|
| Linux and FreeBSD | `$XDG_CONFIG_HOME/cadcraft/plotters` or `~/.config/cadcraft/plotters` |
| macOS | `~/Library/Application Support/CADCraft/plotters` |
| Windows | `%APPDATA%\CADCraft\plotters` |

`CADCRAFT_CONFIG_DIR` replaces the settings directory; empty means none (`cadcraft-cli`:
`--config-dir`, which falls back to the same variable). On the web, devices last for the
session unless the host provides storage (`cmd::plotters::set_plotter_store`). Binary `.pc3`
files are not read; we haven't found a public specification of that format.

## System printers

The printers of the operating system follow the built-in devices, in the desktop app (not on
the web or in `cadcraft-cli`). They are listed and printed through the shared `craft-print`
spooler of craft-libs:

| System | Papers | Paper of the job |
|---|---|---|
| macOS, Linux (CUPS) | the queue's PPD (`/etc/cups/ppd`): its page sizes, with the printable area as margins; a queue without a readable PPD (a driverless queue) takes the papers and printable areas craft-print reports (`media_catalog`, `paper_margins`) | the queue's keyword for the paper (the PPD's, or the one craft-print reported), as the `media` option |
| Windows | the driver's default paper with its printable area, then the standard sizes | the driver's paper of the sheet's size |

- A plot to a printer is the PDF the PDF device writes for the paper, sent at its exact size
  (no fitting: the plot's scale is already applied). A landscape sheet is turned onto a portrait
  page, since printers feed portrait sheets.
- PLOT prints when its `device` names the printer and no `path` is given: it returns the
  spooler's `job` instead of a file, and takes `copies` (1–999). The Plot dialog shows Number
  of copies, and `-PLOT` asks for no file name. A plot of a layout whose page setup names a
  printer, without naming it (PUBLISH does this), a `path`, and EXPORTPDF write the PDF.
- One job is one sheet: `layouts` with several sheets is refused for a printer, since they
  would all be printed on one paper.
- The sheet plotted (`layout`, else the one sheet `layouts` names) is printed on the printer's
  paper of that name and size, else the printer's paper of the same size (a bordered one before
  a borderless one). A sheet sized with `width`/`height` takes the printer's paper of that size,
  in model space too. A sheet the printer has no paper of its size for is refused, even when a
  paper of the printer has the sheet's paper name.
- A CUPS queue without a PPD (a driverless queue the system made on the fly, or one whose PPD
  can't be read or has no papers) is listed with the papers craft-print reports. A queue whose
  papers can't be read is listed without papers, and a plot to it is refused. A paper the printer
  no longer offers is refused rather than printed on its default paper; on Windows craft-print
  refuses a sheet size the driver has no paper for.
- A paper whose printable area the printer has not given yet has unknown margins, `null` in
  PLOTTERMANAGER's `get`, not margins of 0. A page setup that takes such a paper keeps its own
  margins, and a plot on it sends none (a layout's margins turn with the sheet when the plot
  turns it). `set` takes `null` as a paper's `margins` too, so a paper read with `get` can be
  sent back unchanged.
- The list is made in the background and kept for 5 seconds; dialogs never wait for it, and a
  command naming a printer waits for the first listing for up to 10 seconds. A listing that
  runs past a minute is no longer waited for, and no other starts until it ends. On Windows a
  driver that doesn't answer within 3 seconds is left out of that listing.
- The driverless CUPS queues of one listing share 3 seconds in total, with at most four asked at
  once. All their papers are asked before any printable area, the queue asked longest ago first.
  A queue's last answer is kept for a minute: a late answer shows at the next listing, which goes
  on with the printable areas still missing (a paper the printer gave none for isn't asked again
  within that minute), and a plot to the queue uses it without asking again. A plot to such a
  queue more than a minute after its papers were read asks the printer again, which can take
  several seconds, and longer if it doesn't answer.
- While the printers are being listed, the Plot dialog holds OK unless its device is built in
  or a printer already listed (a user plotter may yet turn out to share a printer's name), and
  OK looks the device up again, so a printer listed since prints. Print... from a preview waits
  with it, and is dropped if the dialog is closed.
- PLOTTERMANAGER lists printers as `system`; they can't be edited or deleted, but `new` can
  copy one into a user device.

## Files

`<name>.plotter.json`, UTF-8 JSON with a format marker:

```json
{
  "cadcraftPlotter": 1,
  "name": "Office A3",
  "description": "Raster proofs",
  "output": "png",
  "resolution": 150,
  "orientation": "landscape",
  "defaultPaper": "A3 borderless",
  "papers": [
    { "name": "A3 borderless", "width": 297, "height": 420, "margins": [0, 0, 0, 0] },
    { "name": "ISO A4 (210.00 x 297.00 MM)", "width": 210, "height": 297, "margins": [5, 5, 5, 5] }
  ]
}
```

- `output` is `pdf`, `png`, `jpg` or `svg`.
- `resolution` is in dots per inch (50–2400) and applies to PNG and JPEG. A PNG or JPEG plot holds at most
  40 megapixels and 16384 pixels a side; a sheet past that is drawn at a lower resolution, and the plot says which.
- `orientation` (`portrait` or `landscape`) is used when a page setup switches to the device.
- Paper sizes are in millimetres on the portrait sheet. `margins` are left, bottom, right and
  top, in mm; `null` when they are not known (a copy of a printer's paper whose printable area
  the printer had not given), and no margins when the field is missing.

Reading fixes hostile values:

- Sizes are kept within 1–5080 mm, and width and height are swapped to portrait.
- Margins are kept within 0–1000 mm. Margins that leave no printable area are dropped.
- Paper names are unique, and a device keeps at most 512 papers.
- A missing or unknown `defaultPaper` becomes the first paper.
- Files over 1 MB are refused.

In the file name, characters other than letters, digits, spaces and `-_()+,` become `_`.

## Commands

- `plottermanager {action, …}` (also **File ▸ Plotter Manager...**) manages the devices:
  - `list` (the default) shows the built-in devices first.
  - `get {name}` returns a device.
  - `new {name, from?, output?, …}` copies `from`, or the built-in device for `output` with
    the standard papers.
  - `set {name, description?, output?, resolution?, orientation?, defaultPaper?, paper?: {name,
    width, height, margins?}, removePaper?}` edits a device. `paper` adds a paper or replaces
    the one of that name. `margins` is `[left, bottom, right, top]` in mm, or `null` for unknown
    margins (as `get` gives them for a printer paper whose printable area isn't known yet).
  - `delete {name}` removes a device.
  - `load {text, name?}` stores a device file's contents.
  - `save {name, path?}` writes the file to `path`, or returns it as `text`.

  Built-in devices can't be edited or deleted.
- Typed `PLOTTERMANAGER` or `-PLOTTERMANAGER` prompts for an option:
  - `?` lists the devices.
  - `New` asks for a name and an output (`Pdf`, `PNg`, `Jpg`, `Svg`).
  - `Delete` asks for a device.
  - `Paper` asks for a device, a paper name and `width,height` in mm, and adds that paper.
- `pagesetup {layout, device, paper?}` sets the layout's device. `paper` names one of the
  device's papers, or a standard size by its short name (`A3`, `Letter`). The paper's
  margins become the layout's printable area. Without `paper`, a device change keeps the
  current paper if the device has it, else takes the device's default paper. A device change
  also takes the device's orientation unless `landscape` is given. `device: "None"` clears it.
- `plot {device?, paper?, …}` plots with `device`, or with the layout's page setup device.
  - The device sets the output and resolution.
  - `paper` (one of the device's papers) sets the size and margins for this plot.
  - A model-space plot without `paper`, `width` and `height` uses the device's default paper and
    orientation.
  - For Model plots, `center` defaults to `true`, preserving the existing centered output. Set
    `center: false` with `offset: [x, y]` to place the plotted bounds' lower-left corner from the
    printable area's lower-left origin; offsets are millimetres, default to `[0, 0]`, and are
    bounded to ±100,000 mm. PDF, PNG and JPEG support these controls. SVG plots keep their extents view;
    an active offset is rejected rather than ignored. A layout's saved plot window or extents sit by its
    page setup's centring and plot offset, or by the call's `center` and `offset` (an `offset` without
    `center` places the plot there). For the Layout area, PDF, PNG, JPEG and preview use the saved offset
    from the sheet corner, ignoring margins, centring and the call's offset. The move stays in
    millimetres at any scale. Quarter turns exchange the axes. The paper edge clips the result.
    Explicit `fit: true` still centres the fitted drawing. SVG places a saved window as above
    and shows the unshifted sheet for Layout and saved extents. `previewOf: "svg"` with `output: "png"`
    draws a layout as its SVG plot has it; the Plot dialog's Preview asks for it on an SVG device.
  - For Model plots, `plotArea: "window"` with `window: [[x1, y1], [x2, y2]]` plots that rectangle.
    `twist` (degrees) is the twist of the view the window was picked in: the window is square to
    that view, where it must have a width and a height, and the plot is turned with it alone,
    whatever view is current. Without `twist` the corners are taken as given and turned with the
    current view. A `window` sent with its `twist` needs no `plotArea`.
  - `exportpdf` takes the same options and always writes PDF. Typed, or chosen from the **File** menu,
    it opens the Plot dialog without a printer; its OK asks for the PDF file.
- `plotwindow {p1, p2}` takes two corners (drawing coordinates) picked in the current view and
  returns `{window, twist}`. Pass both to `plot`: in a turned view the corners alone are another
  rectangle.

Model-space PDF plots apply the device paper's margins as the printable area (#633; `io/src/pdf.rs`),
as PNG and JPEG plots do. SVG plots show a layout's whole sheet. If the page setup has a saved window, SVG
places it on the printable area as PDF, PNG and JPEG do. The drawing is clipped to the window and the
printable area. In model space, SVG shows the extents or the window given.

## At the command line: -PLOT and -PAGESETUP

Typed `PLOT` and `PAGESETUP` open their dialogs. `-PLOT` and `-PAGESETUP` ask for the same
options at the command line instead, one question at a time, so a script (`.scr`) or an AutoLISP
`(command …)` can set a layout's paper and plot it. They run the `plot` and `pagesetup` commands
above with the answers and add no plot behaviour of their own.

`-PLOT` first asks **Use the detailed configuration? [Yes/No]**.

- **Yes** (the long form) asks, in this order:
  1. the layout (`Model` or a layout name; default the current tab);
  2. the output device (default the layout's, or `None`);
  3. the paper size (default the layout's paper, or the device's default paper);
  4. the paper units, `Inches` or `Millimeters`, which the scale and the offset are given in;
  5. the orientation, `Portrait` or `Landscape`;
  6. whether to plot upside down;
  7. the plot area: `Display`, `Extents`, `Limits`, `View` or `Window` on the Model tab (`Window`
     then asks two corners, `View` a model space view's name); on a layout, what a plot of it
     covers: `Layout`, its sheet, or `Window` or `Extents` when its page setup stores a plot window
     or the extents (`Layout` is then refused: change the stored area with `-PAGESETUP`, or give
     the scripted `plot` command `fit: false` without a `scale` for the plain sheet). An SVG device
     plots the whole sheet for saved extents, so it offers `Layout` there;
  8. the scale, as `plotted units=drawing units` (`1=50`), or `Fit`;
  9. the offset in the chosen paper units. For the Layout area, PDF, PNG and JPEG show the stored
     offset. Press Enter or type the displayed pair to confirm it. A fitted sheet or an SVG
     sheet shows only `0,0`. Model and stored windows or extents take `x,y` or `Center`, with
     the stored placement as the default for windows and extents. Model SVG takes only `Center`;
  10. whether to plot with plot styles, then the plot style table (`.` for none);
  11. whether to plot with lineweights;
  12. on the Model tab the shade plot setting; on a layout whether lineweights scale with the
      plot scale, whether paper space is plotted first and whether paper space objects are hidden.
- **No** (the short form) asks the layout, a page setup name and the output device, and plots the
  layout as its page setup says.

Both forms end with the file name (default `<drawing>-<layout>.pdf` beside the drawing, with the
file type the device writes), **Save these changes to the page setup? [Yes/No]** and **Go ahead
with the plot? [Yes/No]**. Saving stores the answers on the layout as `pagesetup` does, also when the plot is
declined. A plot that fails (the file cannot be written, say) stores nothing, even with both
answered Yes: the command tells why and ends, and the page setup stays as it was.

`-PAGESETUP` asks the layout and then questions 2 to 12 as on a layout, and stores the answers.
Its plot area question shows the area the page setup stores, which a drawing file may have set to
another one than the sheet; Enter keeps it and `Layout` sets it back to the sheet.
When you choose or keep `Layout`, the offset question shows the saved pair. Enter keeps it.
Typing a pair stores it, including `0,0` to clear a previous offset.

- Enter takes the default the question shows; on a layout the defaults are its page setup.
- `?` at the layout, device, paper and plot style table questions lists the choices.
- A name question (layout, page setup, device, paper, view, table, file) takes the rest of its
  script line, so names may hold spaces; the other answers of a line are separated by spaces.
- A wrong answer is told and the question is asked again. So is an answer that is not available
  yet, which is never accepted without effect: a named page setup, plotting upside down, a
  hidden, shaded or rendered plot, a plot area other than the one a plot of the layout covers
  or a different offset from the one shown for a whole sheet in `-PLOT`, an offset for an SVG plot of model space, drawing
  limits without an area, a twisted view, a file name whose type is not the one the device
  writes, scaling lineweights, plotting paper space first, hiding paper space objects, and
  saving a page setup on the Model tab (model space stores none).
- The plot and the saved page setup use the same sheet: Enter at the paper question keeps the
  layout's paper with its margins, unless the device was changed and has other margins for that
  paper, which both then take; a turned orientation turns the margins in both. Enter at the paper
  units question saves the units it shows.
- The command ends without a plot when the device is `None` (a page setup may have no device, a
  plot needs one) and when the plot style table named does not exist.
- Esc ends the command with nothing plotted and nothing stored. `-PAGESETUP`, and a `-PLOT`
  that saves, are one undo step.

```
-PLOT Y
Layout1
CADCraft PDF
A3
M L N L 1=1 0,0 Y
monochrome.ctb
Y N N N
C:/out/sheet.pdf
N Y
```

```lisp
(command "_-PAGESETUP" "Layout1" "CADCraft PDF" "A3" "_M" "_L" "_N" "_L" "1=1" "0,0"
         "_Y" "monochrome.ctb" "_Y" "_N" "_N" "_N")
```

## The scale in the dialogs

With Fit to paper off, the Page Setup Manager and, for Model, the Plot and Export to PDF dialogs
take the scale in two ways:

- **Scale** lists the drawing's scales (`SCALELISTEDIT`) and the usual reductions the list lacks, to
  1:5000. It shows `Custom` for any other scale.
- Under it stands the same scale as a length on paper and the drawing units it shows, `1 mm = 50
  drawing units`. A drawing in metres at 1:50 is `1000 mm = 50 drawing units`. A ratio typed in
  either field (`1:50`) sets both; inches on paper also take a fraction, `1/4`.

The length is in the layout's paper units; on Model it is in inches for an ANSI, ARCH or Legal sheet
and in millimetres for any other. `pagesetup` and `plot` keep taking `scale` as one number or a ratio.

## Plot transparency

Objects plot with their transparency (their own, their layer's when ByLayer, the block
reference's when ByBlock) only when asked, as in AutoCAD:

- `pagesetup {layout, plotTransparency: bool}` stores the layout's "Plot transparency" (off by
  default). The Page Setup Manager and the Plot dialog have the checkbox.
- `plot {plotTransparency?: bool}` (and `exportpdf`, `preview`) overrides it for one plot.
  Model-space plots have it off unless asked.
- `PLOTTRANSPARENCYOVERRIDE` decides first: 0 never plots transparency, 1 (default) uses the
  setting above, 2 always plots it.

PDF plots write it as alpha (`/ExtGState` with `/ca` and `/CA`), PNG and JPEG plots blend it, SVG plots use
`opacity`. A plot without transparency is written exactly as before. The DXF plot layout flags
have no bit for the option, so it isn't saved in DXF or DWG files.

On screen, `TRANSPARENCYDISPLAY` (on by default; the status bar's Transparency button) shows
transparency; PNG, JPEG and SVG exports of a drawing always draw it.
