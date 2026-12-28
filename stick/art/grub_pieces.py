"""What every design of BackOtter's GRUB menu shares: the builders of its pieces, the writing of
its pictures and the check of their digests (docs/design/plymouth.md, "GRUB theme").

A design NAME has three parts: its pictures and theme files in stick/grub/themes/NAME/, its
drawing in stick/art/NAME_WITH_UNDERSCORES.py, whose outputs() gives {path: bytes}, and the
digests of its pictures in stick/art/NAME.sha256.  make-grub-art.py runs them.

Checking digests needs the standard library alone; drawing also needs what painter.py needs.
Sizes are design pixels: a 1080-pixel-high screen.
"""

import hashlib
import os
import re

HERE = os.path.dirname(os.path.abspath(__file__))
THEMES = os.path.join(os.path.dirname(HERE), "grub", "themes")

try:
    import io
    import math

    import numpy as np
    from PIL import Image

    from painter import SS, Group, Lin, T, arc, ell, line, rr, spl, straight
except ImportError as e:                # --check does without
    DRAWING = str(e)
else:
    DRAWING = ""

QUICKSAND = "/usr/share/fonts/truetype/quicksand/Quicksand-%s.ttf"
LATO = "/usr/share/fonts/truetype/lato/Lato-%s.ttf"

# The first screen's rows: a pill of 600x92 every 102, its shadow and glow in a margin around it.
# A menu that is switched off is up to 32 pixels high (theme.txt), and GRUB draws its rows all the
# same: heights are unsigned, so 32 less a large negative item_spacing is a huge number
# (gui_list.c, get_num_shown_items).  So the glow, GLOW wide, starts below those 32 lines.
# Or it is up to 32 pixels wide, so the first 32 columns of a row's picture and of a key line are
# blank, as are the pill's last ones.  The pill is a right end alone ("e"), which GRUB puts at the
# menu's right edge: with a middle piece GRUB would have to stretch it to a width below 0, and stop
# with an error (widget-box.c, bitmap_scale.c).  So the row's picture starts at the menu's left edge,
# and ROW_LEFT blank columns, scaled with it, bring its icon where it belongs.
PILL_W, PILL_H, OFF, GLOW = 600, 92, 32, 16
CAP = 46                                # the pill's round end; the row's picture starts after it
ROW_LEFT, ROW_W, ROW_H = 128, 432, 64
ROWS = (("restore", "Restore this PC"), ("backup", "Back up this PC"), ("options", "Other Options..."))
KEYS_H = 44


# --- The menu's pieces -----------------------------------------------------------------------

def icon(g, kind, col, w):
    """A line icon in a box of about 44, its centre at 0, 0."""
    if kind == "restore":           # an arrow going back round
        g.stroke(arc(0, 1, 16.5, -145, 180), col, w)
        a = math.radians(-145)
        x, y = 16.5 * math.cos(a), 1 + 16.5 * math.sin(a)
        g.stroke(line((x - 1.2, y - 9.6), (x - .6, y + .6), (x + 9.8, y - .2)), col, w)
    elif kind == "backup":          # a copy going down into a drive
        g.stroke(line((0, -19), (0, 3)), col, w)
        g.stroke(line((-8, -4.6), (0, 3.6), (8, -4.6)), col, w)
        for s in (1, -1):
            g.stroke(line((s * 10, -9), (s * 12.5, -9), (s * 19, 7)), col, w)
        g.stroke(rr(-19, 7, 38, 13, 4), col, w)
        g.fill(ell(11.6, 13.5, 2.1), col)
    elif kind == "menu":                # a list
        for y in (-11, 0, 11):
            g.fill(ell(-15, y, 2.7), col)
            g.stroke(line((-6, y), (16, y)), col, w)
    elif kind == "look":                # an eye: it only looks
        g.stroke(spl([(-19, 0, 0), (-9, -10), (0, -12.4), (9, -10), (19, 0, 0), (9, 10), (0, 12.4), (-9, 10)]), col, w)
        g.stroke(ell(0, 0, 4.6), col, w)
    elif kind == "reboot":              # the power sign
        g.stroke(arc(0, 1, 15, -52, 232), col, w)
        g.stroke(line((0, -18), (0, -2)), col, w)
    elif kind == "chip":
        g.stroke(rr(-11, -11, 22, 22, 4), col, w)
        for v in (-6, 6):
            for a, b in ((-18, -12), (12, 18)):
                g.stroke(line((v, a), (v, b)), col, w)
                g.stroke(line((a, v), (b, v)), col, w)
    elif kind == "next":                # on to the next one
        g.stroke(line((-13, -12), (0, 0), (-13, 12)), col, w)
        g.stroke(line((1, -12), (14, 0), (1, 12)), col, w)
    else:                               # three sliders
        for y, x in ((-12, 7), (0, -7), (12, 4)):
            g.stroke(line((-17, y), (x - 5.6, y)), col, w)
            g.stroke(line((x + 5.6, y), (17, y)), col, w)
            g.stroke(ell(x, y, 4.6), col, w)


