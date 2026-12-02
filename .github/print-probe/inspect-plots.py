"""Render source and captured drawing pages and check media, sheet order and placement."""
import re
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from PIL import Image


def bars(pdf, expected_size):
    info = subprocess.check_output(["pdfinfo", "-f", "1", "-l", "3", pdf], text=True)
    assert re.search(r"^Pages:\s+3\s*$", info, re.MULTILINE), info
    dims = re.findall(r"^Page\s+\d+ size:\s+([\d.]+) x ([\d.]+) pts", info, re.MULTILINE)
    assert len(dims) == 3, info
    for w, h in dims:
        assert abs(float(w) - expected_size[0]) < 1 and abs(float(h) - expected_size[1]) < 1, (pdf, w, h)
    with TemporaryDirectory() as tmp:
        prefix = Path(tmp) / "sheet"
        subprocess.run(["pdftoppm", "-r", "72", "-gray", "-png", pdf, prefix], check=True)
        measured = []
        for number in [1, 2, 3]:
            with Image.open(prefix.with_name(f"sheet-{number}.png")) as image:
                gray = image.convert("L")
                y = gray.height // 2
                ink = [x for x in range(10, gray.width - 10) if gray.getpixel((x, y)) < 165]
                groups = []
                for x in ink:
                    if groups and x <= groups[-1][-1] + 2:
                        groups[-1].append(x)
                    else:
                        groups.append([x])
                centres = [(g[0]+g[-1])/2 for g in groups if len(g) >= 3]
                assert len(centres) == number, (pdf, number, centres)
                measured.extend(centres)
    return measured


for media, size in [("Letter", (612, 792)), ("A4", (595.28, 841.89))]:
    source = bars(Path(f"plot-evidence/{media}-source.pdf"), size)
    printed = bars(Path(f"plot-evidence/{media}-printed.pdf"), size)
    assert all(abs(a - b) <= 2 for a, b in zip(source, printed, strict=True)), (source, printed)
    print(f"{media}: three distinct sheets, correct size and ordered markers at {printed}")
