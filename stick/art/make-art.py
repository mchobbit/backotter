#!/usr/bin/env python3
"""BackOtter's placeholder boot artwork (docs/design/plymouth.md, "The look", OQ1, OQ2).

Usage: make-art.py            write stick/art/logo.svg, stick/art/watermark.png, the
                              GRUB theme's PNGs in stick/grub/themes/bko/ and the
                              plymouth theme's watermark in stick/layer/
       make-art.py --check    regenerate into a temp dir and compare byte for byte with
                              the committed files (exit 1 and name them if any differ)

Python 3 standard library only (zlib for PNG): neither rsvg-convert, ImageMagick nor
Pillow is on the Mac, Chopin or Cinqcent, so this script draws the shapes itself.
The logo is built from polygons (curves flattened to short lines, coordinates rounded
to 1/100 px); the same polygons go into the SVG as paths and into the PNG through a
scanline rasterizer (8 sub-rows per pixel, exact coverage across), so the PNG is the
SVG's picture.  The output is the same bytes on every run.

The files:
  stick/art/logo.svg                      the logo, 480x120: a plain otter mark and the
                                          wordmark "BackOtter" as outlines
  stick/art/watermark.png                 the logo as a 480x120 RGBA PNG: the splash's
                                          watermark
  stick/layer/usr/share/plymouth/themes/bko/watermark.png  the same bytes, in the
                                          plymouth theme (the layer's copy, an image input)
  stick/grub/themes/bko/logo.png          the same bytes, for GRUB's theme
  stick/grub/themes/bko/select_{w,c,e}.png  the selected item's bar, 8x32 each: a left
                                          cap, the middle, a right cap (no n/s/corner
                                          pieces, so the bar adds no top or bottom pad)
  stick/grub/themes/bko/scrollbar_{frame,thumb}_c.png  the boot menu's scrollbar, 8x32

Placeholder art: replace it when real art comes (OQ1).  The colours are the GUI
branch's palette (OQ2): background #1F2937, accent #2563EB, text #F3F4F6.
"""

import math
import os
import struct
import sys
import tempfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
STICK = os.path.dirname(HERE)
GRUB_THEME = os.path.join(STICK, "grub", "themes", "bko")

BG = "#1F2937"        # the splash and GRUB background (not drawn in the logo itself)
ACCENT = "#2563EB"
TEXT = "#F3F4F6"
TRACK = "#374151"     # the scrollbar's frame (the RAM-copy bar's track colour)
MUTED = "#9CA3AF"     # the scrollbar's thumb
FUR = "#8D5B3A"       # the otter (the mark's own colours, not the palette's)
FUR_DARK = "#5E3B24"
CREAM = "#EADBC8"

SS = 8                # sub-rows per pixel row
SEGS = 128            # line segments per full circle


def rgba(hexcol, a=255):
    h = hexcol.lstrip("#")
    return (int(h[0:2], 16), int(h[2:4], 16), int(h[4:6], 16), a)


# --- Geometry: a shape is a list of closed polygons, filled by the even-odd rule ----------

def rect(x0, y0, x1, y1):
    return [[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]]


def arc_pts(cx, cy, rx, ry, a0, a1):
    """Points on an ellipse from angle a0 to a1 (degrees, 0 = right, 90 = up on screen)."""
    n = max(2, int(math.ceil(abs(a1 - a0) / 360.0 * SEGS)))
    return [(cx + rx * math.cos(math.radians(a0 + (a1 - a0) * i / n)),
             cy - ry * math.sin(math.radians(a0 + (a1 - a0) * i / n))) for i in range(n + 1)]


def ellipse(cx, cy, rx, ry):
    return [arc_pts(cx, cy, rx, ry, 0, 360)[:-1]]


def ring(cx, cy, r, s):
    return ellipse(cx, cy, r, r) + ellipse(cx, cy, r - s, r - s)


