<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

# Plot Styles for ISO A3 Metric Drawings

CADCraft ships with clean-room built-in colour-dependent (`.ctb`) and named (`.stb`) plot style tables (see `docs/plot-styles.md` upstream). No vendor `.ctb` binaries are needed for standard ISO A3 metric PDF/PNG/SVG proofs.

## Built-in Tables Recommended for These Fixtures

| Table | Behaviour | Typical ISO A3 Metric Use Case |
|---|---|---|
| `monochrome.ctb` | Maps every ACI index colour (`Color_1` … `Color_255`) to solid black while preserving entity/layer lineweights and true-colour overrides. | Final architectural/structural A3 PDF sheets where `A-WALL` (0.35 mm), `A-DOOR` (0.18 mm), `A-ANNO-DIMS` (0.13 mm), and `A-GRID` (0.13 mm) rely on lineweight hierarchy rather than hue. |
| `grayscale.ctb` | Converts each colour to grey using Rec. 709 luminance weights (`grayscale: true`), keeping lineweights and screening intact. | Review proofs where muted grey grids (`A-GRID`, ACI 8) and dimension/note layers remain visually distinct from primary wall geometry (`A-WALL`, ACI 7 printing black). |

## Key Rules from CADCraft Plot-Style Engine

- **Index colours vs. true colours:** In `.ctb` mode, `Color_7` prints black; objects with explicit RGB true colours keep their own hue while still inheriting `grayscale`, `screening`, `linetype`, `lineweight`, `end`, `join`, and `fill` from their nearest ACI style.
- **Settings directory override:** Custom JSON plot style tables (`<name>.ctb.json` or `<name>.stb.json`) can be placed in the `plotstyles` folder inside the CADCraft settings directory (`CADCRAFT_CONFIG_DIR`, or platform defaults: `~/.config/cadcraft/plotstyles`, `~/Library/Application Support/CADCraft/plotstyles`, `%APPDATA%\CADCraft\plotstyles`).
- **Pairing with the sample plotter:** Copy `plotters/iso_a3_metric_proof.plotter.json` into `<config-dir>/plotters/` and plot any fixture in `fixtures/` to `ISO A3 (297.00 x 420.00 MM)` in landscape orientation using `monochrome.ctb` or `grayscale.ctb`.
