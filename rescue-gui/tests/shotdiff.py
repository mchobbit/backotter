#!/usr/bin/env python3
"""Two directories of screenshots compared pixel by pixel (the same file
names in each), e.g. shots.py's under PySide6 and under PyQt6: for each
pair, the pixels that differ and their bounding box; with --out, a diff
PNG of each differing pair (the changed pixels red on a grey copy).

    python3 tests/shotdiff.py A_DIR B_DIR [--out DIR]

Exit 0 when every pair is identical, 1 when any differs or is missing.
"""

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from bko_rescue_gui.qtcompat import QGuiApplication, QImage, image_bytes, qRgb  # noqa: E402


def compare(a, b):
    """(differing pixels, (x0, y0, x1, y1) or None, diff image or None)."""
    ia = QImage(str(a)).convertToFormat(QImage.Format.Format_RGB32)
    ib = QImage(str(b)).convertToFormat(QImage.Format.Format_RGB32)
    if ia.size() != ib.size():
        return -1, None, None
    w, h, stride = ia.width(), ia.height(), ia.bytesPerLine()
    da, db = image_bytes(ia), image_bytes(ib)
    if da == db:
        return 0, None, None
    out = ia.convertToFormat(QImage.Format.Format_Grayscale8).convertToFormat(QImage.Format.Format_RGB32)
    n, box = 0, None
    for y in range(h):
        ra, rb = da[y * stride:y * stride + 4 * w], db[y * stride:y * stride + 4 * w]
        if ra == rb:
            continue
        for x in range(w):
            if ra[4 * x:4 * x + 4] != rb[4 * x:4 * x + 4]:
                n += 1
                out.setPixel(x, y, qRgb(255, 0, 0))
                box = (x, y, x, y) if box is None else (
                    min(box[0], x), min(box[1], y), max(box[2], x), max(box[3], y))
    return n, box, out


def main(argv):
    p = argparse.ArgumentParser()
    p.add_argument("a")
    p.add_argument("b")
    p.add_argument("--out")
    o = p.parse_args(argv)
    QGuiApplication.instance() or QGuiApplication(["shotdiff"])
    a, b = Path(o.a), Path(o.b)
    names = sorted({f.name for f in a.glob("*.png")} | {f.name for f in b.glob("*.png")})
    out = Path(o.out) if o.out else None
    if out:
        out.mkdir(parents=True, exist_ok=True)
    bad = 0
    for name in names:
        if not (a / name).exists() or not (b / name).exists():
            print("%s: only in %s" % (name, a if (a / name).exists() else b))
            bad += 1
            continue
        n, box, img = compare(a / name, b / name)
        if n == 0:
            print("%s: identical" % name)
            continue
        bad += 1
        if n < 0:
            print("%s: sizes differ" % name)
            continue
        print("%s: %d pixels differ in %s" % (name, n, box))
        if out and img is not None:
            img.save(str(out / name))
    print("%d of %d differ" % (bad, len(names)))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