def arcband(cx, cy, r, s, a0, a1):
    """A stroke of width s along a circle's arc, its ends cut along the radius."""
    return [arc_pts(cx, cy, r, r, a0, a1) + arc_pts(cx, cy, r - s, r - s, a1, a0)]


def bowl(x0, y0, x1, y1, s):
    """A B's bowl: straight on the left, a half circle on the right, s thick (y0 < y1 on screen)."""
    def outline(x0, y0, x1, y1):
        r = (y1 - y0) / 2.0
        return [(x0, y0)] + arc_pts(x1 - r, y0 + r, r, r, 90, -90) + [(x0, y1)]
    return [outline(x0, y0, x1, y1), outline(x0 + s, y0 + s, x1 - s, y1 - s)]


def diagonal(ax, ay, bx, by, t):
    """A stroke t thick from (ax, ay) to (bx, by), its ends cut level."""
    hw = t / 2.0 * math.hypot(bx - ax, by - ay) / abs(by - ay)
    return [[(ax - hw, ay), (ax + hw, ay), (bx + hw, by), (bx - hw, by)]]


def line(x0, y0, x1, y1, t):
    """A straight stroke t thick, its ends square."""
    n = math.hypot(x1 - x0, y1 - y0)
    dx, dy = -(y1 - y0) / n * t / 2.0, (x1 - x0) / n * t / 2.0
    return [[(x0 + dx, y0 + dy), (x1 + dx, y1 + dy), (x1 - dx, y1 - dy), (x0 - dx, y0 - dy)]]


def mapped(shape, f):
    return [[f(x, y) for x, y in poly] for poly in shape]


# --- The wordmark: a plain geometric bold sans, drawn in units (cap height 100, y up) -----

CAP, XH, S = 100.0, 70.0, 19.0
TRACKING = 8.0


def glyphs():
    """[(shapes, advance)] for B a c k O t t e r, each shape in y-up units."""
    up = lambda shape: mapped(shape, lambda x, y: (x, -y))  # bowl() draws y-down: flip it
    B = [rect(0, 0, S, CAP),
         up(bowl(0, -CAP, 54, -43, S)),          # the upper bowl, 43..100
         up(bowl(0, -62, 60, 0, S))]             # the lower bowl, 0..62 (shares 43..62)
    a = [ring(35, 35, 35, S), rect(70 - S, 0, 70, XH)]
    c = [arcband(35, 35, 35, S, -45, -315)]
    k = [rect(0, 0, S, CAP),
         diagonal(S + 2, 22, 50, XH, S * 1.05),
         diagonal(34, 40, 52, 0, S * 1.1)]
    O = [ring(50, 50, 50, S)]
    t = [rect(12, 0, 12 + S, 92), rect(0, XH - S, 44, XH)]
    e = [arcband(35, 35, 35, S, 0, -320), rect(3, 27, 69, 43)]
    r = [rect(0, 0, S, XH), arcband(34, 36, 34, S, -50, -180)]
    # The arcbands and rings above are built with screen-style angles in y-up space:
    # arc_pts' y = cy - ry*sin(a), so after the flip below, angle a shows at -a.
    # c, e and r are given negated angles so that they read the usual way.
    return [(B, 60), (a, 70), (c, 64), (k, 62), (O, 100), (t, 44), (t, 44), (e, 70), (r, 56)]


def wordmark(x_left, baseline, scale):
    shapes, x = [], 0.0
    gl = glyphs()
    for i, (parts, adv) in enumerate(gl):
        for shape in parts:
            shapes.append(mapped(shape, lambda u, v, x=x: (x_left + (x + u) * scale,
                                                           baseline - v * scale)))
        x += adv + (TRACKING if i < len(gl) - 1 else 0)
    return shapes, x * scale


