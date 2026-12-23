# Blueprints and storeys

Lay another drawing or sketch beneath the one you are working on, snap to it and trace it,
without changing it. That is the **blueprint**: last year's version of a product under this
year's, a concept sketch under the clean drawing, one variant of a layout under the next, the
floor below under the floor you are drawing.

A drawing that uses this is a stack of levels, called **storeys** in the commands (the way
architectural CAD does it with floors). The name comes from buildings; nothing else is assumed,
there is no building model, and everything stays 2D drafting. A storey is a level of the drawing,
whatever it holds. The interface says "Blueprints" and "Level" unless you choose the building
words (Options ▸ Blueprints).

A drawing has no storeys until you ask for them, and without them nothing looks or works
differently.

## Quick start

- **Format ▸ Blueprints ▸ Import Drawing as Blueprint** asks for a DXF or DWG file and lays it
  beneath the open drawing, at its own coordinates. Everything drawn so far stays where it is, on
  a level called "Drawing"; the file is a level below it.
- Or start from what is open: **Window ▸ Blueprints Palette**, then **Levels from Setup** or
  **New Level**.

## Two independent switches: layers and storeys

- A **layer** is a trade that runs through the whole building: walls, plumbing, furniture,
  dimensions. Turning a layer off hides it **on every storey**.
- A **storey** is a property of each object. You always work on one storey, the **current** one:
  only its objects are shown, selected and changed.

An object shows when both allow it. "Plumbing off" means no plumbing, whichever storey you are on.

## The blueprint (ghost storey)

Any other storey can lie beneath the current one as a **blueprint**: drawn in one colour (a light beige
unless you choose another), under everything on the current storey. You can **snap** to it, and
nothing else: it is never selected, picked or changed, by a command, a grip or a script. The
ghost follows the layer switches too. Colour fills behind its text, table cells and hatch patterns are
left out: in one colour they would hide what they lie behind. It is not plotted, not in an exported PDF, SVG or PNG, and not
shown through layout viewports.
Which storey is the blueprint lasts for the session; it is not saved.

## Working with storeys

The storeys palette is not part of the default layout: Window ▸ Blueprints Palette (Storeys
Palette with the building words) opens it between Layers and Properties. It lists the storeys from top to bottom, each with its **number**: the start storey is 0, the
storeys above it count 1, 2, 3, those below -1, -2. A name is yours ("Floor 2", "Roof",
"Version 2019"); the number is not, it follows the order.

- **Click** a storey to go to it.
- **Double-click** a name to rename it in place (Enter keeps it, Esc goes back).
- The **blueprint mark** in front of a storey is lit on the storey drawn beneath; click it on
  another storey to show that one instead, or on the lit one to hide it.
- **Right-click** a storey: go to it, show or hide it as the blueprint, make it the start storey,
  rename it, add a storey above or below it (named at once), move it up or down, delete it.
- **Import Drawing as Blueprint** asks for a drawing file and lays it beneath.
- **Settings…** opens the settings (Options ▸ Blueprints), with the blueprint colours for a dark
  and a light drawing area.

Wherever a storey to go to, show, copy or move to is asked for by name, its number works too
(`STOREY` then `-1`). Renaming, reordering and deleting take the name only, so a mistyped name never
hits a storey it happens to number.

### Start setup

Options ▸ Blueprints holds the **start setup**: a list of storeys, top first, and the start storey
among them. Two are ready:

| Setup | Storeys (top first) | Start (0) |
|---|---|---|
| Neutral (default) | Drawing 2, Drawing 1, Drawing, Blueprint 1, Blueprint 2, Blueprint 3 | Drawing |
| Building | Roof, Floor 2, Floor 1, Ground Floor, Basement 1, Basement 2 | Ground Floor |

"Apply to This Drawing" gives the open drawing the setup when it has no storeys yet, everything in
it on the start storey. If every drawing of yours is a stack, tick "New drawings, and opened
drawings without levels, get these levels" (off by default): a new drawing then opens on its start
storey, and a drawing without storeys gets the setup when it is opened. A drawing that has storeys
always opens on its own start storey.

**Shortcuts are yours**, like every command's: Level Above (Ctrl+PageUp), Level Below
(Ctrl+PageDown), Blueprint On/Off (Ctrl+Shift+G) and Choose Blueprint… (Ctrl+G) come with one, Go
to Level… has none. Change them in Tools ▸ Customize ▸ Keyboard Shortcuts… (Options ▸ Blueprints
has a button for it); a key you give a storey command wins over another command's, and the
dialog says which command lost it. On the number keys, for instance: Ctrl+4 go to storey, Ctrl+5
down, Ctrl+6 up, Ctrl+7 choose blueprint, Ctrl+0 blueprint on/off.
Blueprint on/off works while a command runs. Going to another storey ends the command first: what it
drew stays on the storey it was drawn on.