def row(kind, words, icon_col, ink):
    g = Group((0, 0, ROW_W, ROW_H))
    with g.at(78 - CAP, ROW_H / 2, 1.12):
        icon(g, kind, icon_col, 3.9)
    g.text(132 - CAP, ROW_H / 2 + 15, words, QUICKSAND % "Bold", 43, ink)
    return blank(straight(g.small(), ink), ROW_LEFT)


def blank(a, n):
    """The picture A with N more columns on its left, with nothing to see."""
    return np.concatenate([np.repeat(a[:, :1], n, 1) * np.array([1, 1, 1, 0], a.dtype), a], 1)


def pill(scale, top, bottom, edge, shade, glow):
    """The selected row's pill with its shadow, at SCALE per cent."""
    m = OFF * 100 / scale + GLOW
    w, h = PILL_W + 2 * m, PILL_H + 2 * m
    g = Group((0, 0, w, h))
    p = rr(m, m, PILL_W, PILL_H, PILL_H / 2)
    g.fill(p.t(T(0, 5)), shade, .42, bl=6.5)
    g.fill(p, glow, .8, bl=5)
    g.fill(p, Lin(0, m, 0, m + PILL_H, (0, top), (1, bottom)))
    g.stroke(rr(m + 1.5, m + 1.5, PILL_W - 3, PILL_H - 3, PILL_H / 2), edge, 3)
    a = straight(g.small(scale / 100), edge)
    # Two columns shorter than PILL_W: so it was when its look was approved.
    end, half = math.ceil((m + CAP) * scale / 100), a.shape[1] // 2
    mid = np.repeat(a[:, half:half + 1], PILL_W * scale // 100 - 2 + a.shape[0] - PILL_H * scale // 100 - 2 * end, 1)
    return {"e": np.concatenate([a[:, :end], mid, a[:, -end:]], 1)}


def keycap(g, x, y, w, label, face, edge, ink):
    """One key, its centre at X, Y, W wide and 36 high."""
    g.fill(rr(x - w / 2, y - 18, w, 36, 8.6), face)
    g.stroke(rr(x - w / 2, y - 18, w, 36, 8.6), edge, 1.4)
    if label in ("up", "down"):
        s = 1 if label == "down" else -1
        g.stroke(line((x, y - s * 7.6), (x, y + s * 7.4)), ink, 2.2)
        g.stroke(line((x - 6.1, y + s * 1.5), (x, y + s * 7.6), (x + 6.1, y + s * 1.5)), ink, 2.2)
    else:
        g.text(x, y + 6, label, LATO % "Bold", 17, ink, "m")


def key_line(g, back, cap, ink, quiet):
    """The key line from x = 24 on; its width.  CAP is a key's (face, edge)."""
    x, y = 24, KEYS_H / 2
    sem, med = LATO % "Semibold", LATO % "Medium"
    keycap(g, x + 18, y, 36, "up", *cap, ink)
    keycap(g, x + 60, y, 36, "down", *cap, ink)
    x += 92 + g.text(x + 92, y + 7, "Choose", sem, 21, ink) + 26
    keycap(g, x + 35, y, 70, "Enter", *cap, ink)
    x += 82 + g.text(x + 82, y + 7, "Start", sem, 21, ink) + 26
    if back:
        keycap(g, x + 26, y, 52, "Esc", *cap, ink)
        x += 64 + g.text(x + 64, y + 7, "Back", sem, 21, ink) + 26
    return x + 6 + g.text(x + 6, y + 7, "e: edit   c: command line", med, 18, quiet) + 24


def keys(scale, back, plate, opacity, cap, ink, quiet):
    """The key line on a plate, so that it can be read on any part of the picture."""
    w = math.ceil(key_line(Group((0, 0, 900, KEYS_H)), back, cap, ink, quiet) / 4) * 4
    g = Group((0, 0, w, KEYS_H))
    g.fill(rr(0, 0, w, KEYS_H, KEYS_H / 2), plate, opacity)
    key_line(g, back, cap, ink, quiet)
    return blank(straight(g.small(scale / 100), plate), OFF)


def nine(g, box, r, under):
    """The nine pieces of a stretchable box drawn in G: corners R wide and high, 8-pixel sides."""
    a = straight(g.small(), under)
    w, h = box
    xs = {"w": slice(0, r), "": slice(w // 2 - 4, w // 2 + 4), "e": slice(w - r, w)}
    ys = {"n": slice(0, r), "": slice(h // 2 - 4, h // 2 + 4), "s": slice(h - r, h)}
    return {(y + x) or "c": a[ys[y], xs[x]] for y in ys for x in xs}


def card(fill, edge, shade):
    """Other Options' card: R 34 is its shadow's margin (18) and 16 of round corner."""
    g = Group((0, 0, 200, 200))
    p = rr(18, 18, 164, 164, 16)
    g.fill(p.t(T(0, 5)), shade, .45, bl=5)
    g.fill(p, fill)
    g.stroke(rr(19, 19, 162, 162, 15), edge, 2)
    return nine(g, (200, 200), 34, fill)


def strip(w, h, r, fill, edge=None):
    """A flat bar with round ends R wide: its left, middle and right pieces."""
    g = Group((0, 0, w, h))
    g.fill(rr(0, 0, w, h, r), fill)
    if edge:
        g.stroke(rr(.75, .75, w - 1.5, h - 1.5, r), edge, 1.5)
    a = straight(g.small(), fill)
    return {"w": a[:, :r], "c": a[:, w // 2 - 4:w // 2 + 4], "e": a[:, -r:]}


def encode(a, jpeg=None, smooth=False):
    """A picture's bytes: a PNG, or a JPEG of quality JPEG.  SMOOTH keeps a JPEG's slow changes of
    colour finer than its quality does, or a plain light wall shows blocks of pink and green."""
    out = io.BytesIO()
    if jpeg:                            # baseline, full colour resolution: GRUB's reader takes no more
        Image.fromarray(a).save(out, "JPEG", quality=jpeg, subsampling=0, optimize=True, progressive=False)
        if smooth:
            tables = [list(t) for t in Image.open(out).quantization.values()]
            for t in tables:
                for i in (0, 1, 2, 8, 9, 16):       # the lowest frequencies, in rows of 8
                    t[i] = 1
            out = io.BytesIO()
            Image.fromarray(a).save(out, "JPEG", qtables=tables, subsampling=0, optimize=True, progressive=False)
    else:
        Image.fromarray(a).save(out, "PNG", optimize=True)
    return out.getvalue()


def nearest(points, near):
    """The number of the colour of NEAR that is nearest to each of POINTS."""
    near = near.astype(np.float32)
    return np.concatenate([((points[i:i + 4096, None].astype(np.float32) - near[None]) ** 2).sum(-1).argmin(1)
                           for i in range(0, len(points), 4096)])


def encode_indexed(a, colours, ground, more=()):
    """The RGB picture A as a PNG with a palette of at most COLOURS: GRUB unpacks one byte a point, not
    three or four.  GROUND and the colours MORE are in it exactly.  8 bits a point: GRUB misreads 4."""
    keep = np.array([Image.new("RGB", (1, 1), c).getpixel((0, 0)) for c in (ground, *more)], np.uint8)
    one = a.astype(np.uint32) @ np.array([65536, 256, 1], np.uint32)
    one, back, count = np.unique(one, return_inverse=True, return_counts=True)
    seen = np.stack([one >> 16, one >> 8 & 255, one & 255], 1).astype(np.uint8)
    other = (seen != keep[0]).any(1)
    used, room = seen[other], colours - len(keep)
    if len(used) > room:                # k-means over cells of 4x4x4 tones; a cell's weight grows far slower than its area
        cell = np.unique(used // 4 @ np.array([4096, 64, 1]), return_inverse=True)[1]
        mean = np.stack([np.bincount(cell, c) for c in used.T], 1) / np.bincount(cell)[:, None]
        weight = np.bincount(cell, count[other]) ** .35
        near = Image.fromarray(np.rint(mean).astype(np.uint8)[None]).quantize(room, Image.Quantize.MEDIANCUT).getpalette()
        near = np.array(near, np.float64).reshape(-1, 3)[:room]
        for _ in range(12):
            to = nearest(mean, near)
            total = np.bincount(to, weight, len(near))[:, None]
            near = np.where(total > 0, np.stack([np.bincount(to, weight * c, len(near)) for c in mean.T], 1) / np.maximum(total, 1e-9), near)
        used = np.rint(near).astype(np.uint8)
    table = np.concatenate([keep, used])
    im = Image.fromarray(nearest(seen, table).astype(np.uint8)[back].reshape(a.shape[:2]), "P")
    im.putpalette(table.tobytes())
    out = io.BytesIO()
    im.save(out, "PNG", optimize=True, bits=8)
    return out.getvalue()


def box_files(boxes):
    """{NAME_PIECE.png: bytes} of {NAME: {PIECE: pixels}}, as GRUB's "NAME_*.png" patterns want them."""
    return {f"{name}_{p}.png": encode(a) for name, pieces in boxes.items() for p, a in pieces.items()}


# --- Writing and checking a design's pictures --------------------------------------------------

def designs():
    """The names of the designs: the directories in stick/grub/themes/."""
    return sorted(d for d in os.listdir(THEMES) if os.path.isdir(os.path.join(THEMES, d)))


def pictures(name):
    """The pictures in the design's directory, as paths in it."""
    top, found = os.path.join(THEMES, name), []
    for d, _, names in os.walk(top):
        found += [os.path.relpath(os.path.join(d, n), top) for n in names if n.endswith((".png", ".jpg"))]
    return sorted(found)


def spread(a, inside, count, dark=False, side=None):
    """COUNT points of the picture A, as (x, y, colour), far apart in place and in colour, each in
    a patch of one colour (so that scaling and JPEG change it little) and where INSIDE(x, y) is true.
    DARK: half of them from the darkest third of the picture's range, so that a light picture's
    points can't be those of any plain light screen.  SIDE, if not the height, gives the patch's size."""
    h, w = a.shape[:2]
    r, step = max(2, (side or h) // 150), max(1, (side or h) // 180)
    found = []
    for y in range(r, h - r, step):
        for x in range(r, w - r, step):
            if inside(x, y):
                patch = a[y - r:y + r + 1, x - r:x + r + 1].reshape(-1, 3).astype(int)
                if (patch.max(0) - patch.min(0)).max() <= 10:
                    found.append((x, y, *patch.mean(0).round().astype(int)))
    f = np.array(found, float)
    tone = f[:, 2:].sum(1)
    low = tone < tone.min() + (tone.max() - tone.min()) / 3
    out = []
    for f in (f[low], f[~low]) if dark else (f,):
        place = f * (2 / h, 2 / h, 1 / 100, 1 / 100, 1 / 100)
        picked = [0]
        while len(picked) < (count // 2 if dark else count):
            away = np.min([np.abs(place - place[k]).sum(1) for k in picked], axis=0)
            picked.append(int(away.argmax()))
        out += [(int(y), int(x), "%02X%02X%02X" % tuple(int(c) for c in rgb)) for x, y, *rgb in f[picked]]
    return sorted(out)


def free(x, y, w, h):
    """Where no centred menu, card or key line is at any size from 640x480 up: near the top, and in
    the bottom corners of a 4:3 screen, the narrowest."""
    return abs(x - w / 2) < .64 * h and (y < .185 * h or y > .9 * h and abs(x - w / 2) > .59 * h)


def probes(name, free=free, upright=None, dark=False, side=None, text=None):
    """The design's entry in boot-test.py's GRUB_DESIGNS; a design's PROBES has the rest by name.
    FREE(x, y, width, height) is true where the first screen shows the picture alone at every size;
    UPRIGHT is the same of upright.jpg, which a design may stretch over upright screens; TEXT, if
    it is given, says where to look in terminal.jpg.  DARK and SIDE are spread()'s."""
    with open(os.path.join(THEMES, name, "theme.txt"), encoding="utf-8") as f:
        picture = re.search(r'^desktop-image: "([^"]+)"', f.read(), re.M)[1]
    a, b = (np.asarray(Image.open(os.path.join(THEMES, name, n)).convert("RGB")) for n in (picture, "terminal.jpg"))
    (h, w), (th, tw) = a.shape[:2], b.shape[:2]
    out = [f'    {{"name": "{name}", "size": ({w}, {h}),']
    lists = [("menu", spread(a, lambda x, y: free(x, y, w, h), 24, dark, side)),
             ("text", [(1000 * y // th, 1000 * x // tw, c) for y, x, c in
              spread(b, lambda x, y: text(x, y, tw, th) if text else dark or b[y, x].max() >= 56, 24, dark)])]
    if upright:
        c = np.asarray(Image.open(os.path.join(THEMES, name, "upright.jpg")).convert("RGB"))
        uh, uw = c.shape[:2]
        lists.insert(1, ("upright", [(1000 * y // uh, 1000 * x // uw, rgb) for y, x, rgb in
                                     spread(c, lambda x, y: upright(x, y, uw, uh), 24, dark)]))
    for key, points in lists:
        out.append(f'     "{key}": [')
        for i in range(0, len(points), 4):
            out.append("         " + ", ".join(f'({x}, {y}, "{c}")' for y, x, c in points[i:i + 4]) + ",")
        out[-1] = out[-1][:-1] + ("]}," if key == "text" else "],")
    return "\n".join(out)


def directory(name):
    return os.path.join(THEMES, name)


def digests_file(name):
    return os.path.join(HERE, name + ".sha256")


def digest(name, rel):
    with open(os.path.join(THEMES, name, rel), "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def check(name):
    """What differs between the design's pictures and its committed digests."""
    try:
        with open(digests_file(name), encoding="utf-8") as f:
            want = {rel: d for d, rel in (ln.split() for ln in f if ln.strip())}
    except OSError as e:
        return [f"{name}: no {os.path.basename(digests_file(name))}: {e.strerror}"]
    have = {rel: digest(name, rel) for rel in pictures(name)}
    return ([f"{name}/{r} is missing" for r in sorted(want.keys() - have.keys())]
            + [f"{name}/{r} is not in {name}.sha256" for r in sorted(have.keys() - want.keys())]
            + [f"{name}/{r} has changed" for r in sorted(want.keys() & have.keys()) if want[r] != have[r]])


def write(name, files):
    """The design's pictures FILES in place of the ones it has, and their digests."""
    top = os.path.join(THEMES, name)
    for rel in pictures(name):
        if rel not in files:
            os.remove(os.path.join(top, rel))
    for rel, data in sorted(files.items()):
        os.makedirs(os.path.dirname(os.path.join(top, rel)), exist_ok=True)
        with open(os.path.join(top, rel), "wb") as f:
            f.write(data)
        print(f"{len(data):8d}  {name}/{rel}")
    with open(digests_file(name), "w", encoding="utf-8") as f:
        f.writelines(f"{digest(name, rel)}  {rel}\n" for rel in pictures(name))