def logo():
    """[(rgba, shape)] for the 480x120 logo, painted in order."""
    out = []
    # The mark: an otter's face on an accent disc, in the left 120x120.
    out.append((rgba(ACCENT), ellipse(60, 60, 52, 52)))
    for ex in (30, 90):
        out.append((rgba(FUR), ellipse(ex, 46, 7.5, 7.5)))
        out.append((rgba(FUR_DARK), ellipse(ex, 46, 3.5, 3.5)))
    out.append((rgba(FUR), ellipse(60, 62, 34, 28)))
    for ex in (48, 72):
        out.append((rgba(CREAM), ellipse(ex, 73, 14, 11)))
    out.append((rgba(CREAM), ellipse(60, 78, 10, 9)))
    out.append((rgba(BG), ellipse(60, 67, 7, 4.6)))
    for ex in (46, 74):
        out.append((rgba(BG), ellipse(ex, 55, 4.2, 4.2)))
        out.append((rgba(TEXT), ellipse(ex + 1.3, 53.7, 1.2, 1.2)))
    for x0, y0, x1, y1 in ((38, 72, 19, 68), (38, 76, 20, 78)):
        out.append((rgba(TEXT), line(x0, y0, x1, y1, 1.4)))
        out.append((rgba(TEXT), line(120 - x0, y0, 120 - x1, y1, 1.4)))
    # The wordmark, to the right of the mark, its cap height centred on the mark.
    width_units = sum(adv for _, adv in glyphs()) + TRACKING * (len(glyphs()) - 1)
    scale = (472.0 - 136.0) / width_units
    shapes, _ = wordmark(136.0, 60.0 + CAP * scale / 2.0, scale)
    for sh in shapes:
        out.append((rgba(TEXT), sh))
    # Round every coordinate, so the SVG and the PNG use the very same numbers.
    return [(col, [[(round(x, 2), round(y, 2)) for x, y in poly] for poly in sh])
            for col, sh in out]


# --- Rasterizer and PNG writer ----------------------------------------------------------

def rasterize(w, h, items):
    """Paint [(rgba, shape)] in order onto a transparent w x h canvas; RGBA bytes."""
    # premultiplied floats
    R = [0.0] * (w * h); G = [0.0] * (w * h); Bc = [0.0] * (w * h); A = [0.0] * (w * h)
    for (cr, cg, cb, ca), shape in items:
        edges = []
        for poly in shape:
            for i in range(len(poly)):
                (x0, y0), (x1, y1) = poly[i], poly[(i + 1) % len(poly)]
                if y0 != y1:
                    edges.append((x0, y0, x1, y1))
        if not edges:
            continue
        ys = [y for e in edges for y in (e[1], e[3])]
        py0, py1 = max(0, int(math.floor(min(ys)))), min(h - 1, int(math.ceil(max(ys))))
        alpha = ca / 255.0
        for py in range(py0, py1 + 1):
            cov = {}
            for j in range(SS):
                y = py + (j + 0.5) / SS
                xs = sorted(x0 + (y - y0) * (x1 - x0) / (y1 - y0)
                            for x0, y0, x1, y1 in edges
                            if (y0 <= y < y1) or (y1 <= y < y0))
                for k in range(0, len(xs) - 1, 2):
                    xa, xb = max(0.0, xs[k]), min(float(w), xs[k + 1])
                    if xb <= xa:
                        continue
                    for ix in range(int(math.floor(xa)), min(w - 1, int(math.floor(xb))) + 1):
                        part = min(xb, ix + 1.0) - max(xa, float(ix))
                        if part > 0:
                            cov[ix] = cov.get(ix, 0.0) + part / SS
            for ix, c in cov.items():
                c = min(1.0, c) * alpha
                p = py * w + ix
                R[p] = cr / 255.0 * c + R[p] * (1 - c)
                G[p] = cg / 255.0 * c + G[p] * (1 - c)
                Bc[p] = cb / 255.0 * c + Bc[p] * (1 - c)
                A[p] = c + A[p] * (1 - c)
    out = bytearray()
    for p in range(w * h):
        a = A[p]
        if a <= 0:
            out += b"\0\0\0\0"
            continue
        out += bytes((min(255, int(round(R[p] / a * 255))), min(255, int(round(G[p] / a * 255))),
                      min(255, int(round(Bc[p] / a * 255))), min(255, int(round(a * 255)))))
    return bytes(out)


