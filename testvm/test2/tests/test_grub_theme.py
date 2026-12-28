"""BackOtter's GRUB designs (docs/design/plymouth.md, "GRUB theme"; stick/grub/themes/): the
committed pictures are the ones their art scripts drew (make-grub-art.py --check);
check-theme.py, make-img.sh's check, finds what GRUB couldn't read; the menus stand where they
should at every screen height, worked out as GRUB does it (gfxmenu's gui_canvas.c, gui_list.c
and theme_loader.c, 2.14); and boot-test.py knows each design's screens.

fixtures/grub-frames/ has real screendumps of GRUB (2.14-2ubuntu1, signed, under OVMF with
Secure Boot, 2026-12-27), every tenth point or so of them: DESIGN-WHAT-SIZE.png.  Every test goes
over every design there is.  Python's standard library alone, but for the last test, which
draws nothing and needs what make-grub-art.py needs."""

import functools
import importlib.util
import math
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path

TESTS = Path(__file__).resolve().parent
STICK = TESTS.parent.parent.parent / "stick"
THEMES = STICK / "grub" / "themes"
FRAMES = TESTS / "fixtures" / "grub-frames"
CHECK = STICK / "grub" / "check-theme.py"
ART = STICK / "art" / "make-grub-art.py"
DESIGNS = sorted(p.name for p in THEMES.iterdir() if p.is_dir())
# Every height, in every shape of screen; then every width at some heights.  600 columns are the
# least that Other Options' card needs.
HEIGHTS = [*range(480, 2401), *range(2401, 4321, 7), 4320]
SHAPES = ((4, 3), (5, 4), (16, 10), (16, 9), (21, 9), (1, 1), (3, 4), (10, 16), (9, 16))
UPRIGHT = ((600, 1024), (720, 1280), (768, 1024), (800, 1280), (1080, 1920), (1200, 1920), (1440, 2560), (2160, 3840))
OTHERS = ((1152, 864), (1280, 720), (1280, 1024), (1366, 768), (1440, 900), (1600, 900), (1600, 1200), (1680, 1050),
          (1920, 1200), (1920, 1440), (2256, 1504), (2560, 1080), (2560, 1600), (2880, 1800), (3440, 1440), (3840, 2400),
          (4096, 2160), (5120, 2880), (2304, 1728))
# Upright screens of other shapes, and nearly square ones.
ODD = ((960, 1280), (1024, 1366), (1200, 1600), (1400, 2160), (1440, 1920), (1440, 2160), (1504, 2256), (1536, 2048), (1600, 2560),
       (1620, 2160), (1668, 2224), (1800, 2880), (1824, 2736), (2000, 3000), (2048, 2732), (2160, 2880))
SQUARE = ((1000, 1000), (1024, 1024), (1440, 1440), (1600, 1280), (1600, 1600), (1800, 1440), (1920, 1920), (1920, 2160), (2560, 2048),
          (2560, 2880), (810, 1080), (864, 1152), (900, 1200))
SIZES = ((640, 480), (800, 600), (1024, 768), (1280, 800), (1920, 1080), (2560, 1440), (3840, 2160))


REAL = {*SIZES, *UPRIGHT, *OTHERS, *ODD, *SQUARE}


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


BT = load("grub_theme_boot_test", STICK / "boot-test.py")
sys.path.insert(0, str(STICK / "art"))          # hello_layout.py imports grub_menus
MENUS = load("grub_menus", STICK / "art" / "grub_menus.py")
HELLO = load("hello_layout", STICK / "art" / "hello_layout.py")
ORIGAMI = load("origami_layout", STICK / "art" / "origami_layout.py")
sys.path.pop(0)
# The designs whose menu grub_menus.py places, in the middle; the others' have tests of their own.
LAYOUTS = {"hello": HELLO, "origami": ORIGAMI}
MIDDLE = [d for d in DESIGNS if d not in LAYOUTS]


