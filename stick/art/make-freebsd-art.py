#!/usr/bin/env python3
"""The pictures of BackOtter's FreeBSD boot screen (docs/design/freebsd-boot-screen.md).

Usage: make-freebsd-art.py [--hello DIR]  draw them again into stick/freebsd/loader/images/, write where
                                each one stands into stick/freebsd/loader/backotter-places.lua,
                                and the digests of all that into stick/art/freebsd-boot.sha256
       make-freebsd-art.py --check  compare the committed files with those digests (exit 1 and
                                name them if one changed, is missing or is not listed)

--check needs Python's standard library alone.  Drawing uses the modules of the GRUB design "Hello"
(hello.py, hello_layout.py, grub_pieces.py, painter.py ...), so that the two sticks look alike: DIR has
them, by default this script's directory.  It also needs numpy, pycairo, Pillow and the fonts
Quicksand and Lato (Debian: python3-numpy python3-cairo python3-pil fonts-quicksand fonts-lato).  Both
fonts are under the SIL Open Font License 1.1; the stick has drawn lettering only, no font file.
No image build runs this script.  Look at the pictures, then commit them with the digests.

The pictures (RGBA with 8 bits a channel, the only kind that FreeBSD's loader draws; S is one of SCALES):
  wall-1 ... -6    the plain wall and ledge from top to bottom, 2 columns that the loader stretches
  wall-low         all of it from the otter's top down, for the wall beside the otter: the same height, so that
                   the loader's scaling puts the ledge's edge on the same line
  ledge            the ledge's lowest line, for upright screens, which have more of it
  otter-1 ... -5, small-1 ... -5  the otter with its piece of wall and ledge, cut where screens of the usual
                   shapes end; "small" is half as large, for low screens
  night-1 ... -4   the evening, after Enter; night-wordsS its words
  helloS, titleS   the greeting; the title of Other Options
  cardS, options-cardS  the white cards with their shadows
  first-Nn-S, first-Ns-S  row N of the first screen, plain and selected
  KEY-n-S, KEY-s-S  the same of Other Options, for each letter
  state-...-S      what stands at the right of an option: on, off, or the console
  keysS, options-keysS  the key lines
  count-S, count2-S, digit-D-S  the countdown's plate for one digit and two, and the digits
"""

import hashlib
import io
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
LOADER = os.path.join(os.path.dirname(HERE), "freebsd", "loader")
DIGESTS = os.path.join(HERE, "freebsd-boot.sha256")
PLACES = "backotter-places.lua"

FIRST = (("play", "Start BackOtter", "Restore this PC from a backup"),
         ("options", "Other Options...", "More ways to start"),
         ("reboot", "Restart", "Restart this PC"))
# Letter, icon, title, what stands at its right: backotter.lua has the same rows.
OPTIONS = (("v", "menu", "Show more messages", "switch"),
           ("m", "shield", "Safe mode", "switch"),
           ("s", "shell", "Maintenance shell", None),
           ("c", "screen", "Console", "console"),
           ("p", "prompt", "FreeBSD loader prompt", None),
           ("t", "text", "Plain text screen", None),
           ("q", "back", "Back", None))
CONSOLES = (("video-both", "screen, copy on serial"), ("serial-both", "serial, copy on screen"), ("video", "screen only"),
            ("serial", "serial only"))
CUTS = (-640, 215, 260, 404, 500, 640)      # the otter's pieces, from its head's middle; hello_layout.py's design pixels
TOP = 150                                   # where they begin
BANDS = (0, TOP, 360, 570, 780, 930, 1080)
SLIM, STEP = 62, 66                         # a row of Other Options, and from one to the next
COUNT_W, COUNT_H = 352, 46
DIGIT_X = 126
CONSOLE_X, SWITCH_X = 270, 440             # where the row's right part begins, for the two kinds


def files():
    """The files the digests are of, as paths in LOADER."""
    images = os.path.join(LOADER, "images")
    return [PLACES] + sorted("images/" + n for n in (os.listdir(images) if os.path.isdir(images) else ()))