def png_bytes(w, h, pixels):
    """An 8-bit RGBA PNG, no ancillary chunks (so no timestamps)."""
    raw = bytearray()
    for y in range(h):
        raw.append(0)
        raw += pixels[y * w * 4:(y + 1) * w * 4]
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))


def svg_text(w, h, items):
    lines = ['<?xml version="1.0" encoding="UTF-8"?>',
             '<!-- BackOtter placeholder logo: generated by stick/art/make-art.py; edit that, not this. -->',
             f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">']
    for (r, g, b, a), shape in items:
        d = " ".join("M" + " L".join(f"{x:g} {y:g}" for x, y in poly) + " Z" for poly in shape)
        op = "" if a == 255 else f' fill-opacity="{a / 255:.3f}"'
        lines.append(f'  <path fill="#{r:02X}{g:02X}{b:02X}"{op} fill-rule="evenodd" d="{d}"/>')
    lines.append("</svg>")
    return "\n".join(lines) + "\n"


# --- The GRUB pieces --------------------------------------------------------------------

def rounded_rect(x0, y0, x1, y1, rx, ry):
    pts = (arc_pts(x1 - rx, y0 + ry, rx, ry, 90, 0) + arc_pts(x1 - rx, y1 - ry, rx, ry, 0, -90)
           + arc_pts(x0 + rx, y1 - ry, rx, ry, -90, -180) + arc_pts(x0 + rx, y0 + ry, rx, ry, 180, 90))
    return [pts]


def bar_piece(side):
    """8x32: GRUB scales it to the row's height (item_height 21), so the corners
    are drawn 5 wide and 8 tall here to come out about 5x5 on screen."""
    if side == "c":
        shape = rect(0, 0, 8, 32)
    elif side == "w":
        shape = rounded_rect(0, 0, 20, 32, 5, 8)
    else:
        shape = rounded_rect(-12, 0, 8, 32, 5, 8)
    return png_bytes(8, 32, rasterize(8, 32, [(rgba(ACCENT), shape)]))


def solid(w, h, col):
    return png_bytes(w, h, rasterize(w, h, [(rgba(col), rect(0, 0, w, h))]))


def outputs():
    """{path relative to stick/: bytes}."""
    items = logo()
    wm = png_bytes(480, 120, rasterize(480, 120, items))
    return {
        "art/logo.svg": svg_text(480, 120, items).encode(),
        "art/watermark.png": wm,
        "layer/usr/share/plymouth/themes/bko/watermark.png": wm,
        "grub/themes/bko/logo.png": wm,
        "grub/themes/bko/select_w.png": bar_piece("w"),
        "grub/themes/bko/select_c.png": bar_piece("c"),
        "grub/themes/bko/select_e.png": bar_piece("e"),
        "grub/themes/bko/scrollbar_frame_c.png": solid(8, 32, TRACK),
        "grub/themes/bko/scrollbar_thumb_c.png": solid(8, 32, MUTED),
    }


def main(argv):
    if argv not in ([], ["--check"]):
        print(__doc__.strip().split("\n\n")[0], file=sys.stderr)
        return 2
    files = outputs()
    if argv == ["--check"]:
        bad = []
        for rel, data in sorted(files.items()):
            path = os.path.join(STICK, rel)
            try:
                with open(path, "rb") as f:
                    if f.read() != data:
                        bad.append(rel)
            except OSError:
                bad.append(rel)
        for rel in bad:
            print(f"make-art.py: stick/{rel} differs from what make-art.py makes", file=sys.stderr)
        return 1 if bad else 0
    for rel, data in sorted(files.items()):
        path = os.path.join(STICK, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path), prefix=".make-art.")
        with os.fdopen(fd, "wb") as f:
            f.write(data)
        os.chmod(tmp, 0o644)
        os.replace(tmp, path)
        print(f"stick/{rel}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