def png(path):
    """An 8-bit RGB, RGBA or palette PNG: width, height, bytes a pixel, the rows (a palette's as RGB)."""
    data = Path(path).read_bytes()
    w, h, depth, colour, _, _, lace = struct.unpack(">IIBBBBB", data[16:29])
    assert (depth, lace) == (8, 0) and colour in (2, 3, 6), path
    n, at, idat, table = {2: 3, 3: 1, 6: 4}[colour], 8, b"", []
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        idat += data[at + 8:at + 8 + size] if kind == b"IDAT" else b""
        if kind == b"PLTE":
            table = [data[i:i + 3] for i in range(at + 8, at + 8 + size, 3)]
        at += 12 + size
    raw, rows, up = zlib.decompress(idat), [], bytearray(w * n)
    for y in range(h):
        kind, row = raw[y * (w * n + 1)], bytearray(raw[y * (w * n + 1) + 1:(y + 1) * (w * n + 1)])
        for i in range(w * n):
            a, b, c = (row[i - n] if i >= n else 0), up[i], (up[i - n] if i >= n else 0)
            pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
            row[i] = (row[i] + (0, a, b, (a + b) // 2, a if pa <= pb and pa <= pc else b if pb <= pc else c)[kind]) & 255
        rows.append(b"".join(table[i] for i in row) if colour == 3 else row)
        up = row
    return w, h, 3 if colour == 3 else n, rows


# --- GRUB's layout ------------------------------------------------------------------------------

def first_column(path):
    """The colours of the first column of a PNG with an 8-bit palette.  Left of it is nothing, so each of
    PNG's filters is simple there."""
    data, at, idat = path.read_bytes(), 8, b""
    while at < len(data):
        n, kind = struct.unpack(">I4s", data[at:at + 8])
        if kind == b"PLTE":
            table = data[at + 8:at + 8 + n]
        idat += data[at + 8:at + 8 + n] if kind == b"IDAT" else b""
        at += 12 + n
    (w, h), raw, above, out = size(path), zlib.decompress(idat), 0, []
    for y in range(h):
        kind, v = raw[y * (w + 1)], raw[y * (w + 1) + 1]
        above = (v + (0, 0, above, above // 2, above)[kind]) % 256
        out.append(table[3 * above:3 * above + 3])
    return out


def components(text):
    """A theme file's components: [(kind, {property: value}, [children])]."""
    tokens = re.findall(r'"[^"]*"|[{}+=]|[^\s{}+="]+(?:\+[^\s{}+="]+)?', re.sub(r"(?m)^\s*#.*$", "", text))
    at = tokens.index("+")

    def body():
        nonlocal at
        props, inner = {}, []
        while tokens[at] != "}":
            if tokens[at] == "+":
                inner.append(one())
            else:
                assert tokens[at + 1] == "=", tokens[at:at + 3]
                props[tokens[at]] = tokens[at + 2].strip('"')
                at += 3
        at += 1
        return props, inner

    def one():
        nonlocal at
        assert tokens[at] == "+" and tokens[at + 2] == "{", tokens[at:at + 3]
        kind = tokens[at + 1]
        at += 3
        return (kind, *body())
    out = []
    while at < len(tokens):
        out.append(one())
    return out


@functools.lru_cache(None)
def parts(value):
    m = re.fullmatch(r"(?:(-?\d+)%)?([+-]?\d+)?", value)
    assert m and value, value
    return int(m[1] or 0) * 65536 // 100, int(m[2] or 0)


def length(value, whole):
    """A "P%+N" value of WHOLE pixels (parse_proportional_spec, grub_fixed_sfs_multiply)."""
    share, more = parts(value)
    assert abs(share * whole) < 2**31, f"{value} of {whole} is too much for GRUB's 32 bits"
    return (share * whole >> 16) + more


@functools.lru_cache(None)
def size(path):
    """A picture's width and height; None when there is none."""
    if not path.is_file():
        return None
    data = path.read_bytes()
    if path.suffix == ".png":
        return struct.unpack(">II", data[16:24])
    at = 2
    while data[at + 1] != 0xC0:                 # up to the frame's header
        at += 2 + struct.unpack(">H", data[at + 2:at + 4])[0]
    return struct.unpack(">HH", data[at + 5:at + 9])[::-1]


@functools.lru_cache(None)
def theme_of(design, theme):
    """The theme file's components, each boot_menu's properties as a Menu."""
    def menus(comps):
        return [(k, Menu(design, p) if k == "boot_menu" else p, menus(inner)) for k, p, inner in comps]
    return menus(components((THEMES / design / theme).read_text()))


class Menu:
    """A boot_menu as gui_list.c takes it: its least size, how many rows it shows."""

    def __init__(self, design, props):
        self.props, self.dir = props, THEMES / design
        num = lambda k, d: int(props.get(k, d))
        self.item, self.space, self.pad = num("item_height", 42), num("item_spacing", 16), num("item_padding", 14)
        self.icon = (num("icon_width", 32), num("icon_height", 32), num("item_icon_space", 4))
        self.style = props["selected_item_pixmap_style"]
        # At 0 GRUB stops with an error at an entry that has a class (bitmap_scale.c).
        assert min(self.icon[:2]) >= 1, f"{design}: {self.style}: an icon size of 0"
        self.left, self.right = (self.piece(p)[0] if self.piece(p) else 0 for p in "we")
        assert not any(self.piece(p) for p in ("n", "s", "nw", "ne", "sw", "se")), "a row's box is one piece high"
        assert "item_pixmap_style" not in props
        self.box = [self.piece(p, props.get("menu_pixmap_style", "")) or (0, 0) for p in "wens"]

    @functools.lru_cache(None)
    def piece(self, p, style=None):
        return size(self.dir / (self.style if style is None else style).replace("*", p))

    def least(self):
        return (8 * len("Typical OS") + 2 * self.pad + self.left + self.right + self.icon[2] + self.icon[0]
                + self.box[0][0] + self.box[1][0],
                3 * self.item + 2 * self.space + 2 * self.pad + self.box[2][1] + self.box[3][1])

    def middle(self, width):
        """What the ends leave of WIDTH for a row's middle piece.  Below 0 GRUB stops with an error
        (widget-box.c, set_content_size; bitmap_scale.c); at 0 it draws none."""
        return width - 2 * self.pad - self.box[0][0] - self.box[1][0] - self.left - self.right

    def rows(self, height):
        """get_num_shown_items: the bounds' height is unsigned there."""
        return (height + self.space - 2 * self.pad - self.box[2][1] - self.box[3][1]) % 2**32 // (self.item + self.space)


def layout(design, theme, w, h):
    """[(kind, properties or Menu, x, y, width, height)] of THEME on a W x H screen."""
    out = []

    def place(comps, cx, cy, cw, ch):
        for kind, props, inner in comps:
            what, props = props, props.props if kind == "boot_menu" else props
            mw, mh = (what.least() if kind == "boot_menu"
                      else size(THEMES / design / props["file"]) if kind == "image" else (0, 0))
            pw, ph = (max(length(props.get(k, "0"), of), least) for k, of, least in (("width", cw, mw), ("height", ch, mh)))
            x, y = length(props.get("left", "0"), cw), length(props.get("top", "0"), ch)
            pw, ph = pw if pw > 0 else 32, ph if ph > 0 else 32
            x, y = max(0, cw - 32 if x >= cw else x), max(0, ch - 32 if y >= ch else y)
            pw, ph = min(pw, cw - x), min(ph, ch - y)
            if kind == "canvas":
                out.append((kind, what, cx + x, cy + y, pw, ph))
                place(inner, cx + x, cy + y, pw, ph)
            else:
                out.append((kind, what, cx + x, cy + y, pw, ph))
    place(theme_of(design, theme), 0, 0, w, h)
    return out


def screens():
    for h in HEIGHTS:
        for w in {max(600, h * a // b) for a, b in SHAPES}:
            yield w, h
    yield from sorted(REAL)
    for h in (480, 600, 627, 800, 805, 1024, 1200, 1270, 1440, 1920, 2560):
        for w in range(600, 2000):
            yield w, h
    yield 7680, 4320


@functools.lru_cache(None)
def few_for_origami():
    """For Origami, whose layout takes as long; its sizes have no "to"."""
    edges = {v for m in ORIGAMI.MENUS + ORIGAMI.OPTIONS + ORIGAMI.KEYS for v in m[:2] if v} | {1700, ORIGAMI.CAP}
    corners = {(w + i, h + j) for h, w, *_ in ORIGAMI.MENUS + ORIGAMI.OPTIONS + ORIGAMI.KEYS if w for i in (0, -1) for j in (0, -1)}
    return [(w, h) for i, (w, h) in enumerate(screens())
            if i % 97 == 0 or (w, h) in REAL or i % 5 == 0 and min(abs(v - x) for v in edges for x in (w, h)) <= 1] + sorted(corners)


@functools.lru_cache(None)
def fewer():
    """For Hello, whose layout takes longer: every 24th of screens(), and all near a line or column where its
    menus change, all of REAL, and the corners where one key line takes over from another."""
    def ends(lo, hi):
        return [lo] + ([(off := MENUS.beyond(lo, hi)[1]) - 1, off] if hi else [])
    corners = {(w, h) for top, bottom, left, right, *_ in HELLO.KEY_LINES for h in ends(top, bottom) for w in ends(left, right)}
    edges = {v for m in HELLO.MENUS + HELLO.KEY_LINES + HELLO.UPRIGHT for v in m[:4] if v}
    return [(w, h) for i, (w, h) in enumerate(screens())
            if i % 24 == 0 or (w, h) in REAL or min(abs(v - x) for v in edges for x in (w, h)) <= 1] + sorted(corners)


def between(w, h, menus=MENUS.SIZES):
    """Whether a menu's "to" is just passed: it still shows, but as on a smaller screen."""
    return any(hi and hi < x < MENUS.beyond(lo, hi)[1]
               for top, bottom, left, right, *_ in menus for lo, hi, x in ((top, bottom, h), (left, right, w)))


class MiddleMenus(unittest.TestCase):
    def split(self, design, theme, w, h):
        """The menus on the screen as (rows' menus, key lines, the rest), those switched off left out
        once it is sure that they show nothing."""
        rows, keys, rest = [], [], []
        for c in layout(design, theme, w, h):
            kind, m, x, y, cw, ch = c
            if kind != "boot_menu":
                rest += [c] if kind != "canvas" else []
                continue
            at = f"{design} {theme} {w}x{h}: {m.style} "
            if m.piece("c"):
                self.assertGreaterEqual(m.middle(cw), 0, at)
            if ch <= 32 or cw <= 32:
                # Off: nothing to see in its first 32 lines or columns (grub_pieces.py's OFF).
                if m.rows(ch) and (m.dir, m.style, ch <= 32) not in self.blank:
                    self.assertLessEqual(self.top_alpha(m) if ch <= 32 else self.side_alpha(m), 3, at + "switched off shows")
                    self.blank.add((m.dir, m.style, ch <= 32))
            else:
                (keys if m.style.startswith("keys") else rows).append(c)
        return rows, keys, rest

    blank: set = set()

    def top_alpha(self, m):
        pieces = [png(m.dir / m.style.replace("*", p)) for p in "wce" if m.piece(p)]
        self.assertEqual({(h, n) for _, h, n, _ in pieces}, {(m.item, 4)})
        if m.icon[0] > 1:
            self.assertGreaterEqual((m.item - m.icon[1]) // 2, 32, m.style)
        return max(max(r[3::4]) for *_, px in pieces for r in px[:32])

    def side_alpha(self, m):
        """What is in the first 32 columns: those of the left piece, or, of a right piece that ends
        there, its last ones, and those of the entries' pictures."""
        ((p, (w, _)),) = [(p, m.piece(p)) for p in "wce" if m.piece(p)]
        self.assertIn(p, "we")
        self.assertGreaterEqual(w, 32)
        px = png(m.dir / m.style.replace("*", p))[3]
        worst = max(max((r[:128] if p == "w" else r[-128:])[3::4]) for r in px)
        if m.icon[0] > 1:
            for f in (m.dir / "icons").glob("*.png"):
                w, _, _, px = png(f)
                worst = max(worst, *(max(r[3:4 * math.ceil(32 * w / m.icon[0]) + 4:4]) for r in px))
        return worst

    def test_the_first_screen(self):
        for design in MIDDLE:
            seen = set()
            for w, h in screens():
                rows, keys, _ = self.split(design, "theme.txt", w, h)
                at = f"{design} {w}x{h}: "
                self.assertEqual((len(rows), len(keys)), (1, 1), at + "one menu, one key line")
                (_, m, x, y, cw, ch), (_, k, kx, ky, kw, kh) = rows[0], keys[0]
                self.assertEqual(ch, 3 * m.item + 2 * m.space, at + "its three rows")
                self.assertEqual(m.rows(ch), 3, at)
                self.assertEqual(cw, int(m.props["width"]), at)
                # The pill is one right piece, so it ends where the menu does.
                self.assertEqual((m.left, m.piece("c"), m.props["scrollbar_left_pad"]), (0, None, "0"))
                x, cw = x + cw - m.right, m.right
                self.assertGreaterEqual(x, 0, at)
                self.assertGreater(m.left + sum(m.icon[::2]), w, at + "the entries' titles are off the screen")
                self.assertEqual(m.piece("e")[1], m.item, at + "a pill drawn at this size")
                # GRUB makes the key line's menu wider (item_icon_space), but only its left piece is
                # drawn.  Its first 32 columns are blank.
                kx, kw = kx + 32, k.piece("w")[0] - 32
                self.assertTrue(0 < kx and kx + kw < w and k.piece("w")[1] == k.item <= kh, at + "the key line is whole")
                self.assertLessEqual(ky + k.item, h, at)
                # The last pill (its margin is in the row) ends above the key line.
                self.assertLess(y + ch + m.space // 2, ky, at + "the rows and the key line apart")
                if not between(w, h):
                    self.assertLessEqual(abs(2 * x + cw - w), 3, at + "in the middle")
                    self.assertLessEqual(abs(2 * kx + kw - w), 2, at)
                    self.assertLessEqual(abs(y + ch / 2 - h * MENUS.ROWS_AT / 100), 5, at)
                    self.assertGreater(ky + k.item, h - 40, at)
                    # Below the greeting, whose letters end at 22.6% of the picture's height.
                    top = y + (m.item - MENUS.PILL[int(re.search(r"\d+", m.style)[0])][1]) // 2
                    self.assertGreater(top, .224 * h, at + "the first row and the greeting apart")
                seen.add(m.style)
            self.assertGreater(len(seen), 1, design)

    def test_which_size(self):
        want = {(640, 480): 50, (800, 600): 50, (1024, 768): 75, (1280, 800): 75, (1920, 1080): 100, (2560, 1440): 175,
                (3840, 2160): 175, (600, 1024): 50, (768, 1024): 50, (800, 1280): 100, (1080, 1920): 100,
                (1200, 1920): 100, (1440, 2560): 175}
        for design in MIDDLE:
            for (w, h), scale in want.items():
                self.assertFalse(between(w, h), f"{w}x{h}")
                ((_, m, *_),), _, _ = self.split(design, "theme.txt", w, h)
                self.assertEqual(m.style, f"pill{scale}_*.png", f"{design} {w}x{h}")

    def test_what_is_between_two_sizes(self):
        # What theme.txt's comment and plymouth.md say.
        lines, columns = ({x for x in range(480, 4321) if between(*at(x))} for at in (lambda x: (5000, x), lambda x: (x, 400)))
        self.assertEqual(lines, {*range(623, 627), *range(801, 805), *range(1253, 1270)})
        self.assertEqual(columns, {*range(783, 790), *range(1315, 1336)})

    def test_other_options(self):
        for design in MIDDLE:
            for w, h in screens():
                at = f"{design} {w}x{h}: "
                rows, keys, _ = self.split(design, "options.txt", w, h)
                self.assertEqual((len(rows), len(keys)), (1, 1), at)
                (_, m, x, y, cw, ch), (_, k, kx, ky, _, kh) = rows[0], keys[0]
                self.assertEqual(m.style, "bar_*.png")
                self.assertTrue(x >= 0 and x + cw <= w and y >= 0 and cw == int(m.props["width"]), at)
                if not between(w, h):
                    self.assertLessEqual(y + ch, ky, at + "the list and the key line apart")
                # Eleven under UEFI: the list has no need of its scrollbar.
                self.assertGreaterEqual(m.rows(ch), 11, at)
                kx, kw = kx + 32, k.piece("w")[0] - 32
                self.assertTrue(kx > 0 and kx + kw < w and k.item <= kh, at + "the key line is whole")
                if not between(w, h) and w >= 640:
                    self.assertLessEqual(abs(2 * kx + kw - w), 2, at)

    def test_the_countdown(self):
        for design in MIDDLE:
            for w, h in screens():
                rows, keys, rest = self.split(design, "theme.txt", w, h)
                (bar,) = [c for c in rest if c[0] == "progress_bar"]
                self.assertEqual(bar[1]["id"], "__timeout__")
                # Other Options... has it too, below its last row.
                comps = layout(design, "options.txt", w, h)
                (bar2,), lst = [[c for c in comps if c[0] == k] for k in ("progress_bar", "boot_menu")]
                (_, m, _, y, _, _), = [c for c in lst if c[1].style.startswith("bar")]
                self.assertEqual((bar2[1], bar2[2:]), (bar[1], bar[2:]))
                self.assertLessEqual(y + m.box[2][1] + 11 * m.item + 10 * m.space, bar2[3], f"{design} {w}x{h}")
                self.assertLessEqual(rows[0][3] + rows[0][5] + rows[0][1].space // 2, bar[3], f"{w}x{h}")
                if not between(w, h):
                    self.assertLessEqual(bar[3] + bar[5], keys[0][3], f"{design} {w}x{h}: the countdown over the key line")

class HelloMenus(unittest.TestCase):
    """The design "Hello": hello_layout.py's menus."""

    KINDS = {"theme.txt": ({"hello", "rows", "card", "card-shade", "keys"}, "bar", 3),
             "options-efi.txt": ({"title", "tools", "firmware", "efi", "efi-shade", "keys-other"}, "slim", 11),
             "options-pc.txt": ({"title", "tools", "pc", "pc-shade", "keys-other"}, "slim", 9),
             "options.txt": ({"keys-other"}, None, 0)}

    @functools.lru_cache(None)
    def shown(self, theme, w, h):
        """{name: (x, y, width, height)} of the pictures that show, each once, and the menus' bars.  What
        else GRUB draws is under one of the two strips, or blank."""
        out, bars, d, ledge = {}, [], THEMES / "hello", length("91%+1", h)
        at = f"{theme} {w}x{h}: "
        for kind, m, x, y, cw, ch in layout("hello", theme, w, h):
            if kind not in ("image", "boot_menu"):
                continue
            file = m["file"] if kind == "image" else m.style
            name = re.match(r"[a-z]+(-[a-z]+)?", file)[0]
            if name.startswith("wall"):
                self.assertEqual((x, y, cw, ch) in ((0, 0, w, 32), (0, 0, 32, ledge)), True, at + name)
            elif name == "line":                    # options.txt's list
                continue
            elif cw <= 32 or y + ch <= 32:
                # Off.  Below the left strip can only be: the key line's blank columns; of a card's shadow or a
                # bar, its last lines (on narrow screens of 627 to 660 lines alone); a column of the upright picture, one
                # wide or under the same picture.
                shadow = 0
                if name.endswith("-shade"):
                    shadow = 2 * HELLO.MARGIN * ch / HELLO.PLACES[name][3]
                elif name == "slim":
                    shadow = 14 * int(re.search(r"\d+", file)[0]) / 100
                self.assertTrue(y + ch <= 32 or x + cw <= 32 and (
                    y + ch <= ledge or name.startswith("keys") or name == "upright" and (cw == 1 or name in out)
                    or shadow and y + ch - shadow <= ledge), f"{at}{name} is off, and shows")
            elif kind == "image":
                self.assertNotIn(name, out, at + "twice")
                own = size(d / file)
                if name == "upright":
                    self.assertTrue((x, y) == (0, 0) and (cw, ch) == (w, h) or between(w, h, HELLO.UPRIGHT), at + name)
                elif name in HELLO.STRETCHED:
                    self.assertEqual((cw, ch), (int(m["width"]), int(m["height"])) if "width" in m else own, at + name)
                else:
                    self.assertEqual((cw, ch), own, at + name + " is whole")
                out[name] = (x, y, cw, ch)
            elif name.startswith("keys"):
                self.assertNotIn(name, out, at + "twice")
                self.assertEqual((m.piece("w")[1], m.rows(ch)), (m.item, 1), at + name)
                self.assertGreaterEqual(ch, m.item, at + name)
                out[name] = (x + 32, y, m.piece("w")[0] - 32, m.item)
            else:
                bars.append((m, x, y, cw, ch))
        return out, bars

    def test_the_menus(self):
        for theme, (kinds, style, count) in self.KINDS.items():
            for w, h in fewer():
                at = f"{theme} {w}x{h}: "
                got, bars = self.shown(theme, w, h)
                self.assertEqual(set(got) - {"upright"}, kinds, at)
                for name, (x, y, cw, ch) in got.items():
                    self.assertTrue(x + cw <= w and y + ch <= h, f"{at}{name} is off the screen")
                    if name != "upright" and not between(w, h, HELLO.MENUS + HELLO.KEY_LINES):
                        self.assertTrue(x >= 32 and y >= 32, f"{at}{name} is under a strip")
                keys = got["keys" if theme == "theme.txt" else "keys-other"]
                self.assertEqual(len(bars), 1 if style else 0, at)
                if not style:
                    continue
                (m, x, y, cw, ch), = bars
                s = int(re.search(r"\d+", m.style)[0]) / 100
                card = got[{"theme.txt": "card"}.get(theme, theme[8:-4])]
                cx, cy, cr, cb = card[0], card[1], card[0] + card[2], card[1] + card[3]
                # The bar: one right piece at its drawn size, COUNT rows, inside the card, the titles right of the list.
                self.assertEqual((m.left, m.piece("c"), m.piece("e")), (0, None, (cw, m.item)), at)
                self.assertEqual((m.rows(ch), m.props["scrollbar_left_pad"]), (count, "0"), at)
                self.assertGreater(m.icon[2], cw)           # GRUB draws nothing outside the list's own box
                self.assertLessEqual(ch, count * m.item + (count - 1) * m.space, at)
                glow, step = 14 * s, m.item + m.space
                self.assertTrue(cx - 2 <= x + glow and x + cw - glow <= cr + 2 and cy - 2 <= y + glow
                                and y + (count - 1) * step + m.item - glow <= cb + 2, at + "the bar is in the card")
                # Each row's words are in the middle of its bar.
                words = got["rows" if theme == "theme.txt" else "tools"]
                self.assertLessEqual(abs(y + m.item / 2 - words[1] - (38 if theme == "theme.txt" else 27) * s), 3, at + "words and bar")
                self.assertLessEqual(cb, keys[1], at + "the card and the key line apart")
                self.face(at, w, h, "upright" in got, cr, cb, keys)

    def face(self, at, w, h, upright, right, bottom, keys):
        """The card doesn't cover the otter's eyes, nose or mouth, nor, on the shapes of screen there
        are, an upright screen's card the head, or the key line a paw."""
        x0, x1, x, y, size_ = HELLO.UPRIGHT_ROOM if upright else HELLO.WIDE
        if upright:
            fx, fy, off, down = w / (x1 - x0), h / 1080, 0, 0
        else:
            fx = fy = max(w / (x1 - x0), h / 1080)
            off, down = (w - (x1 - x0) * fx) / 2, (h - 1080 * fy) / 2
        eyes = (x + HELLO.EYES * size_ - x0) * fx + off
        crown = (y + (HELLO.CROWN if (w, h) in REAL else HELLO.BROWS) * size_) * fy + down
        self.assertTrue(right <= eyes or bottom <= crown, f"{at}the card ends at {right:.0f}, {bottom:.0f}; the eyes begin at "
                                                          f"{eyes:.0f}, the head at {crown:.0f}")
        if (w, h) not in REAL:
            return
        paw = (x + HELLO.PAW_X * size_ - x0) * fx + off
        between = paw + HELLO.PAWS * size_ * fx, 2 * (x - x0) * fx + 2 * off - paw - HELLO.PAWS * size_ * fx
        self.assertTrue(keys[0] + keys[2] <= paw or between[0] <= keys[0] and keys[0] + keys[2] <= between[1]
                        or keys[1] >= (HELLO.LEDGE + 62 * size_) * fy + down, f"{at}the key line and a paw")

    def test_switched_off_shows_nothing(self):
        # shown() says where; here, that a key line's first columns are blank, and the strips paint
        # over the menus: what comes first in the file is on top.
        for f in (THEMES / "hello").glob("keys*.png"):
            _, _, n, rows = png(f)
            self.assertEqual((n, max(max(r[3:32 * 4:4]) for r in rows)), (4, 0), f.name)
        for theme in self.KINDS:
            files = [c[1]["file"] for c in layout("hello", theme, 1920, 1080) if c[0] == "image"]
            self.assertEqual([f.startswith("wall") for f in files], [True] * 2 + [False] * (len(files) - 2), theme)

    def test_which_size(self):
        want = {(640, 480): 50, (800, 600): 50, (1024, 768): 75, (1280, 720): 75, (1280, 800): 75, (1366, 768): 75,
                (1280, 1024): 100, (1920, 1080): 100, (1920, 1200): 100, (2560, 1440): 133, (3840, 2160): 200,
                (600, 1024): 50, (768, 1024): 50, (720, 1280): 50, (800, 1280): 75, (1080, 1920): 100, (1200, 1920): 100,
                (1440, 2560): 100, (2160, 3840): 100, (1152, 864): 75, (1440, 900): 100, (1600, 1200): 100,
                (1920, 1440): 133, (2560, 1600): 133, (3440, 1440): 133, (4096, 2160): 200}
        for (w, h), scale in want.items():
            self.assertFalse(between(w, h, HELLO.MENUS), f"{w}x{h}")
            got, ((m, *_),) = self.shown("theme.txt", w, h)
            self.assertEqual((m.style, "upright" in got), (f"bar{scale}_*.png", h > w), f"{w}x{h}")
        for w, h in REAL:                       # with the otter whole on every upright screen but SQUARE's
            self.assertFalse(between(w, h, HELLO.MENUS), f"{w}x{h}")
            for theme in ("theme.txt", "options-efi.txt"):
                self.assertEqual("upright" in self.shown(theme, w, h)[0], h > w and (w, h) not in SQUARE, f"{theme} {w}x{h}")

    def test_the_plain_list(self):
        # options.txt: GRUB's own font, in a card that holds eleven rows on every screen, and the longest title.
        sides = sum(size(THEMES / "hello" / f"{p}.png")[0] for p in ("list_w", "list_e", "line_w", "line_e"))
        self.assertGreaterEqual(512 - sides, 8 * max(len(t) for _, t in HELLO.OPTION_ROWS + HELLO.UEFI_ROWS))
        for w, h in fewer():
            at = f"{w}x{h}: "
            comps = layout("hello", "options.txt", w, h)
            (_, m, x, y, cw, ch), = [c for c in comps if c[0] == "boot_menu" and c[1].style.startswith("line")]
            self.assertEqual((cw, m.props["scrollbar"]), (512, "true"), at)
            self.assertGreaterEqual(m.rows(ch), 11, at)
            self.assertTrue(x + cw <= w and y + ch <= self.shown("options.txt", w, h)[0]["keys-other"][1], at)

    def test_the_countdown(self):
        # Top right, above or beside the words: "Hello." and "Other Options" are 480 design pixels wide at most.
        for theme in ("theme.txt", "options-efi.txt"):
            for w, h in fewer():
                (_, p, x, y, cw, ch), = [c for c in layout("hello", theme, w, h) if c[0] == "progress_bar"]
                got, ((m, *_),) = self.shown(theme, w, h)
                s = int(re.search(r"\d+", m.style)[0]) / 100
                name, wide = ("hello", 200) if theme == "theme.txt" else ("title", 414)
                self.assertEqual((p["id"], cw, ch), ("__timeout__", 200, 32))
                cw += 32                    # its two ends
                self.assertTrue(x + cw + 16 <= w and (got[name][0] + wide * s <= x or y + ch <= got[name][1] + 4), f"{theme} {w}x{h}")


class OrigamiMenus(unittest.TestCase):
    """The design "Origami": origami_layout.py's menus."""

    KINDS = {"theme.txt": ({"name", "rows", "keys"}, "bar", 3),
             "options-efi.txt": ({"title", "tools", "firmware", "sheet", "sheet-shade", "keys-other"}, "slim", 11),
             "options-pc.txt": ({"title", "tools", "sheet", "sheet-shade", "keys-other"}, "slim", 9),
             "options.txt": ({"keys-other"}, None, 0)}
    DIR = THEMES / "origami"

    @functools.lru_cache(None)
    def shown(self, theme, w, h):
        """({name: (x, y, width, height)} of the menu on top, its bar's Menu and place or None, its plate, the folds'
        places).  Every smaller menu that is on too is behind the plate, the sheet or the larger key line; one that is
        off is one line or one column of the screen.  The plain ground covers the line, and the column down to
        above the hills; what may show below that is in left_over()."""
        at = f"{theme} {w}x{h}: "
        out, menus, plates, folds, bar = {}, {}, [], [], {}
        items = [c for c in layout("origami", theme, w, h) if c[0] in ("image", "boot_menu")]
        file = lambda c: c[1]["file"] if c[0] == "image" else c[1].style
        down = length(ORIGAMI.COVER_H, h)
        covers = [i for i, c in enumerate(items) if file(c) == "ground.png" and c[2:] in ((0, 0, w, 32), (0, 0, 1, down))]
        self.assertEqual(len(covers), 2, at + "the ground over the first line and column")
        for i, c in enumerate(items):
            name, (x, y, cw, ch) = re.match(r"[a-z]+(-[a-z]+)?", file(c))[0], c[2:]
            if i in covers or name == "line" or name == "keys" and theme != "theme.txt":
                continue
            if x + cw < 32 or y + ch < 32:          # off; a fold's comes before the ground
                self.assertTrue(x + cw == 1 or y + ch < 32 or (w, h) not in REAL, f"{at}{file(c)}: {cw} columns show")
                self.assertTrue(name.startswith("fold") or i > max(covers), f"{at}{file(c)} is off, and over the ground")
                self.assertTrue(name in self.CLEAR or y + ch <= max(down, 32) or self.left_over(theme, w, h),
                                f"{at}{file(c)} is off, and shows below the ground")
                continue
            self.assertTrue(x + cw <= w and y + ch <= h, f"{at}{file(c)} is off the screen")
            if name.startswith("fold"):
                self.assertLess(i, min(covers), at)
                folds.append((x, y, cw, ch))
            elif name == "ground":
                plates.append((x, y, cw, ch))
            elif name.startswith("keys"):
                self.assertEqual((cw, ch), size(self.DIR / file(c)), at + "the key line is whole")
                s = ch / ORIGAMI.KEYS_H             # the strip in the picture, without the end where its corner is folded
                paper = x + 6 * s, y + 2 * s, cw - 26 * s, ch - 10 * s
                if name in out:
                    self.inside(paper, at + "a smaller key line shows", strip)
                else:
                    out[name], strip = (x, y, cw, ch), paper
            else:
                menus.setdefault(len(plates), []).append((name, c))
        # The menus, one for each plate that is on; the first is the largest, and on top.
        self.assertEqual(len(plates), len(menus), at)
        if menus:                       # what is first is painted last: the selection over the words, these over the sheet
            order = [name for name, _ in menus[0]]
            self.assertEqual(order, [n for n in ("bar", "slim", "title", "tools", "firmware", "rows", "name", "sheet", "sheet-shade") if n in order], at)
        for n, items_ in sorted(menus.items()):
            for name, (kind, m, x, y, cw, ch) in items_:
                if n and out.get(name, bar.get("at", ())[1:]) != (x, y, cw, ch):    # two entries can have the same menu
                    if kind == "boot_menu":         # without its glow, on the last row too
                        n, step = round(14 * int(re.search(r"\d+", m.style)[0]) / 100), m.item + m.space
                        x, y, cw, ch = x + n, y + n, cw - 2 * n, (m.rows(ch) - 1) * step + m.item - 2 * n
                    boxes = [plates[0]] + ([out["sheet"]] if "sheet" in out else [])
                    self.inside((x, y, cw, ch), f"{at}{name} of a smaller menu shows", *boxes)
                elif n:
                    continue
                elif kind == "boot_menu":
                    self.assertFalse(bar, at)
                    bar = {"at": (m, x, y, cw, ch)}
                else:
                    own = (int(m["width"]), int(m["height"])) if "width" in m else size(self.DIR / m["file"])
                    self.assertEqual((cw, ch), own, f"{at}{name} is whole")
                    self.assertNotIn(name, out, at + "twice")
                    out[name] = (x, y, cw, ch)
        return out, bar.get("at"), plates[0] if plates else None, folds

    # Their first column is transparent: test_the_covers.
    CLEAR = {"keys", "keys-other", "fold-left", "fold-right"}

    def left_over(self, theme, w, h):
        """Where the first column of a larger sheet that is off may show below the ground's column: on screens
        narrower than 4:3."""
        return theme.startswith("options-") and (3 * w < 4 * h or (w, h) not in REAL)

    def inside(self, box, msg, *covers):
        """BOX is behind COVERS, which are one above the other."""
        x, y, w, h = box
        top, bottom = min(c[1] for c in covers), max(c[1] + c[3] for c in covers)
        self.assertTrue(top <= y and y + h <= bottom and all(c[0] <= x and x + w <= c[0] + c[2] for c in covers
                                                          if y < c[1] + c[3] and c[1] < y + h), f"{msg}: {box} in {covers}")

    def head(self, theme, w, h):
        """Where the otter's head (its left, top and right) and eyes (left, top) are."""
        f, dx = max(w / ORIGAMI.WIDTH, h / ORIGAMI.HEIGHT), ORIGAMI.OTTER_X if theme == "theme.txt" else ORIGAMI.OPTIONS_X
        place = lambda x, y: (w / 2 + (x + dx - ORIGAMI.WIDTH / 2) * f, h / 2 + (y - 540) * f)
        left, top, right = ORIGAMI.OTTER_HEAD
        return (*place(left, top), place(right, top)[0], *place(*ORIGAMI.OTTER_EYES))

    def test_the_menus(self):
        for theme, (kinds, style, count) in self.KINDS.items():
            for w, h in few_for_origami():
                at = f"{theme} {w}x{h}: "
                got, bar, plate, folds = self.shown(theme, w, h)
                self.assertEqual(set(got), kinds, at)
                self.assertEqual((bar is None, len(folds)), (style is None, 4 if w >= 1700 else 2), at)
                (_, p, x, y, cw, ch), = [c for c in layout("origami", theme, w, h) if c[0] == "progress_bar"]
                self.assertEqual((p["id"], y, cw, ch), ("__timeout__", 0, 200, 26))
                self.assertTrue(all(fx + fw <= x or fx >= x + cw + 32 for fx, _, fw, _ in folds), at + "the countdown and a corner")
                if not style:
                    continue
                m, x, y, cw, ch = bar
                s = int(re.search(r"\d+", m.style)[0]) / 100
                # The bar: one right piece at its drawn size, COUNT rows; the titles right of the list.
                self.assertEqual((m.left, m.piece("c"), m.piece("e")), (0, None, (cw, m.item)), at)
                self.assertEqual((m.rows(ch), m.props["scrollbar_left_pad"]), (count, "0"), at)
                self.assertGreater(m.icon[2], cw)           # GRUB draws nothing outside the list's own box
                self.assertLessEqual(ch, count * m.item + (count - 1) * m.space, at)
                glow, step = 14 * s, m.item + m.space
                end = y + (count - 1) * step + m.item - glow
                words = got["rows" if theme == "theme.txt" else "tools"]
                row, rows_at = (90, ORIGAMI.STEP) if theme == "theme.txt" else (48, ORIGAMI.SLIM_STEP)
                self.assertLessEqual(abs(y + m.item / 2 - words[1] - (row / 2 - (1 if theme == "theme.txt" else 0)) * s), 3, at + "words and bar")
                self.assertLessEqual(abs(step - rows_at * s) * (count - 1), 2, at + "the last row's words and bar")
                self.assertTrue(x + glow <= words[0] + 1 and words[0] + words[2] <= x + cw - glow + 1, at + "words in the bar")
                top = got["name" if theme == "theme.txt" else "sheet"]
                keys = got["keys" if theme == "theme.txt" else "keys-other"]
                self.assertGreaterEqual(top[1], 31, at + "room for the countdown")
                self.assertLessEqual(end if theme == "theme.txt" else top[1] + top[3], keys[1], at + "the menu and the key line apart")
                left, crown, right, ex, ey = self.head(theme, w, h)
                if theme == "theme.txt":                    # all of the menu above the head; its glow may touch it
                    self.assertLessEqual(end, crown if (w, h) in REAL else ey, at + "the menu and the otter")
                    self.assertLessEqual(plate[1] + plate[3], ey, at + "the plate and the eyes")
                else:
                    self.assertTrue(x + glow <= top[0] + 14 * s and x + cw - glow <= top[0] + top[2] + 1 and end <= top[1] + top[3], at)
                    shade = got["sheet-shade"]
                    self.assertTrue(right <= top[0] + (.05 if (w, h) in REAL else .3) * (right - left) or top[1] + top[3] <= ey, f"{at}the sheet and the otter's face")
                    self.assertTrue(all(abs(top[i] - shade[i] - ORIGAMI.MARGIN * s) <= 1 for i in (0, 1)), at + "the sheet and its shadow")
                for fx, fy, fw, fh in folds:                # a fold's long side runs from corner to corner
                    for bx, by, bw, bh in (top,):
                        near = bx if fx == 0 else w - bx - bw
                        self.assertGreaterEqual(near / fw + by / fh, 1 if (w, h) in REAL else .9, at + "a corner over the menu")

    def test_the_ground_s_column_ends_above_the_hills(self):
        """Over them it would be a dark line at the screen's left edge."""
        ground = bytes.fromhex(ORIGAMI.GROUND[1:])
        for theme in self.KINDS:
            f = self.DIR / re.search(r'^desktop-image: "([^"]+)"', (self.DIR / theme).read_text(), re.M)[1]
            self.assertEqual(size(f), (ORIGAMI.WIDTH, ORIGAMI.HEIGHT))
            hills = next(y for y, c in enumerate(first_column(f)) if max(abs(a - b) for a, b in zip(c, ground)) > 8)
            for w, h in few_for_origami():
                top = h / 2 + (hills - ORIGAMI.HEIGHT / 2) * max(w / ORIGAMI.WIDTH, h / ORIGAMI.HEIGHT)
                ends = [c[3] + c[5] for c in layout("origami", theme, w, h)
                        if c[0] == "image" and c[1]["file"] == "ground.png" and c[2] == 0 and c[4] == 1 and "%" in c[1]["height"]
                        and c[1]["width"] == "1"]
                self.assertEqual(len(ends), 1, f"{theme} {w}x{h}")
                self.assertLessEqual(ends[0], top, f"{theme} {w}x{h}: a dark line over the hills")

    def test_the_covers(self):
        """What stands on the ground's line and column, and a palette picture's own ground, is exactly the ground."""
        ground, sheet = (bytes.fromhex(c[1:]) for c in (ORIGAMI.GROUND, ORIGAMI.SHEET))
        for f in sorted(self.DIR.glob("*.png")):
            name = re.match(r"[a-z]+(-[a-z]+)?", f.name)[0]
            if name in ("name", "rows", "title", "tools", "firmware", "ground", "sheet"):
                w, h, n, rows = png(f)
                want = ground if name in ("name", "rows", "ground") else sheet
                self.assertEqual({bytes(r[:3]) for r in (rows if name != "title" else rows[-1:])}, {want}, f.name)
                self.assertEqual({bytes(r[-3:]) for r in rows}, {want}, f.name)
            elif name.startswith("keys") or f.name.startswith("fold") and "large" in f.name:
                self.assertEqual(max(r[3] for r in png(f)[3]), 0, f.name + ": the first column shows")

    def test_which_size(self):
        want = {(640, 480): (50, 50), (800, 600): (50, 50), (1024, 768): (75, 75), (1280, 800): (75, 75), (1366, 768): (75, 75),
                (1280, 1024): (100, 100), (1920, 1080): (100, 100), (2560, 1440): (133, 133), (3840, 2160): (200, 200),
                (600, 1024): (75, 50), (800, 1280): (100, 75), (1080, 1920): (133, 100), (1200, 1920): (133, 100),
                (1536, 2048): (200, 133), (2160, 3840): (200, 200), (1000, 1000): (100, 75)}
        for (w, h), scales in want.items():
            got = [self.shown(theme, w, h)[1][0].style for theme in ("theme.txt", "options-efi.txt")]
            self.assertEqual(got, [f"bar{scales[0]}_*.png", f"slim{scales[1]}_*.png"], f"{w}x{h}")

    def test_the_plain_list(self):
        sides = sum(size(self.DIR / f"{p}.png")[0] for p in ("list_w", "list_e", "line_w", "line_e"))
        self.assertGreaterEqual(512 - sides, 8 * max(len(t) for _, t in ORIGAMI.OPTION_ROWS + ORIGAMI.UEFI_ROWS))
        for w, h in few_for_origami():
            (_, m, x, y, cw, ch), = [c for c in layout("origami", "options.txt", w, h) if c[0] == "boot_menu"]
            at = f"{w}x{h}: "
            self.assertEqual((cw, m.props["scrollbar"]), (512, "true"), at)
            self.assertGreaterEqual(m.rows(ch), 11, at)
            self.assertTrue(x + cw <= w and y >= 30 and y + ch <= self.shown("options.txt", w, h)[0]["keys-other"][1], at)

    def test_the_words_are_readable(self):
        """The colours of the words against what they stand on: WCAG's contrast, 4.5 at least, in the pictures."""
        def light(c):
            v = [x / 255 / 12.92 if x <= 10 else ((x / 255 + .055) / 1.055) ** 2.4 for x in c]
            return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]
        ratio = lambda a, b: (max(a, b) + .05) / (min(a, b) + .05)
        for scale in ORIGAMI.SCALES:
            _, _, _, veil = png(self.DIR / f"bar{scale}_e.png")
            over = veil[len(veil) // 2][len(veil[0]) // 2 // 4 * 4:][:4]
            for name, ground in (("name", ORIGAMI.GROUND), ("rows", ORIGAMI.GROUND), ("tools", ORIGAMI.SHEET), ("firmware", ORIGAMI.SHEET)):
                w, h, _, rows = png(self.DIR / f"{name}{scale}.png")
                paper = bytes.fromhex(ground[1:])
                veiled = lambda c: [a + (b - a) * over[3] / 255 for a, b in zip(c, over)]
                # Right of the rounds, the lightest point of each line of points that has any word: strokes are whole there.
                at = 0 if name == "name" else (100 if name == "rows" else 58) * scale // 100
                best = [max(light(r[i:i + 3]) for i in range(at * 3, w * 3, 3)) for r in rows]
                lines = [b for b in best if ratio(b, light(paper)) > 1.2]
                self.assertGreater(sorted(ratio(b, light(paper)) for b in lines)[len(lines) // 4], 4.5, f"{name}{scale}")
                self.assertGreater(ratio(light(veiled((0xD8, 0xDC, 0xE5))), light(veiled(paper))), 4.5, f"{name}{scale} selected")


class Terminal(unittest.TestCase):
    def test_the_terminal_window_is_the_screen(self):
        # A border makes GRUB shrink the window at 640x480 (view.c, terminal_sanity_check).
        for design in DESIGNS:
            for theme in sorted(p.name for p in (THEMES / design).glob("*.txt") if p.name != "drawn-rows.txt"):
                text = (THEMES / design / theme).read_text()
                got = dict(re.findall(r'^terminal-(left|top|width|height|border): "(.*)"', text, re.M))
                self.assertEqual(got, {"left": "0", "top": "0", "width": "100%", "height": "100%", "border": "0"}, theme)


# --- The files ----------------------------------------------------------------------------------

class Files(unittest.TestCase):
    def copy(self, design):
        tmp = tempfile.mkdtemp(prefix="grub-theme-")
        self.addCleanup(shutil.rmtree, tmp)
        shutil.copytree(THEMES / design, Path(tmp) / design)
        return Path(tmp) / design

    def check(self, *dirs):
        r = subprocess.run([sys.executable, str(CHECK), *map(str, dirs)], capture_output=True, text=True)
        return r.returncode, r.stderr

    def test_every_design_passes(self):
        self.assertTrue(DESIGNS)
        self.assertEqual(self.check(*(THEMES / d for d in DESIGNS)), (0, ""))

    def test_missing_and_bad_files(self):
        def head(colour=6, depth=8, lace=0, more=()):
            ihdr = struct.pack(">IIBBBBB", 8, 32, depth, colour, 0, 0, lace)
            return b"\x89PNG\r\n\x1a\n" + b"".join(struct.pack(">I", len(d)) + k + d + struct.pack(">I", zlib.crc32(k + d))
                                               for k, d in ((b"IHDR", ihdr), *more))
        table = b"PLTE", b"\0\0\0\xff\xff\xff"
        c = self.copy("origami")                    # GRUB takes a palette of 8 bits; it misreads one of 4
        (c / "ground.png").write_bytes(head(colour=3, more=[table]))
        self.assertEqual(self.check(c), (0, ""))

        def sof(data, frm, to):
            self.assertIn(frm, data)
            return data.replace(frm, to, 1)
        for design in DESIGNS:
            d = THEMES / design
            picture = re.search(r'^desktop-image: "(.+)"', (d / "theme.txt").read_text(), re.M)[1]
            icons = [f"icons/{n}.png" for n in ("restore", "backup", "options") if (d / "icons").is_dir()]
            some = (icons or re.findall(r'"([a-z0-9]+\.png)"', (d / "theme.txt").read_text()))[-1]
            for gone in ("theme.txt", "options.txt", "terminal.jpg", picture, some, *icons):
                c = self.copy(design)
                (c / gone).unlink()
                code, err = self.check(THEMES / design, c)
                self.assertEqual(code, 1, gone)
                self.assertIn(gone, err)
            for style in re.findall(r'"([a-z0-9-]+)_\*\.png"', (d / "theme.txt").read_text()):
                c = self.copy(design)
                for p in c.glob(style + "_*.png"):
                    p.unlink()
                self.assertIn(f"{style}_*.png: no piece of it", self.check(c)[1])
            for name, data in ((some, head(colour=3)), (some, head(colour=0)), (some, head(colour=3, depth=4, more=[table])),
                               (some, head(colour=3, more=[table, (b"tRNS", b"\0")])), (some, head(depth=16)), (some, head(lace=1)), (some, b"GIF89a")):
                c = self.copy(design)
                (c / name).write_bytes(data)
                code, err = self.check(c)
                self.assertEqual((code, name in err), (1, True), err)
            for change in ((b"\xff\xc0", b"\xff\xc2"),):        # progressive: GRUB's jpeg.c refuses it
                c = self.copy(design)
                (c / "terminal.jpg").write_bytes(sof((c / "terminal.jpg").read_bytes(), *change))
                self.assertIn("terminal.jpg: frame type 0xc2", self.check(c)[1])

    def test_names_fonts_and_comments(self):
        for line, bad in (("+ image { file = gone.png }", "gone.png"), ("desktop-image: gone.jpg", "gone.jpg"),
                          ('+ label { font = "Lato 20" }', "the font 'Lato 20'"),
                          ('+ image { file = "../x/gone.png" }', "not a plain file name"),
                          ('# file = "gone.png"\n  # desktop-image: gone.png\n+ label { text = "see: gone.png" }', "")):
            c = self.copy(DESIGNS[0])
            with open(c / "theme.txt", "a", encoding="utf-8") as f:
                f.write(line + "\n")
            code, err = self.check(c)
            self.assertEqual(code, 1 if bad else 0, line + err)
            self.assertIn(bad, err)

    def rows(self, cfg, *dirs):
        with tempfile.NamedTemporaryFile("w", suffix=".cfg", encoding="utf-8", errors="surrogateescape") as f:
            f.write(cfg)
            f.flush()
            r = subprocess.run([sys.executable, str(CHECK), "--rows", f.name, *map(str, dirs)], capture_output=True, text=True)
        return r.returncode, r.stdout.split(), r.stderr.split()

    def test_the_menu_s_entries_are_found(self):
        rows = load("grub_check_theme", CHECK).menu_rows
        for cfg, first in (
                ("menuentry Memtest {\n}", ["Memtest"]), ("if true; then menuentry 'Memtest' {\n true\n}; fi", [None]),
                ("true; menuentry 'a b' { true; }; menuentry \"it's \\\"c\\\"\" {\n}", ["a b", 'it\'s "c"']),
                ("menuentry --class x --id 'y' \"Title\" --unrestricted {\n}", ["Title"]), ("menuentry\t'a'\"b\"c {\n}", ["abc"]),
                ('menuentry "$t" {\n}', [None]), ("menuentry '$t' {\n}", ["$t"]), ("menuentry ${t}x {\n}", [None]),
                ("menuentry \\\n  'next line' {\n}", ["next line"]),
                ("# menuentry 'x' {\necho 'menuentry x {' \"\nmenuentry y { \" # menuentry z {\necho menuentry submenu a#b", []),
                ("menuentry 'menuentry b {' {\n    menuentry inner {\n    }\n}", ["menuentry b {"]),
                ('if [ "$grub_platform" = "efi" ]; then\nmenuentry a {\n}\nelse menuentry b {\n}\nfi', ["a"]),
                ('if [ "$grub_platform" = "pc" ]; then\nmenuentry a {\n}\nelif [ x ]; then menuentry b {\n}\nfi', [None]),
                ('if [ "$grub_platform" = "efi" ]\nthen\nmenuentry a {\n}\nfi', ["a"]),
                ('if [ "$grub_platform" = "pc" ]; then if true; then menuentry a {\n}\nfi; fi\nmenuentry b {\n}', ["b"]),
                ("for i in 1 2; do menuentry $i {\n}\ndone", [None]), ("function f {\n    menuentry a {\n}\n}\nf", [None]),
                ("menuentry a {\n}\n}\nmenuentry b {\n}", [None]), ("if true; then menuentry a {\n}", [None])):
            self.assertEqual(rows(cfg, "efi")[0], first, cfg)
        self.assertEqual(rows("submenu s {\nmenuentry a {\n}\nsubmenu 't' {\nmenuentry deep {\n}\n}\n}\nmenuentry b {\n}", "efi"),
                         (["s", "b"], ["a", "t"]))

    def test_rows_that_are_pictures_fit_the_menu(self):
        """check-theme.py --rows, by which make-img.sh leaves out a theme file that shows other rows."""
        entry = lambda t: f'menuentry "{t}" --id x {{\n    if [ "$grub_platform" = "pc" ]; then set gfxpayload=text; else set gfxpayload=keep; fi\n}}\n'
        firmware = MENUS.UEFI_ROWS[0][1]
        cfg = "".join(entry(t) for _, t in MENUS.FIRST_ROWS[:2]) + f'submenu "{MENUS.FIRST_ROWS[2][1]}" --id other {{\n'
        cfg += "".join("    " + entry(t).replace("\n}", "\n    }") for _, t in MENUS.OPTION_ROWS)
        cfg += f'    if [ "$grub_platform" = "efi" ]; then\n        menuentry "{firmware}" {{\n        fwsetup\n        }}\n    fi\n'
        cfg += f"    if [ \"$grub_platform\" = \"efi\" ]; then\n    menuentry '{MENUS.UEFI_ROWS[1][1]}' {{\n    \texit 1\n    }}\n    fi\n}}\n"
        every = [THEMES / d for d in DESIGNS]
        self.assertEqual(self.rows(cfg, *every), (0, [], []))
        efi, pc = ([f"{d}/options-{k}.txt" for d in LAYOUTS] for k in ("efi", "pc"))
        both, first = [f for pair in zip(efi, pc) for f in pair], [f"{d}/theme.txt" for d in LAYOUTS]
        for old, new, out in (("ttyS0", "ttyS1", both), ("Boot from next volume", "Boot from the next volume", efi),
                              ('"Reboot"', '"Restart"', both), ('"$grub_platform" = "efi"', '-n "$x"', both)):
            self.assertIn(old, cfg)
            self.assertEqual(self.rows(cfg.replace(old, new), *every), (0, out, []), new)
        # Another entry, however it is written: in Other Options... the pictures are left out, on the first screen
        # the build stops.  A word in a title, a comment or an entry's body is no entry.
        end = cfg.rindex("}")
        for extra in ("menuentry Memtest {\n    true\n}\n", "if true; then menuentry 'Memtest' {\n    true\n}\nfi\n",
                      "true; menuentry 'Memtest' { true; }\n", 'menuentry "$name" {\n    true\n}\n'):
            self.assertEqual(self.rows(cfg[:end] + extra + cfg[end:], *every), (0, both, []), extra)
            self.assertEqual(self.rows(cfg + extra, *every), (3, [], first), extra)
        for none in ("# menuentry Memtest {\n", "echo 'menuentry Memtest {'\n", "set x=\"; menuentry Memtest {\"\n"):
            self.assertEqual(self.rows(cfg[:end] + none + cfg[end:] + none, *every), (0, [], []), none)
        self.assertEqual(self.rows(cfg.replace('"Back up this PC"', '"Copy this PC"'), *every), (3, [], first))
        # A title or a comment that isn't UTF-8 is no reason to stop; what is unreadable isn't "other rows".
        self.assertEqual(self.rows(cfg + "# caf\udce9\n", *every), (0, [], []))
        self.assertEqual(self.rows(cfg[:end] + "menuentry 'caf\udce9' {\n}\n" + cfg[end:], *every), (0, both, []))
        r = subprocess.run([sys.executable, str(CHECK), "--rows", "/nonexistent/grub.cfg", str(every[0])], capture_output=True)
        self.assertNotIn(r.returncode, (0, 3))

    def test_a_design_without_icons_names_its_rows(self):
        for design in LAYOUTS:
            self.without_rows(self.copy(design))

    def without_rows(self, c):
        for theme in ("theme.txt", "options-pc.txt"):
            text = (c / theme).read_text()
            (c / theme).write_text(re.sub(r"(?m)^# row: .*\n", "", text))
            code, err = self.check(c)
            self.assertEqual((code, f'{theme}: no "# row: TITLE" lines' in err), (1, True), err)
            (c / theme).write_text(text)
        (c / "drawn-rows.txt").unlink()
        self.assertIn("icons/restore.png", self.check(c)[1])
        (c / "drawn-rows.txt").write_text("")
        (c / "options-pc.txt").unlink()             # optional: options.txt takes its place
        self.assertEqual(self.check(c), (0, ""))

    def test_the_committed_pictures_are_the_drawn_ones(self):
        # An isolated interpreter without site-packages: what a machine without cairo has.
        r = subprocess.run([sys.executable, "-S", str(ART), "--check"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_the_menus_fit_the_pictures(self):
        for design, own in LAYOUTS.items():
            d = THEMES / design
            self.assertEqual({p.name for p in d.glob("*.txt")}, {*own.FILES, "drawn-rows.txt"})
            self.assertEqual((d / own.MARK[0]).read_text(), own.MARK[1])
            for theme in own.FILES:
                self.assertEqual((d / theme).read_text(), own.theme(d, theme), f"{design}/{theme}: make-grub-art.py {design} writes it")
        for design in MIDDLE:
            art = (STICK / "art" / (design.replace("-", "_") + ".py")).read_text()
            at = int(re.search(r"^ROWS_AT = (\d+)", art, re.M)[1])
            for theme in ("theme.txt", "options.txt"):
                self.assertEqual((THEMES / design / theme).read_text(), MENUS.with_blocks(THEMES / design, theme, at),
                                 f"{design}/{theme}: make-grub-art.py {design} writes it")

    def test_the_check_finds_a_change(self):
        tmp = Path(tempfile.mkdtemp(prefix="grub-art-"))
        self.addCleanup(shutil.rmtree, tmp)
        shutil.copytree(STICK / "art", tmp / "art", ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copytree(THEMES, tmp / "grub" / "themes")
        run = lambda: subprocess.run([sys.executable, "-S", str(tmp / "art" / ART.name), "--check"], capture_output=True, text=True)
        self.assertEqual(run().returncode, 0)
        d = tmp / "grub" / "themes" / "golden-river"
        (d / "terminal.jpg").write_bytes((d / "terminal.jpg").read_bytes()[:-1] + b"\0")
        (d / "icons" / "options.png").unlink()
        (d / "new.png").write_bytes(b"x")
        r = run()
        self.assertEqual(r.returncode, 1)
        for n in ("terminal.jpg", "icons/options.png", "new.png"):
            self.assertIn(n, r.stderr)

    def test_make_img_names_one_design(self):
        text = (STICK / "make-img.sh").read_text()
        (name,) = re.findall(r"^GRUB_DESIGN=(\S+)$", text, re.M)
        self.assertIn(name, DESIGNS)
        self.assertEqual([d for d in DESIGNS for ln in text.splitlines()
                          if d in ln and not ln.lstrip().startswith("#")], [name], "its name in one place only")


# --- What boot-test.py sees ---------------------------------------------------------------------

class FrameKind(unittest.TestCase):
    def kind(self, w, h, px):
        f = BT.frame_kind(w, h, px)
        return f["kind"], f["design"]

    def test_every_design_has_an_entry(self):
        # A design that leaves stick/grub/themes/ may stay in the list, for its older images.
        self.assertLessEqual(set(DESIGNS), {d["name"] for d in BT.GRUB_DESIGNS})

    def test_real_screendumps(self):
        for design in DESIGNS:
            frames = sorted(FRAMES.glob(design + "-*.png"))
            for what in ("first", "options", "countdown", "after-enter", "command-line", "edit"):
                self.assertTrue([f for f in frames if what in f.name], f"{design}: no {what} in {FRAMES}")
            seen = {}
            for f in frames:
                w, h, _, rows = png(f)
                self.assertEqual(self.kind(w, h, b"".join(rows)), ("grub", design), f.name)
                other = seen.setdefault((w, h, b"".join(rows)), f.name)
                self.assertEqual(other, f.name, "the same picture twice: one was taken too early or too late")

    def test_every_size(self):
        """A screen of any size with a design's colours at its points, and nothing else right."""
        for d in BT.GRUB_DESIGNS:
            for w, h in SIZES + UPRIGHT + ((1366, 768), (1680, 1050), (3440, 1440), (1280, 1024)):
                for key in ("menu", "text", "upright") if "upright" in d else ("menu", "text"):
                    px = bytearray(b"\x00\xff\x00" * (w * h))
                    scale = max(w / d["size"][0], h / d["size"][1])
                    n = 0
                    for x, y, c in d[key]:
                        sx, sy = ((int((x - d["size"][0] / 2) * scale + w / 2), int((y - d["size"][1] / 2) * scale + h / 2))
                                  if key == "menu" else (x * w // 1000, y * h // 1000))
                        if 0 <= sx < w and 0 <= sy < h:
                            n += 1
                            px[(sy * w + sx) * 3:(sy * w + sx) * 3 + 3] = bytes.fromhex(c)
                    if key == "menu" and "upright" in d and w < h:
                        continue            # an upright screen shows the other picture
                    self.assertGreaterEqual(n, BT.DESIGN_POINTS, f"{w}x{h}")
                    self.assertEqual(BT.grub_design(w, h, bytes(px)), d["name"], f"{key} {w}x{h}")

    def test_no_other_screen_is_a_design(self):
        w, h = 160, 100
        flat = lambda rgb: bytes(rgb) * (w * h)
        logo = lambda top: b"".join(bytes(BT.LOGO_RGB if top <= y < top + 14 and 60 <= x < 100 else BT.THEME_RGB)
                                    for y in range(h) for x in range(w))
        text = b"".join(b"\xc8\xc8\xc8" if y % 6 < 3 and x < 120 else b"\0\0\0" for y in range(h) for x in range(w))
        for px, want in ((logo(4), "grub"), (logo(36), "splash"), (flat((0, 0, 0)), "black"), (text, "text"),
                         (flat((0, 0, 170)), "other"), (flat((255, 255, 255)), "other"), (flat((0xF9, 0xB7, 0x65)), "other"),
                         (flat((80, 42, 32)), "other"), (flat((0xFB, 0xF2, 0xE5)), "other"), (flat((0x30, 0x3B, 0x4D)), "other"),
                         (flat((0x4A, 0x33, 0x28)), "other")):
            self.assertEqual(self.kind(w, h, px), (want, ""))

    def test_flat_screens_and_panels_are_no_design(self):
        """A flat screen of any colour near a design's points; and the splash, or a flat screen of the
        points' own middle colour, with a panel on it."""
        w, h = 160, 100
        flat = lambda rgb: bytes(rgb) * (w * h)

        def panel(base, on, x0, y0, x1, y1):
            px = bytearray(flat(base))
            for y in range(y0, y1):
                px[(y * w + x0) * 3:(y * w + x1) * 3] = bytes(on) * (x1 - x0)
            return bytes(px)
        for d in BT.GRUB_DESIGNS:
            for key in ("menu", "text", "upright"):
                points = [bytes.fromhex(c) for *_, c in d.get(key, [])]
                if points:
                    lo, hi = ([f(c[i] for c in points) for i in range(3)] for f in (min, max))
                    for n in range(33):
                        for off in ((0, 0, 0), (6, 0, 0), (0, 6, 0), (0, 0, 6), (-6, 0, 6)):
                            rgb = [min(255, max(0, a + (b - a) * n // 32 + o)) for a, b, o in zip(lo, hi, off)]
                            self.assertEqual(BT.grub_design(w, h, flat(rgb)), "", f"{d['name']}: {key}: flat {rgb}")
        for rgb in ("283040", "252F3F", "232F3E", "1F2937", "4C3028"):
            self.assertEqual(BT.grub_design(w, h, flat(bytes.fromhex(rgb))), "", rgb)
        splash, light = BT.THEME_RGB, (0x37, 0x41, 0x51)
        for on in (light, (0x30, 0x3B, 0x4D), (0x11, 0x18, 0x27), (0, 0, 0)):
            for at in ((0, 0, w, h // 4), (0, 3 * h // 4, w, h), (0, 0, w, h // 10), (0, 0, w // 2, h), (w // 2, 0, w, h), (20, 20, 140, 80)):
                self.assertEqual(BT.grub_design(w, h, panel(splash, on, *at)), "", f"the splash, {on} at {at}")
                self.assertEqual(BT.grub_design(w, h, panel(on, splash, *at)), "", f"{on}, the splash's colour at {at}")

    def test_the_entries_are_the_pictures(self):
        try:
            import cairo, numpy, PIL                                                # noqa: E401, F401
        except ImportError as e:
            self.skipTest(f"needs what make-grub-art.py draws with: {e}")
        r = subprocess.run([sys.executable, str(ART), "--probes", *DESIGNS], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        have = {d["name"]: d for d in BT.GRUB_DESIGNS}
        for d in eval("[" + r.stdout + "]"):
            self.assertEqual(d, have[d["name"]], "boot-test.py's GRUB_DESIGNS: print it again (make-grub-art.py --probes)")


if __name__ == "__main__":
    unittest.main()
