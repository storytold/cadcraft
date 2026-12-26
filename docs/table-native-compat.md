# Native table compatibility through craft-dwg

CADCraft reads and writes DWG through `craft-dwg` from `craft-libs` at
`85856141f16244b6487273426b6b72973bc1225c`, which pins `acadrust` 0.6.9 at
`storytold/acadrust` commit `468b9d8e317755209020d5d3f2f1c8a76210c47f`. They are
git dependencies resolved by Cargo (`cargo tree -i acadrust`, `Cargo.lock`):
CADCraft has no local copy, vendor patch, or metadata-only pin.

## Guaranteed at the bridge boundary

For an acadrust document sent through `craft_dwg::dxf_to_dwg` and read back with
`DwgReader`, and likewise after `craft_dwg::dwg_to_dxf` + `DxfReader`, acadrust
0.6.9 preserves:

- modern **ACAD_TABLE** content inline in the entity: each FIELD cell keeps
  `TableCellContentType::Field` and its non-null `field_handle`;
- the **FIELDLIST** that names the same primary FIELD handles the cells use;
- **linked cells** and their **DATALINK** link: `has_linked_data`, the DataLink
  handle and linked range, and the typed `ACEXCEL_UPDATEOPTIONS` /
  `ACEXCEL_CONNECTION_STRING` / `ACEXCEL_SOURCEDATE` data map;
- **inactive layouts**: the table keeps its owning `*Paper_SpaceN` block and
  entity mode 0 (owned), rather than the active paper-space mode 1.

## Limits of the CADCraft model

CADCraft's `cadcraft_doc::Table` does not store FIELD cells and has no Sheet Set
field-cell command. Native XLSX data links are not modelled either; see
`docs/gaps.md` (`no FIELD`, CSV data links via CADCraft xdata). A
CADCraft-model read + write is therefore not a guarantee for those fixtures:
it can drop the primary FIELD handles (cells then point at the content-copy
fields) and zero the FIELDLIST. The bridge tests below use native acadrust
documents to isolate what craft-dwg/acadrust guarantee; they do not claim
CADCraft authoring support.

## Tests

`crates/io/tests/it/table_native_bridge.rs` (gated like the other native DWG
tests) contains:

- `table_fields_stay_inline_on_inactive_layout_through_craft_dwg`: FIELD handles,
  FIELDLIST, owner and entity mode for a table on Layout3;
- `linked_cell_and_acexcel_data_map_stay_inline_through_craft_dwg`: linked cell
  anchor and the full typed DataLink map, through DXF -> DWG and back.

The documents are built in memory (no fixtures, absolute paths or hash-order assumptions):
```sh
cargo test -p cadcraft-io --test it table_native_bridge --locked
```
