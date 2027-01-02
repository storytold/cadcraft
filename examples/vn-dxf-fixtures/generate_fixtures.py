# SPDX-License-Identifier: MIT OR Apache-2.0
"""Generate synthetic Vietnamese UTF-8 R2018 DXF test fixtures for CADCraft.

All geometry, annotations, dimensions, schedules, and XDATA records are
synthesized from scratch in 1:1 mm model space (``$INSUNITS=4``, ``$DIMLFAC=1.0``).
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import math
from pathlib import Path
import sys
from typing import Iterable, Sequence

import ezdxf
from ezdxf.document import Drawing
from ezdxf.entities import DXFGraphic

APPID_SAMPLE_META = "CADCRAFT_SAMPLE_META"
INSUNITS_MILLIMETERS = 4
DIMLFAC_ONE_TO_ONE = 1.0
DXF_VERSION = "R2018"

VN_SAMPLE_TITLE = "MẶT BẰNG MẪU — TỶ LỆ 1:100"
VN_SAMPLE_COLUMN = "Cột bê tông 400×400"
VN_SAMPLE_ROOM = "Phòng kỹ thuật — Đọc/ghi Unicode"

SCHEDULE_COLUMNS: tuple[tuple[str, float], ...] = (
    ("KÝ HIỆU", 1600.0),
    ("KÍCH THƯỚC (mm)", 2600.0),
    ("SỐ LƯỢNG", 1600.0),
    ("GHI CHÚ", 4400.0),
)
SCHEDULE_HEADERS: tuple[str, ...] = tuple(name for name, _ in SCHEDULE_COLUMNS)
SCHEDULE_ROWS: tuple[tuple[str, str, str, str], ...] = (
    ("C1", "400 × 400", "4", "Cột bê tông góc gian mẫu"),
    ("T1", "200 × 4000", "2", "Tường bao trục 1–2"),
    ("D1", "900 × 2200", "1", "Cửa đi 1 cánh mở trong"),
)


@dataclass(frozen=True)
class FixtureAuditSummary:
    """Verification report for one generated DXF fixture."""

    path: Path
    size_bytes: int
    entity_count: int
    audit_errors: int
    audit_fixes: int
    insunits: int
    dimlfac: float


def _create_metric_r2018_doc() -> Drawing:
    """Create a fresh R2018 metric (1:1 mm) DXF document with standard setup."""
    doc = ezdxf.new(DXF_VERSION, setup=True)
    doc.header["$INSUNITS"] = INSUNITS_MILLIMETERS
    doc.header["$MEASUREMENT"] = 1
    doc.header["$DIMLFAC"] = DIMLFAC_ONE_TO_ONE
    doc.header["$LUNITS"] = 2
    doc.header["$LUPREC"] = 0
    if "VN_ARIAL" not in doc.styles:
        doc.styles.add("VN_ARIAL", font="arial.ttf")
    return doc


def _setup_layers(doc: Drawing, specs: Sequence[tuple[str, int, str, int]]) -> None:
    """Create or update layers from ``(name, aci_color, linetype, lineweight)`` tuples."""
    for name, color, linetype, lineweight in specs:
        resolved_lt = linetype if linetype in doc.linetypes else "Continuous"
        if name in doc.layers:
            layer = doc.layers.get(name)
            layer.color = color
            layer.dxf.linetype = resolved_lt
            layer.dxf.lineweight = lineweight
        else:
            doc.layers.add(name=name, color=color, linetype=resolved_lt, lineweight=lineweight)


def build_unicode_mtext_and_shx(output_path: Path) -> Path:
    """Generate ``vn_unicode_mtext_and_shx.dxf`` for UTF-8 and SHX testing."""
    doc = _create_metric_r2018_doc()
    if "VN_SHX_FALLBACK" not in doc.styles:
        doc.styles.add("VN_SHX_FALLBACK", font="txt.shx")

    _setup_layers(
        doc,
        [("A-BORDER", 8, "Continuous", 25), ("A-ANNO-TEXT", 7, "Continuous", 18), ("A-ANNO-NOTE", 3, "Continuous", 15)],
    )
    msp = doc.modelspace()
    msp.add_lwpolyline(
        [(0.0, 0.0), (16000.0, 0.0), (16000.0, 10000.0), (0.0, 10000.0)],
        close=True,
        dxfattribs={"layer": "A-BORDER"},
    )

    mtext_specs: Sequence[tuple[str, str, float, float, tuple[float, float]]] = (
        (f"{{\\H1.4x;{VN_SAMPLE_TITLE}}}\\PĐơn vị: mm (1:1) — Kiểm thử Unicode UTF-8", "A-ANNO-TEXT", 300.0, 14000.0, (800.0, 9000.0)),
        (f"{VN_SAMPLE_COLUMN}\\P{{\\H0.85x;Thép chủ 8Ø18 — Đai Ø8a150 — Bê tông B25}}", "A-ANNO-NOTE", 240.0, 12000.0, (800.0, 6800.0)),
        (f"{VN_SAMPLE_ROOM}\\P{{\\H0.9x;Bảng nguyên âm tiếng Việt: Ă Â Đ Ê Ô Ơ Ư / ă â đ ê ô ơ ư}}", "A-ANNO-NOTE", 240.0, 14000.0, (800.0, 4800.0)),
    )
    for payload, layer, char_h, width, loc in mtext_specs:
        ent = msp.add_mtext(payload, dxfattribs={"layer": layer, "style": "VN_ARIAL", "char_height": char_h, "width": width})
        ent.set_location(loc)

    single_lines: Sequence[tuple[str, str, tuple[float, float]]] = (
        (VN_SAMPLE_TITLE, "VN_ARIAL", (800.0, 3100.0)),
        (VN_SAMPLE_COLUMN, "VN_ARIAL", (800.0, 2400.0)),
        (VN_SAMPLE_ROOM, "VN_ARIAL", (800.0, 1700.0)),
        (f"SHX FALLBACK: {VN_SAMPLE_COLUMN} — {VN_SAMPLE_ROOM}", "VN_SHX_FALLBACK", (800.0, 1000.0)),
        ("SHX ASCII BASELINE: GRID A-1 / SCALE 1:1 MM", "VN_SHX_FALLBACK", (800.0, 400.0)),
    )
    for text_value, style_name, insert_xy in single_lines:
        msp.add_text(text_value, dxfattribs={"layer": "A-ANNO-TEXT", "style": style_name, "height": 220.0, "insert": insert_xy})

    doc.saveas(output_path)
    return output_path


def _draw_schedule_table(doc: Drawing, origin_x: float, origin_y: float) -> None:
    """Draw a synthetic Vietnamese component schedule table in model space."""
    msp = doc.modelspace()
    widths = [w for _, w in SCHEDULE_COLUMNS]
    col_x = [origin_x + sum(widths[:idx]) for idx in range(len(widths) + 1)]
    total_w = col_x[-1] - origin_x
    row_h, title_h = 650.0, 800.0
    all_rows: list[tuple[str, ...]] = [SCHEDULE_HEADERS, *SCHEDULE_ROWS]
    total_h = title_h + row_h * len(all_rows)
    title_y = origin_y + total_h - title_h
    text_layer = {"layer": "A-ANNO-TEXT"}

    msp.add_lwpolyline(
        [(origin_x, origin_y), (origin_x + total_w, origin_y), (origin_x + total_w, origin_y + total_h), (origin_x, origin_y + total_h)],
        close=True,
        dxfattribs=text_layer,
    )
    msp.add_line((origin_x, title_y), (origin_x + total_w, title_y), dxfattribs=text_layer)
    title = msp.add_mtext(
        "BẢNG THỐNG KÊ CẤU KIỆN MẪU (1:1 mm)",
        dxfattribs={"layer": "A-ANNO-TEXT", "style": "VN_ARIAL", "char_height": 240.0, "width": total_w - 200.0},
    )
    title.set_location((origin_x + 150.0, origin_y + total_h - 260.0))

    for sep_x in col_x[1:-1]:
        msp.add_line((sep_x, origin_y), (sep_x, title_y), dxfattribs=text_layer)

    for row_idx, row_values in enumerate(all_rows):
        row_top = title_y - row_idx * row_h
        row_bottom = row_top - row_h
        if row_idx > 0:
            msp.add_line((origin_x, row_top), (origin_x + total_w, row_top), dxfattribs=text_layer)
        for col_idx, cell_text in enumerate(row_values):
            mtext = msp.add_mtext(
                cell_text,
                dxfattribs={"layer": "A-ANNO-TEXT", "style": "VN_ARIAL", "char_height": 180.0, "width": widths[col_idx] - 160.0},
            )
            mtext.set_location((col_x[col_idx] + 100.0, row_bottom + 420.0))


def build_table_and_dimensions(output_path: Path) -> Path:
    """Generate ``vn_table_and_dimensions_1to1_mm.dxf`` (6000x4000 mm bay)."""
    doc = _create_metric_r2018_doc()
    _setup_layers(
        doc,
        [("A-GRID", 8, "CENTER", 13), ("A-WALL", 7, "Continuous", 35), ("A-DOOR", 3, "Continuous", 18), ("A-ANNO-DIMS", 2, "Continuous", 13), ("A-ANNO-TEXT", 7, "Continuous", 18)],
    )
    if "ISO_1TO1_MM" not in doc.dimstyles:
        dimstyle = doc.dimstyles.new("ISO_1TO1_MM")
        dimstyle.dxf.dimlfac = DIMLFAC_ONE_TO_ONE
        dimstyle.dxf.dimtxt = 220.0
        dimstyle.dxf.dimasz = 140.0
        dimstyle.dxf.dimexo = 100.0
        dimstyle.dxf.dimexe = 150.0
        dimstyle.dxf.dimdec = 0
        dimstyle.dxf.dimtxsty = "VN_ARIAL"

    msp = doc.modelspace()
    bay_w, bay_h, wall_t, ext = 6000.0, 4000.0, 200.0, 900.0

    for p1, p2 in (((0.0, -ext), (0.0, bay_h + ext)), ((bay_w, -ext), (bay_w, bay_h + ext)), ((-ext, 0.0), (bay_w + ext, 0.0)), ((-ext, bay_h), (bay_w + ext, bay_h))):
        msp.add_line(p1, p2, dxfattribs={"layer": "A-GRID"})

    for center, label in (((0.0, bay_h + ext + 280.0), "1"), ((bay_w, bay_h + ext + 280.0), "2"), ((-ext - 280.0, 0.0), "A"), ((-ext - 280.0, bay_h), "B")):
        msp.add_circle(center, radius=280.0, dxfattribs={"layer": "A-GRID"})
        lbl = msp.add_text(label, dxfattribs={"layer": "A-ANNO-TEXT", "style": "VN_ARIAL", "height": 220.0})
        lbl.set_placement(center, align=ezdxf.enums.TextEntityAlignment.MIDDLE_CENTER)

    door_x0, door_w = 2550.0, 900.0
    door_x1 = door_x0 + door_w
    wall_polygons: Sequence[list[tuple[float, float]]] = (
        [(0.0, 0.0), (door_x0, 0.0), (door_x0, wall_t), (0.0, wall_t)],
        [(door_x1, 0.0), (bay_w, 0.0), (bay_w, wall_t), (door_x1, wall_t)],
        [(0.0, bay_h - wall_t), (bay_w, bay_h - wall_t), (bay_w, bay_h), (0.0, bay_h)],
        [(0.0, wall_t), (wall_t, wall_t), (wall_t, bay_h - wall_t), (0.0, bay_h - wall_t)],
        [(bay_w - wall_t, wall_t), (bay_w, wall_t), (bay_w, bay_h - wall_t), (bay_w - wall_t, bay_h - wall_t)],
    )
    for polygon in wall_polygons:
        msp.add_lwpolyline(polygon, close=True, dxfattribs={"layer": "A-WALL"})

    hinge = (door_x0, wall_t)
    msp.add_line(hinge, (door_x0, wall_t + door_w), dxfattribs={"layer": "A-DOOR"})
    msp.add_arc(center=hinge, radius=door_w, start_angle=0.0, end_angle=90.0, dxfattribs={"layer": "A-DOOR"})

    dim_attr = {"layer": "A-ANNO-DIMS"}
    msp.add_linear_dim(base=(bay_w / 2.0, -700.0), p1=(0.0, 0.0), p2=(bay_w, 0.0), dimstyle="ISO_1TO1_MM", dxfattribs=dim_attr).render()
    msp.add_linear_dim(base=(-700.0, bay_h / 2.0), p1=(0.0, 0.0), p2=(0.0, bay_h), angle=90.0, dimstyle="ISO_1TO1_MM", dxfattribs=dim_attr).render()
    msp.add_aligned_dim(p1=(0.0, 0.0), p2=(bay_w, bay_h), distance=450.0, dimstyle="ISO_1TO1_MM", dxfattribs=dim_attr).render()

    room_label = msp.add_mtext(
        "GIAN MẪU 6000×4000 mm\\PTỷ lệ mô hình 1:1",
        dxfattribs={"layer": "A-ANNO-TEXT", "style": "VN_ARIAL", "char_height": 220.0, "width": 3600.0},
    )
    room_label.set_location((1200.0, 2300.0))
    _draw_schedule_table(doc, origin_x=8000.0, origin_y=0.0)

    doc.saveas(output_path)
    return output_path


def _attach_sample_xdata(
    entity: DXFGraphic, label: str, measure: float, code: int, anchor: tuple[float, float, float]
) -> None:
    """Attach group ``-3`` XDATA (1000, 1040, 1070, 1010) to a DXF entity."""
    entity.set_xdata(
        APPID_SAMPLE_META,
        [(1000, label), (1040, float(measure)), (1070, int(code)), (1010, anchor)],
    )


def build_xdata_and_curves(output_path: Path) -> Path:
    """Generate ``vn_xdata_group3_and_curves.dxf`` for XDATA and curve tests."""
    doc = _create_metric_r2018_doc()
    if APPID_SAMPLE_META not in doc.appids:
        doc.appids.add(APPID_SAMPLE_META)

    _setup_layers(
        doc,
        [("G-CURVE-LINE", 1, "Continuous", 25), ("G-CURVE-POLY", 4, "Continuous", 25), ("G-CURVE-ARC", 5, "Continuous", 25), ("G-ANNO-TEXT", 7, "Continuous", 18)],
    )
    msp = doc.modelspace()
    line_ent = msp.add_line((0.0, 0.0, 0.0), (5000.0, 0.0, 0.0), dxfattribs={"layer": "G-CURVE-LINE"})
    _attach_sample_xdata(line_ent, "Đoạn thẳng mẫu — LINE_01", 5000.0, 101, (2500.0, 0.0, 0.0))

    closed_poly = msp.add_lwpolyline(
        [(0.0, 1500.0), (4000.0, 1500.0), (4000.0, 4000.0), (0.0, 4000.0)],
        close=True,
        dxfattribs={"layer": "G-CURVE-POLY"},
    )
    _attach_sample_xdata(closed_poly, "Đa tuyến kín — LWPOLY_CLOSED_01", 13000.0, 201, (2000.0, 2750.0, 0.0))

    open_poly = msp.add_lwpolyline(
        [(0.0, 5200.0, 0.0, 0.0, 0.0), (2000.0, 5200.0, 0.0, 0.0, 0.5), (4000.0, 6200.0, 0.0, 0.0, 0.0), (5500.0, 5200.0, 0.0, 0.0, 0.0)],
        close=False,
        dxfattribs={"layer": "G-CURVE-POLY"},
    )
    _attach_sample_xdata(open_poly, "Đa tuyến hở có cung — LWPOLY_OPEN_02", 6412.5, 202, (2000.0, 5200.0, 0.0))

    circle_ent = msp.add_circle((7500.0, 2750.0), radius=1250.0, dxfattribs={"layer": "G-CURVE-ARC"})
    _attach_sample_xdata(circle_ent, "Đường tròn mẫu — CIRCLE_01", round(2.0 * math.pi * 1250.0, 3), 301, (7500.0, 2750.0, 0.0))

    arc_ent = msp.add_arc(center=(7500.0, 5500.0), radius=1000.0, start_angle=0.0, end_angle=135.0, dxfattribs={"layer": "G-CURVE-ARC"})
    _attach_sample_xdata(arc_ent, "Cung tròn mẫu — ARC_01", round(1000.0 * math.radians(135.0), 3), 302, (7500.0, 5500.0, 0.0))

    heavy_poly = msp.add_polyline2d([(0.0, -2200.0), (2000.0, -1400.0), (4000.0, -2200.0)], dxfattribs={"layer": "G-CURVE-POLY"})
    _attach_sample_xdata(heavy_poly, "Đa tuyến cổ điển — POLYLINE2D_ENTNEXT", 4308.132, 203, (2000.0, -1400.0, 0.0))

    marker_blk = doc.blocks.new(name="SAMPLE_TAG_MARKER")
    marker_blk.add_circle((0.0, 0.0), radius=300.0, dxfattribs={"layer": "G-ANNO-TEXT"})
    marker_blk.add_attdef(tag="TAG_ID", insert=(0.0, -100.0), dxfattribs={"layer": "G-ANNO-TEXT", "style": "VN_ARIAL", "height": 180.0})
    blk_ref = msp.add_blockref("SAMPLE_TAG_MARKER", insert=(7500.0, 0.0), dxfattribs={"layer": "G-ANNO-TEXT"})
    blk_ref.add_auto_attribs({"TAG_ID": "M01"})

    doc.saveas(output_path)
    return output_path


def _collect_all_text_payloads(doc: Drawing) -> list[str]:
    """Collect plain text values from TEXT, MTEXT, and ATTRIB entities."""
    payloads: list[str] = []
    for entity in doc.modelspace():
        dxftype = entity.dxftype()
        if dxftype == "TEXT":
            payloads.append(str(entity.dxf.text))
        elif dxftype == "MTEXT":
            payloads.append(entity.plain_text())
        elif dxftype == "INSERT":
            payloads.extend(str(attrib.dxf.text) for attrib in entity.attribs)
    return payloads


def verify_fixture(
    path: Path, required_substrings: Iterable[str], require_xdata_appid: str | None = None
) -> FixtureAuditSummary:
    """Read back a DXF file with ezdxf, run audit, and verify invariants."""
    if not path.is_file():
        raise FileNotFoundError(f"Fixture not found: {path}")

    doc = ezdxf.readfile(str(path))
    auditor = doc.audit()
    insunits = int(doc.header.get("$INSUNITS", 0))
    dimlfac = float(doc.header.get("$DIMLFAC", 0.0))

    if auditor.errors:
        raise ValueError(f"{path.name}: ezdxf audit found {len(auditor.errors)} errors")
    if insunits != INSUNITS_MILLIMETERS:
        raise ValueError(f"{path.name}: expected $INSUNITS=4, got {insunits}")
    if not math.isclose(dimlfac, DIMLFAC_ONE_TO_ONE, rel_tol=0.0, abs_tol=1e-9):
        raise ValueError(f"{path.name}: expected $DIMLFAC=1.0, got {dimlfac}")

    joined_text = "\n".join(_collect_all_text_payloads(doc))
    for needle in required_substrings:
        if needle not in joined_text:
            raise ValueError(f"{path.name}: missing expected text substring {needle!r}")

    if require_xdata_appid is not None:
        if require_xdata_appid not in doc.appids:
            raise ValueError(f"{path.name}: missing APPID {require_xdata_appid!r}")
        expected_codes = {1000, 1040, 1070, 1010}
        found_xdata = 0
        for entity in doc.modelspace():
            if entity.has_xdata(require_xdata_appid):
                present = {tag.code for tag in entity.get_xdata(require_xdata_appid)}
                if not expected_codes.issubset(present):
                    raise ValueError(f"{path.name}: missing XDATA codes {sorted(expected_codes - present)}")
                found_xdata += 1
        if found_xdata < 3:
            raise ValueError(f"{path.name}: expected >= 3 XDATA entities, found {found_xdata}")

    return FixtureAuditSummary(
        path=path, size_bytes=path.stat().st_size, entity_count=len(doc.modelspace()),
        audit_errors=len(auditor.errors), audit_fixes=len(auditor.fixes), insunits=insunits, dimlfac=dimlfac,
    )


def generate_all(output_dir: Path) -> list[FixtureAuditSummary]:
    """Generate and audit all three synthetic R2018 DXF fixtures."""
    fixtures_dir = output_dir / "fixtures"
    fixtures_dir.mkdir(parents=True, exist_ok=True)
    f1 = build_unicode_mtext_and_shx(fixtures_dir / "vn_unicode_mtext_and_shx.dxf")
    f2 = build_table_and_dimensions(fixtures_dir / "vn_table_and_dimensions_1to1_mm.dxf")
    f3 = build_xdata_and_curves(fixtures_dir / "vn_xdata_group3_and_curves.dxf")
    return [
        verify_fixture(f1, (VN_SAMPLE_TITLE, VN_SAMPLE_COLUMN, VN_SAMPLE_ROOM)),
        verify_fixture(f2, SCHEDULE_HEADERS),
        verify_fixture(f3, ("M01",), require_xdata_appid=APPID_SAMPLE_META),
    ]


def main(argv: Sequence[str] | None = None) -> int:
    """CLI entry point to synthesize and verify all DXF fixtures."""
    parser = argparse.ArgumentParser(description="Generate synthetic Vietnamese UTF-8 R2018 DXF fixtures for CADCraft.")
    parser.add_argument(
        "--output-dir", type=Path, default=Path(__file__).resolve().parent, help="Output directory for fixtures/."
    )
    args = parser.parse_args(argv)
    try:
        summaries = generate_all(args.output_dir.resolve())
    except Exception as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1
    for s in summaries:
        print(
            f"OK {s.path.name} | bytes={s.size_bytes} | entities={s.entity_count} | "
            f"audit_errors={s.audit_errors} | audit_fixes={s.audit_fixes} | "
            f"INSUNITS={s.insunits} | DIMLFAC={s.dimlfac}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