def digest(rel):
    with open(os.path.join(LOADER, rel), "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def check():
    try:
        with open(DIGESTS, encoding="utf-8") as f:
            want = {rel: d for d, rel in (ln.split() for ln in f if ln.strip())}
    except OSError as e:
        return [f"{DIGESTS}: {e.strerror}"]
    have = {rel: digest(rel) for rel in files() if os.path.exists(os.path.join(LOADER, rel))}
    return ([f"stick/freebsd/loader/{r} is missing" for r in sorted(want.keys() - have.keys())]
            + [f"stick/freebsd/loader/{r} is not in {os.path.basename(DIGESTS)}" for r in sorted(have.keys() - want.keys())]
            + [f"stick/freebsd/loader/{r} has changed" for r in sorted(want.keys() & have.keys()) if want[r] != have[r]])


def draw(where):
    """{path in LOADER: bytes} of everything, with Hello's modules from the directory WHERE."""
    sys.path.insert(0, where)
    try:
        # Python looks in this script's directory too, so it would draw with another hello.py than the one asked for.
        if not os.path.isfile(os.path.join(where, "hello.py")):
            raise ImportError(f"there is no hello.py in {where}")
        import numpy as np
        from PIL import Image, ImageFilter

        import hello
        import hello_layout as at
        from grub_pieces import DRAWING, LATO, QUICKSAND, encode_indexed, keycap
        from painter import Group, Lin, T, ell, line, opaque, poly, rgb, rr, spl, straight
        if DRAWING:
            raise ImportError(DRAWING)
    except ImportError as e:
        sys.exit(f"make-freebsd-art.py: can't draw: {e}.\nIt needs the GRUB design \"Hello\" (hello.py and what it imports) in {where}"
                 " (another place: --hello DIR), and numpy, pycairo and Pillow.")
    ink, soft, sub, quiet = hello.INK, hello.SOFT, hello.SUB, hello.QUIET
    bold, medium, lato = QUICKSAND % "Bold", QUICKSAND % "Medium", LATO % "Medium"
    out = {}

    def save(name, a):
        """A as RGBA; a picture without alpha gets it."""
        if a.shape[2] == 3:
            a = np.concatenate([a, np.full(a.shape[:2] + (1,), 255, np.uint8)], -1)
        f = io.BytesIO()
        Image.fromarray(a).save(f, "PNG", optimize=True)
        out[f"images/{name}.png"] = f.getvalue()

    # --- The wall, the ledge and the otter -----------------------------------------------------
    # The loader can fill the lines above the text console's first one with a plain colour alone, one of its
    # 256: so the wall is white at the very top.
    x, y, size = 1420, 602, 1.10
    a = np.clip(hello.room(x - 1040, x + 1040, x, y, size).small()[..., :3], 0, 1)
    wall = a[:, 4:5].copy()
    white = np.clip((np.arange(1080) - 26) / 210, 0, 1)
    white = (white * white * (3 - 2 * white))[:, None, None]
    wall, a = 1 + (wall - 1) * white, 1 + (a - 1) * white
    c, ys = np.arange(-1040, 1040) + .5, np.arange(1080) + .5
    keep = np.clip((640 - np.abs(c)) / 100, 0, 1)[None, :] * np.clip((ys - TOP) / 85, 0, 1)[:, None]
    keep = (keep * keep * (3 - 2 * keep))[..., None]
    room = (wall + (a - wall) * keep)[:, 400:-400]
    for i, (y0, y1) in enumerate(zip(BANDS, BANDS[1:])):        # a line of the next, so that no step shows
        save(f"wall-{i + 1}", np.repeat(np.rint(wall[y0:y1 + 1] * 255).astype(np.uint8), 2, 1))

    save("wall-low", np.repeat(np.rint(wall[TOP:] * 255).astype(np.uint8), 2, 1))
    save("ledge", np.repeat(np.repeat(np.rint(wall[-1:] * 255).astype(np.uint8), 2, 1), 2, 0))

    def otter(name, scale):
        w, h = 1280 * scale // 100, 930 * scale // 100
        p = room[TOP:]
        if scale != 100:
            p = np.stack([np.asarray(Image.fromarray(p[..., i].astype(np.float32)).resize((w, h), Image.LANCZOS)) for i in range(3)], -1)
        p = opaque(np.clip(p, 0, 1))
        # Few colours where the fur is, so that the file is half as large; the wall keeps all of its own.
        g = Image.fromarray(p).convert("L")
        far = np.asarray(g.filter(ImageFilter.MaxFilter(5))).astype(int) - np.asarray(g.filter(ImageFilter.MinFilter(5)))
        busy = np.asarray(Image.fromarray(((far > 8) * 255).astype(np.uint8)).filter(ImageFilter.MedianFilter(5))) > 0
        few = Image.open(io.BytesIO(encode_indexed(p[busy][None], 96, "#FFFFFF"))).convert("RGB")
        p[busy] = np.asarray(few)[0]
        for i, (x0, x1) in enumerate(zip(CUTS, CUTS[1:])):
            save(f"{name}-{i + 1}", p[:, (x0 + 640) * scale // 100:(x1 + 640) * scale // 100])
    otter("otter", 100)
    otter("small", 50)

    # --- The evening after Enter -----------------------------------------------------------------
    # From and to colour 234 of the loader's palette: above it is the plain strip, below it the loader's messages.
    g = hello.night().astype(np.float32)
    y = np.arange(216) + .5
    k = np.clip(np.minimum((y - 6) / 90, (215 - y) / 80), 0, 1)[:, None, None]
    k = k * k * (3 - 2 * k)
    g = np.rint(28 + (g - 28) * k).astype(np.uint8)
    for i in range(4):
        save(f"night-{i + 1}", g[i * 54:i * 54 + 55])

    # --- The menu ---------------------------------------------------------------------------------
    def icon(g, kind):
        w = 3.8
        if kind == "play":
            g.fill(poly((-9, -14), (15, 0), (-9, 14)), "#FFFFFF")
            g.stroke(poly((-9, -14), (15, 0), (-9, 14)), "#FFFFFF", 5)
        elif kind == "shield":
            g.stroke(spl([(0, -18, 0), (8, -13.5), (16, -12, 0), (15, 3), (0, 18, 0), (-15, 3), (-16, -12, 0), (-8, -13.5)]), "#FFFFFF", w)
            g.stroke(line((-6.5, 0), (-1.5, 5.5), (7, -5.5)), "#FFFFFF", w)
        elif kind == "shell":           # a spanner
            g.stroke(line((-14, 14), (4, -4)), "#FFFFFF", 7)
            g.stroke(spl([(15, -9), (12, -1), (4, 0), (0, -5), (2, -12), (9, -15)], False), "#FFFFFF", 5)
        elif kind == "screen":
            g.stroke(rr(-18, -15, 36, 24, 4), "#FFFFFF", w)
            g.stroke(line((-8, 17), (8, 17)), "#FFFFFF", w)
        elif kind == "prompt":
            g.stroke(line((-14, -11), (-3, 0), (-14, 11)), "#FFFFFF", w)
            g.stroke(line((2, 12), (15, 12)), "#FFFFFF", w)
        elif kind == "text":
            for y, r in ((-12, 16), (-4, 6), (4, 16), (12, 2)):
                g.stroke(line((-16, y), (r, y)), "#FFFFFF", w)
        elif kind == "back":
            g.stroke(line((16, 0), (-14, 0)), "#FFFFFF", w)
            g.stroke(line((-4, -11), (-15, 0), (-4, 11)), "#FFFFFF", w)
        else:
            hello.icon(g, kind, "#FFFFFF", w)

    def tile(g, x, y, size, kind, colours):
        with g.at(x, y, size / 68):
            q = g.sub((-50, -50, 50, 50))
            q.fill(rr(-34, -34, 68, 68, 18), Lin(0, -34, 0, 34, (0, colours[0]), (1, colours[1])))
            q.stroke(rr(-33.3, -33.3, 66.6, 66.6, 17.5), "#FFFFFF", 1.4, .28)
            g.shadow(q, hello.SHADE, .25, 4, 0, 3)
            g.put(q)
            icon(g, kind)

    def paper(name, height, s):
        def d(g):
            p = rr(at.MARGIN, at.MARGIN, at.CARD_W, height, 34)
            g.fill(p.t(T(0, 12)), hello.SHADE, .20, bl=12)
            g.fill(p.t(T(0, 2)), hello.SHADE, .16, bl=2.5)
            g.fill(p, "#FFFFFF")
        save(f"{name}{s}", hello.drawn((0, 0, at.CARD_W + 2 * at.MARGIN, height + 3 * at.MARGIN), s, d, hello.SHADE))

    def row(s, height, pad, radius, where, draw, selected):
        """A row as wide as the card and with room for the glow.  WHERE says which end of the card it is at: what is
        outside the card's round corners stays as it is on the screen."""
        g = Group((0, 0, at.px(at.CARD_W, s), at.px(height + 2 * pad, s)))
        with g.at(s=s / 100):
            g.fill(rr(-50, -50, at.CARD_W + 100, height + 2 * pad + 100, 0), "#FFFFFF")
            if selected:
                w = at.CARD_W - 2 * pad
                g.fill(rr(pad, pad + 3, w, height, radius), "#C9812A", .34, bl=min(3.6, pad / 3.4))
                g.fill(rr(pad, pad, w, height, radius), Lin(0, pad, 0, pad + height, (0, "#FFE2A6"), (1, "#FFCF7A")))
                g.stroke(rr(pad + 1, pad + 1, w - 2, height - 2, radius - 1), "#F3B34E", 2)
            draw(g)
        a = straight(g.small(), "#FFFFFF")
        c = Group((0, 0, at.px(at.CARD_W, s), at.px(height + 2 * pad, s)))
        with c.at(s=s / 100):
            c.fill(rr(0, 0 if where < 0 else -99, at.CARD_W, height + 2 * pad + 99 * ((where >= 0) + (where <= 0)), 34), "#FFFFFF")
        a[..., 3] = np.where(c.small()[..., 3] > .995, 255, 0)
        return a

    count = len(OPTIONS)
    for s in at.SCALES:
        small = s <= 50
        save(f"hello{s}", hello.drawn((-14, 0, 520, 300), s, lambda g: (
            g.text(2, 30, "BackOtter for FreeBSD", bold, 40, hello.RUST),
            g.text(-10, 214, "Hello.", bold, 186, ink, track=-28),
            g.text(2, 282, "Let\u2019s look after this PC.", medium, 38, soft)), ink))
        save(f"title{s}", hello.drawn((-14, 0, 460, 72), s, lambda g: g.text(0, 50, "Other Options", bold, 62, ink, track=-12), ink))
        paper("card", at.card_height(3), s)
        paper("options-card", count * STEP - (STEP - SLIM) + 2 * at.PAD_Y, s)
        for i, (kind, title, more) in enumerate(FIRST):
            def words(g, kind=kind, title=title, more=more):
                y = at.PAD + at.ROW / 2
                tile(g, at.PAD + 62, y, 68, kind, {"play": hello.ORANGE, "options": hello.BROWN, "reboot": hello.SLATE}[kind])
                g.text(134, y - (4 if small else 3), title, bold, 40 if small else 36, ink)
                g.text(135, y + (30 if small else 28), more, lato, 26 if small else 22, sub)
                g.stroke(line((586, y - 10), (596, y), (586, y + 10)), "#7F6049", 3.6)
            for t in "ns":
                save(f"first-{i + 1}{t}-{s}", row(s, at.ROW, at.PAD, 24, (-1, 0, 1)[i], words, t == "s"))
        colours = {"v": hello.TEAL, "m": hello.TEAL, "s": hello.BROWN, "c": hello.BROWN, "t": hello.BROWN}
        middle = at.PAD_Y + SLIM / 2
        for i, (key, kind, title, _) in enumerate(OPTIONS):
            def words(g, key=key, kind=kind, title=title):
                tile(g, 47, middle, 42, kind, colours.get(key, hello.SLATE))
                g.text(84, middle + (11 if small else 10), title, bold, 32 if small else 28, ink)
                w = 54 if key == "q" else 36
                with g.at(at.CARD_W - 28 - w / 2, middle, 1.12 if small else 1):
                    keycap(g, 0, 0, w, "Esc" if key == "q" else key.upper(), "#FFFFFF", "#D3BFA5", ink)
            for t in "ns":
                save(f"{key}-{t}-{s}", row(s, SLIM, at.PAD_Y, 17, (i == count - 1) - (i == 0), words, t == "s"))

        def patch(name, left, draw):
            x0, x1 = at.px(left, s), at.px(564, s)
            y0, y1 = at.px(at.PAD_Y + 8, s), at.px(at.PAD_Y + SLIM - 8, s)
            for t in "ns":
                save(f"state-{name}-{t}-{s}", row(s, SLIM, at.PAD_Y, 17, 0, draw, t == "s")[y0:y1, x0:x1])

        def words_right(g, right, words, size):
            w = g.text(0, -500, words, lato, size, sub)
            g.text(right - w, middle + 8, words, lato, size, sub)
        for on in (0, 1):
            def switch(g, on=on):
                g.fill(rr(502, middle - 14, 52, 28, 14), "#22807C" if on else "#A89A8C")
                g.fill(ell(540 if on else 516, middle, 10.5), "#FFFFFF")
                words_right(g, 490, ("Off", "On")[on], 26 if small else 22)
            patch(("off", "on")[on], SWITCH_X, switch)
        for name, words in CONSOLES:
            patch(name, CONSOLE_X, lambda g, words=words: words_right(g, 554, words, 24 if small else 22))

    # The key lines, and the countdown, which are larger on small screens.
    def keys(g, enter, back, gap):
        def key(x, w, label):
            g.fill(rr(x, 6.5, w, 36, 8.6), "#D3BFA5")
            keycap(g, x + w / 2, 22, w, label, "#FFFFFF", "#D3BFA5", ink)
        near, bold = min(11, gap - 2), LATO % "Semibold"
        key(1, 36, "up")
        key(43, 36, "down")
        x = 89 + g.text(89, 29, "Choose", bold, 21, soft) + gap
        for w, label, words in ((70, "Enter", enter), (52, "Esc", back)):
            if words:
                key(x, w, label)
                x += w + near + g.text(x + w + near, 29, words, bold, 21, soft) + gap
        return x - gap + 2
    widths = {}
    for s in sorted({m[5] for m in RULES if m[5]}):
        gap = 10 if s == at.SMALL_KEYS else 26
        for name, enter, back in (("keys", "Start", None), ("options-keys", "OK", "Back")):
            w = int(keys(Group((0, 0, 900, 46)), enter, back, gap) + 1)
            save(f"{name}{s}", hello.drawn((0, 0, w, 46), s, lambda g: keys(g, enter, back, gap), "#FFFFFF"))
            widths[name, s] = at.px(w, s)
    for s in sorted({m[10] for m in RULES}):
        def plate(g, two):
            g.fill(rr(1, 1, COUNT_W - 2, COUNT_H - 4, 21), hello.SHADE, .20, bl=1)
            g.fill(rr(1, 0, COUNT_W - 2, COUNT_H - 3, 21), "#FFFFFF")
            g.stroke(rr(1.75, .75, COUNT_W - 3.5, COUNT_H - 4.5, 20.5), "#F3B34E", 1.5)
            g.text(20, 29, "Starting in", LATO % "Semibold", 21, ink)
            g.text(DIGIT_X + (30 if two else 18), 29, "s", LATO % "Semibold", 21, ink)
            keycap(g, 232, 21.5, 64, "Space", "#FFFFFF", "#D3BFA5", ink)
            g.text(275, 29, "Wait", LATO % "Semibold", 21, soft)
        for two in (0, 1):
            save(f"count{2 if two else ''}-{s}", hello.drawn((0, 0, COUNT_W, COUNT_H), s, lambda g: plate(g, two), "#FFFFFF"))
        for d in range(10):             # 12 wide each; the first one at DIGIT_X
            def digit(g):
                g.fill(rr(-9, -9, 60, 60, 0), "#FFFFFF")
                g.text(6, 21, str(d), LATO % "Semibold", 21, ink, "m")
            save(f"digit-{d}-{s}", hello.drawn((0, 0, 12, 24), s, digit, "#FFFFFF"))
    for s in sorted({m[4] for m in RULES}):
        w = {}

        def evening(g, x1, x2):
            w[1] = g.text(x1, 62, "Starting BackOtter...", bold, 62, "#F3E3C8", track=-12)
            w[2] = g.text(x2, 116, "Loading it from the stick. This can take a minute.", medium, 30, "#B9B4AC")
        evening(Group((0, 0, 900, 140)), 0, 0)
        save(f"night-words{s}", hello.drawn((0, 0, 720, 140), s, lambda g: evening(g, 360 - w[1] / 2, 360 - w[2] / 2), "#F3E3C8"))
    out[PLACES] = places(at, widths).encode()
    return out


# hello_layout.py's MENUS, but for the countdown's size at the end, and without the key lines on their own:
# lines from, to, columns from, to, the menu's per cent, the key line's, the card's left edge (per
# cent of the screen, and more), the name's top, the key line's middle (thousandths of the screen's height).
RULES = (
    (400, 624, 600, None, 50, 60, 10, -15, 32, -121, 75),
    (625, 869, 780, None, 75, 75, 10, -28, 26, -131, 75),
    (870, 1259, 780, 1269, 75, 60, 10, -28, 30, -170, 75),
    (870, 1259, 1270, None, 100, 100, 12, -97, 30, -217, 100),
    (1260, 1709, 1300, None, 133, 133, 9, -50, 30, -298, 133),
    (1710, None, 2500, None, 200, 200, 14, -272, 30, -448, 200),
    # Upright screens (backotter-picture.lua takes these only for a screen higher than wide): in the middle, above the otter.
    (625, None, 480, 795, 50, 75, 50, -160, 3, 24, 75),
    (870, None, 796, 1300, 75, 75, 50, -240, 3, 30, 75),
    (1260, None, 1300, 2499, 100, 100, 50, -320, 3, 40, 100),
)


def places(at, widths):
    """The Lua table of where everything stands."""
    def px(v, s):
        return at.px(v, s)
    lines = ["-- Written by stick/art/make-freebsd-art.py: don't edit it here.",
             "-- For each kind of screen, in pixels: where the pictures stand, from the menu's left edge and top.",
             "return {",
             f"    bands = {{ {', '.join(map(str, BANDS))} }},",
             f"    cuts = {{ {', '.join(map(str, CUTS))} }},",
             "    screens = {"]
    for y0, y1, x0, x1, s, k, left, left_px, top, top_px, count in RULES:
        shape = {"lines": y0, "lines_to": y1 or 99999, "columns": x0, "columns_to": x1 or 99999, "scale": s, "keys": k, "count": count,
                 "left": left, "left_px": left_px, "top": top, "top_px": top_px, "upright": str(left == 50).lower(),
                 "margin": px(at.MARGIN, s), "text": px(-14, s),
                 "width": px(at.CARD_W, s), "card": px(at.CARD_Y, s), "row": px(at.CARD_Y, s), "step": px(at.STEP, s),
                 "options": px(at.OPTIONS_Y, s), "options_step": px(STEP, s),
                 "bottom": px(at.CARD_Y + at.card_height(3) + at.MARGIN, s),
                 "console_x": px(CONSOLE_X, s), "switch_x": px(SWITCH_X, s), "state_y": px(at.PAD_Y + 8, s),
                 "keys_width": widths["keys", k], "options_keys_width": widths["options-keys", k], "keys_height": px(46, k),
                 "count_width": px(COUNT_W, count), "count_height": px(COUNT_H, count),
                 "digit_x": px(DIGIT_X, count), "digit_y": px(8, count), "digit_step": px(12, count),
                 "words_width": px(720, s), "words_height": px(140, s)}
        lines.append("\t{ " + ", ".join(f"{n} = {v}" for n, v in shape.items()) + " },")
    return "\n".join(lines + ["    },", "}"]) + "\n"


def main(argv):
    if argv == ["--check"]:
        bad = check()
        for b in bad:
            print(f"make-freebsd-art.py: {b}", file=sys.stderr)
        return 1 if bad else 0
    if argv and (argv[0] != "--hello" or len(argv) != 2):
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        return 2
    new = draw(os.path.abspath(argv[1]) if argv else HERE)
    for rel in files():
        if rel not in new and os.path.exists(os.path.join(LOADER, rel)):
            os.remove(os.path.join(LOADER, rel))
    os.makedirs(os.path.join(LOADER, "images"), exist_ok=True)
    for rel, data in sorted(new.items()):
        with open(os.path.join(LOADER, rel), "wb") as f:
            f.write(data)
    with open(DIGESTS, "w", encoding="utf-8") as f:
        f.writelines(f"{digest(rel)}  {rel}\n" for rel in files())
    print(f"{len(new)} files, {sum(map(len, new.values()))} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
