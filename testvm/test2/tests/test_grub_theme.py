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
SIZES = ((640, 480), (800, 600), (1024, 768), (1280, 800), (1920, 1080), (2560, 1440), (3840, 2160))


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[name] = mod
    spec.loader.exec_module(mod)
    return mod


BT = load("grub_theme_boot_test", STICK / "boot-test.py")
MENUS = load("grub_theme_menus", STICK / "art" / "grub_menus.py")


def png(path):
    """An 8-bit RGB or RGBA PNG: width, height, bytes a pixel, the rows."""
    data = Path(path).read_bytes()
    w, h, depth, colour, _, _, lace = struct.unpack(">IIBBBBB", data[16:29])
    assert (depth, lace) == (8, 0) and colour in (2, 6), path
    n, at, idat = (3 if colour == 2 else 4), 8, b""
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at:at + 8])
        idat += data[at + 8:at + 8 + size] if kind == b"IDAT" else b""
        at += 12 + size
    raw, rows, up = zlib.decompress(idat), [], bytearray(w * n)
    for y in range(h):
        kind, row = raw[y * (w * n + 1)], bytearray(raw[y * (w * n + 1) + 1:(y + 1) * (w * n + 1)])
        for i in range(w * n):
            a, b, c = (row[i - n] if i >= n else 0), up[i], (up[i - n] if i >= n else 0)
            pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
            row[i] = (row[i] + (0, a, b, (a + b) // 2, a if pa <= pb and pa <= pc else b if pb <= pc else c)[kind]) & 255
        rows.append(row)
        up = row
    return w, h, n, rows


# --- GRUB's layout ------------------------------------------------------------------------------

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
    return struct.unpack(">II", path.read_bytes()[16:24]) if path.is_file() else None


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
            mw, mh = what.least() if kind == "boot_menu" else (0, 0)
            pw, ph = (max(length(props.get(k, "0"), of), least) for k, of, least in (("width", cw, mw), ("height", ch, mh)))
            x, y = length(props.get("left", "0"), cw), length(props.get("top", "0"), ch)
            pw, ph = pw if pw > 0 else 32, ph if ph > 0 else 32
            x, y = max(0, cw - 32 if x >= cw else x), max(0, ch - 32 if y >= ch else y)
            pw, ph = min(pw, cw - x), min(ph, ch - y)
            if kind == "canvas":
                place(inner, cx + x, cy + y, pw, ph)
            else:
                out.append((kind, what, cx + x, cy + y, pw, ph))
    place(theme_of(design, theme), 0, 0, w, h)
    return out


def screens():
    for h in HEIGHTS:
        for w in {max(600, h * a // b) for a, b in SHAPES}:
            yield w, h
    yield from UPRIGHT
    for h in (480, 600, 627, 800, 805, 1024, 1200, 1270, 1440, 1920, 2560):
        for w in range(600, 2000):
            yield w, h
    yield 7680, 4320


def between(w, h):
    """Whether a menu's "to" is just passed: it still shows, but as on a smaller screen."""
    return any(hi and hi < x < MENUS.beyond(lo, hi)[1]
               for top, bottom, left, right, *_ in MENUS.SIZES for lo, hi, x in ((top, bottom, h), (left, right, w)))


class Layout(unittest.TestCase):
    def split(self, design, theme, w, h):
        """The menus on the screen as (rows' menus, key lines, the rest), those switched off left out
        once it is sure that they show nothing."""
        rows, keys, rest = [], [], []
        for c in layout(design, theme, w, h):
            kind, m, x, y, cw, ch = c
            if kind != "boot_menu":
                rest.append(c)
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
        for design in DESIGNS:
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
        for design in DESIGNS:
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
        for design in DESIGNS:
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

    def test_the_terminal_window_is_the_screen(self):
        # A border makes GRUB shrink the window at 640x480 (view.c, terminal_sanity_check).
        for design in DESIGNS:
            for theme in ("theme.txt", "options.txt"):
                text = (THEMES / design / theme).read_text()
                got = dict(re.findall(r'^terminal-(left|top|width|height|border): "(.*)"', text, re.M))
                self.assertEqual(got, {"left": "0", "top": "0", "width": "100%", "height": "100%", "border": "0"}, theme)

    def test_the_countdown(self):
        for design in DESIGNS:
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
        def head(colour=6, depth=8, lace=0):
            ihdr = struct.pack(">IIBBBBB", 8, 32, depth, colour, 0, 0, lace)
            return b"\x89PNG\r\n\x1a\n" + struct.pack(">I", 13) + b"IHDR" + ihdr + struct.pack(">I", zlib.crc32(b"IHDR" + ihdr))

        def sof(data, frm, to):
            self.assertIn(frm, data)
            return data.replace(frm, to, 1)
        for design in DESIGNS:
            d = THEMES / design
            picture = re.search(r'^desktop-image: "(.+)"', (d / "theme.txt").read_text(), re.M)[1]
            for gone in ("theme.txt", "options.txt", "terminal.jpg", picture, "icons/restore.png",
                         "icons/backup.png", "icons/options.png"):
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
            for name, data in (("icons/options.png", head(colour=3)), ("icons/options.png", head(depth=16)),
                               ("icons/options.png", head(lace=1)), ("icons/options.png", b"GIF89a")):
                c = self.copy(design)
                (c / name).write_bytes(data)
                code, err = self.check(c)
                self.assertEqual((code, name in err), (1, True), err)
            for change in ((b"\xff\xc0", b"\xff\xc2"),):        # progressive: GRUB's jpeg.c refuses it
                c = self.copy(design)
                (c / picture).write_bytes(sof((c / picture).read_bytes(), *change))
                self.assertIn(f"{picture}: frame type 0xc2", self.check(c)[1])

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

    def test_the_committed_pictures_are_the_drawn_ones(self):
        # An isolated interpreter without site-packages: what a machine without cairo has.
        r = subprocess.run([sys.executable, "-S", str(ART), "--check"], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_the_menus_fit_the_pictures(self):
        for design in DESIGNS:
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
        d = tmp / "grub" / "themes" / DESIGNS[0]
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
            for f in frames:
                w, h, _, rows = png(f)
                self.assertEqual(self.kind(w, h, b"".join(rows)), ("grub", design), f.name)

    def test_every_size(self):
        """A screen of any size with a design's colours at its points, and nothing else right."""
        for d in BT.GRUB_DESIGNS:
            for w, h in SIZES + UPRIGHT + ((1366, 768), (1680, 1050), (3440, 1440), (1280, 1024)):
                for key in ("menu", "text"):
                    px = bytearray(b"\x00\xff\x00" * (w * h))
                    scale = max(w / d["size"][0], h / d["size"][1])
                    n = 0
                    for x, y, c in d[key]:
                        sx, sy = ((int((x - d["size"][0] / 2) * scale + w / 2), int((y - d["size"][1] / 2) * scale + h / 2))
                                  if key == "menu" else (x * w // 1000, y * h // 1000))
                        if 0 <= sx < w and 0 <= sy < h:
                            n += 1
                            px[(sy * w + sx) * 3:(sy * w + sx) * 3 + 3] = bytes.fromhex(c)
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
                         (flat((80, 42, 32)), "other")):
            self.assertEqual(self.kind(w, h, px), (want, ""))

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