| Command | What it does |
|---|---|
| `STOREY` | Lists the storeys. Typed: a storey's name makes it current; New, Rename, Delete, Ghost |
| `storey.new {name, below?, current?}` | A new storey above (or below) the current one. **The first storey takes everything drawn so far.** |
| `storey.current {name}`, `storey.up`, `storey.down` | Go to a storey (by name or number; the selection is cleared) |
| `storey.home {name}` | The start storey: number 0, the drawing opens on it |
| `storey.template {names?, start?}` | Storeys for a drawing without them (default: the setup new drawings get, else Neutral), everything on the start storey (the first name unless `start` says another) |
| `storey.ghost {name \| null, color?: "#rrggbb" \| null}` | The blueprint, and a colour for it in this drawing (null: the one in the settings again) |
| `storey.ghost.toggle`, `storey.ghost.up`, `storey.ghost.down` | Blueprint off and on again (the last one, else the storey below); the next storey up or down as the blueprint |
| `storey.rename {name, newName}`, `storey.order {name, index}` | Rename, reorder (index 0 is the bottom) |
| `storey.delete {name}` | Delete an empty storey; deleting the last one turns storeys off |
| `STOREYCOPY {handles?, to: name \| [names]}` | Copy objects to other storeys, in place |
| `STOREYMOVE {handles?, to}` | Move objects to another storey; objects on locked layers stay |
| `storey.import {file, name?, ghost?}` | Another office's plan (DXF/DWG) as a new storey at its own coordinates, with its own layers, shown as the ghost. In a drawing without storeys, what is drawn becomes the start storey "Drawing", the plan the one beneath it |

Undo takes back edits, never the storey you are looking at. That holds for the Undo option inside a
command too, and a LISP routine that only goes to another storey leaves no undo step. While a
routine runs or asks for input, the storey stays the one it works on.

## What lands where

- Everything you draw, paste, insert or explode lands on the current storey. A pasted object
  lands where you paste it, not where it was copied.
- Objects inside blocks and in paper space have no storey; a block shows whole wherever its
  reference is.
- **Layers and block definitions belong to the whole building.** Commands that act on the
  drawing's tables reach every storey, as they should: renaming, merging or deleting a layer
  (LAYDEL deletes that layer's objects on every storey), editing a block (every reference shows
  the new definition, on every storey), replacing a block, styles, table formulas and data links,
  parameters, AUDIT, and ATTIN (ATTOUT writes the attributes of every storey, ATTIN reads them
  back). FIND, QSELECT, OVERKILL, ISOLATEOBJECTS, COUNT (of a space), LOOPS, SHAPES,
  PDFBOOK (its sheet frames), EXPLODE Proxies, HATCHTOBACK, TEXTTOFRONT and the like take the current storey's objects, and
  so do the lists scripts read (`entities`, `texts`, `drawing.inspect`) and DATAEXTRACTION. Any other command that would change an
  object of another storey is taken back with a message.
- COMPARE shows what differs on the current storey, while that storey is current; COMPAREEXPORT
  writes that storey only. An object moved to another storey counts as changed.
- A constraint on another storey that no longer holds (another program moved its objects) waits
  until that storey is current, or until a parameter it depends on changes.
- **No links between storeys.** A dimension measured from the ghost is not associative to it;
  STOREYCOPY links the copies to each other (a copied dimension follows its copied line) and drops
  links to anything not copied; STOREYMOVE drops links and constraints that would cross storeys (a dimensional constraint another expression
  uses keeps the move from happening, as with DELCONSTRAINT).

## In files

The storey list and the current storey are CADCraft's `CADCRAFT_STOREYS` XRECORD; each object's
storey is its xdata of the registered application `CADCRAFT_STOREY`. Both travel through DXF and
DWG. Other programs keep them and show every storey at once; objects they add have no storey and
join the current storey when the drawing is opened in CADCraft again.

`storey.import` brings the plan's blocks along; a block whose name the drawing already uses comes
under a name of its own (`DOOR$IMPORT1`), so the other office's DOOR and yours stay apart. The plan's
images (those in its xrefs too) and xrefs are loaded from beside the plan's file; what is missing is reported,
never replaced by a file of the same name beside your drawing. A file that has
storeys of its own comes in whole, all of them on the one new storey; the command says so.

A layout saved as a template (LAYOUT SAveas) takes no storeys along: they belong to model space.

An xref edited in place (REFEDIT) keeps its own storeys: REFCLOSE leaves the file's objects on the
storeys they had there. While a reference is edited, `storey.import` and STOREYCOPY are refused,
and what is drawn on another storey meanwhile stays there instead of going into the block.

## Not yet

- A storey per layout viewport (a sheet with two storeys side by side): viewports show the
  current storey.
- Snapping inside an active layout viewport can still find the ghost, though it is not drawn there.
- Objects copied in another program from one storeys drawing into another keep their storey id,
  which may name a different storey there.
