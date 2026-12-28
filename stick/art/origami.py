"""The GRUB design "Origami" (docs/design/plymouth.md, "GRUB theme"): an otter of folded paper walks
between paper hills, the menu above it.  make-grub-art.py runs outputs(); origami_layout.py says
where everything stands and writes the theme files.

The files, in stick/grub/themes/origami/ (sizes in design pixels: a 1080-pixel-high screen):
  first.png            the desktop picture of the first screen: the otter, the hills, and for taller screens
                       stars above and water below.  1920x3414 (9:16), of which a 16:9 screen shows the middle
  options.png          the same for Other Options, the otter further to the left, beside the sheet
  terminal.jpg         the same land with the light out: behind GRUB's text (after Enter, "c" and "e"),
                       stretched to the screen.  No otter in it: nothing looks out of the dark
  fold-{left,right}-{small,large}.png  the folded corners above, stretched a little
  and at each of S per cent (origami_layout.py's SCALES), drawn for that size, never scaled:
  nameS.png, rowsS.png     the name and the greeting; the first screen's rows
  barS_e.png           the selection, over the rows
  titleS.png, toolsS.png, firmwareS.png, slimS_e.png  the same for Other Options: its title, its first 9 rows,
                       the 2 that only UEFI has, the selection
  keysS.png, keys-otherS.png  the key line of the first screen and of Other Options
  and stretched:
  ground.png, sheet.png  one point of plain ground, and of Other Options' sheet; sheet-shade.png its shadow
  list_*.png, line_*.png, scroll_c.png, thumb_c.png  options.txt's plain list
  count_{w,c,e}.png    the countdown's tab
"""

import math
import os

import numpy as np
from PIL import Image

import origami_layout as at
from grub_menus import FIRST_ROWS, OPTION_ROWS, UEFI_ROWS
from grub_pieces import LATO, QUICKSAND, box_files, card, directory, encode, encode_indexed, icon, keycap, strip
from hello import SUBTITLES, drawn
from painter import SS, Group, Lin, T, ell, opaque, poly, rgb, rr, straight

GROUND = at.GROUND
YELLOW, PURPLE, PINK, GREY = "#FFC22E", "#7A4BD8", "#E23C9B", "#667085"
WHITE, SOFT, QUIET, GREETING, INK = "#FFFFFF", "#D8DCE5", "#AEB4C2", "#FFD36B", "#2B2417"
VEIL = "#D5E0FF"                        # the selection over the rows
FUR, DARK, BELLY, MUZZLE = "#9C5A32", "#6B3A20", "#F6DDB4", "#FFF1D6"
SHADE = "#0B0B12"


# --- Folded paper ----------------------------------------------------------------------------

LIGHT = np.array([-.52, -.66, .54]) / math.sqrt(.52 ** 2 + .66 ** 2 + .54 ** 2)


def hexa(c):
    return "#%02X%02X%02X" % tuple(int(round(255 * float(min(1, max(0, v))))) for v in c)


def mix(a, b, t):
    return hexa(rgb(a) * (1 - t) + rgb(b) * t)


def shade(col, n, amb, dif):
    """The paper COL where its face looks to N.  Yellow turns to amber in the shade, cream stays warm."""
    lit = max(0., float(np.dot(n, LIGHT)))
    c, d = rgb(col), 1 - lit
    if c[0] > .9 and c[2] > .5:
        c = c * (.82 + .23 * lit) * np.array([1, 1 - .05 * d, 1 - .13 * d])
        k = .82 + .23 * lit
    elif c[0] > .9 and c[1] > .6:
        k = amb + .10 + dif * .62 * lit
        c = c * k * np.array([1.05, 1 - .17 * d, 1 - .45 * d])
    else:
        k = min(amb + dif * lit, 1.12)
        c = c * k * (1 - .06 * d) + np.array([.05, .02, .09]) * d * .6
    return hexa(np.clip(c + max(0, k - 1) * .22, 0, 1))


def facet(g, a, b, c, col, amb=.60, dif=.62, crease=.13):
    """One flat face of folded paper with its corners (x, y, z), z towards us."""
    A, B, C = (np.array(p, float) for p in (a, b, c))
    n = np.cross(B - A, C - A)
    size = np.linalg.norm(n)
    if size < 1e-6:
        return
    n = n / size if n[2] >= 0 else -n / size
    p, k = poly(A[:2], B[:2], C[:2]), shade(col, n, amb, dif)
    g.stroke(p, k, 1.1)                 # no gap between two faces
    g.fill(p, k)
    if crease:
        g.stroke(p, "#FFFFFF", .7, crease)


def fan(g, middle, rim, col, close=True, **k):
    """Faces from MIDDLE to the points RIM."""
    for a, b in zip(rim, rim[1:] + rim[:1] * close):
        facet(g, middle, a, b, col(a, b) if callable(col) else col, **k)


# --- The otter -------------------------------------------------------------------------------

def leg(g, knee, ankle, toe, width, z, col, amb=.60):
    """A short leg and its folded webbed foot; the hip is the first of KNEE's two points."""
    (hx, hy), (kx, ky) = knee
    (ax, ay), (tx, ty), (w1, w2, w3) = ankle, toe, width
    a, b, m = (hx - w1, hy, 8), (hx + w1, hy, 8), (hx, hy + 4, z)
    c, d, mk = (kx - w2, ky, 10), (kx + w2, ky, 10), (kx - 2, ky, z * .9)
    e, f, ma = (ax - w3, ay, 8), (ax + w3, ay, 8), (ax - 1, ay, z * .6)
    for t in ((a, c, m), (m, c, mk), (m, mk, b), (b, mk, d), (c, e, mk), (mk, e, ma), (mk, ma, d), (d, ma, f)):
        facet(g, *t, col, amb=amb)
    top = (ax - w3 * .4, ay - 2, 34)
    pts = [(tx + 7, ty - 15, 8), (tx, ty - 6, 16), (tx + 9, ty - 3, 6), (tx + 7, ty + 4, 18), (tx + 21, ty + 5, 6),
           (tx + 27, ty + 11, 18), (tx + 44, ty + 7, 6), (ax + w3 + 4, ty + 3, 10)]
    for i, (p, q) in enumerate(zip(pts, pts[1:])):
        facet(g, top, p, q, DARK if i % 2 else col, amb=amb - .04)
    facet(g, top, pts[-1], (ax + w3, ay, 8), col, amb=amb - .05)


def body(g):
    """The skin over cross-sections (x and y at the top, at the bottom, depth), nose to tail."""
    ribs = [(-262, -292, -372, -214, 40), (-196, -268, -352, -128, 74), (-128, -256, -268, -78, 96), (-44, -272, -164, -62, 112),
            (54, -292, -40, -66, 118), (150, -284, 82, -74, 116), (236, -238, 196, -66, 104), (306, -176, 278, -48, 78),
            (372, -118, 352, -26, 54), (450, -72, 436, -10, 36), (536, -38, 526, -2, 20), (640, -20, 640, -14, 2)]
    levels = [0, .20, .42, .64, .84, 1]
    rng, n, rows = np.random.default_rng(5), len(ribs), []
    for r, v in enumerate(levels):      # every second row stands half a rib further on: diamonds
        row = []
        for i in range(n):
            u = i + (.5 if r % 2 and i < n - 1 else 0)
            j = min(int(u), n - 2)
            s = [a * (1 - u + j) + b * (u - j) for a, b in zip(ribs[j], ribs[j + 1])]
            loose = 0 < r < len(levels) - 1 and 0 < i < n - 1
            jx, jy, jz = rng.uniform(-6, 6, 3) if loose else (0, 0, 0)
            row.append((s[0] + (s[2] - s[0]) * v + jx, s[1] + (s[3] - s[1]) * v + jy,
                        s[4] * math.sqrt(max(0, 1 - (2 * v - 1) ** 2)) + jz * .9))
        rows.append(row)
    for r, (a, b) in enumerate(zip(rows, rows[1:])):
        for i in range(n - 1):
            col = BELLY if r >= 3 and i <= 1 or r >= 4 and i <= 3 else "#8A4C28" if r == 0 else FUR
            for t in (((a[i], b[i], a[i + 1]), (a[i + 1], b[i], b[i + 1])) if r % 2 == 0
                      else ((a[i], b[i], b[i + 1]), (a[i], b[i + 1], a[i + 1]))):
                facet(g, *t, col, amb=.56, dif=.70)


# The right half of the face, seen from the front; about 280 wide in all.
FACE = {"A": (0, -100, 14), "B": (60, -95, 6), "C": (108, -64, -8), "D": (134, -14, -16), "E": (138, 40, -14), "F": (108, 86, -8),
        "G": (54, 110, 0), "H": (0, 116, 8), "a": (0, -62, 46), "b": (0, -26, 62), "n": (35, -2, 74), "e1": (32, -38, 50),
        "e2": (64, -50, 34), "e3": (100, -20, 14), "e4": (64, 6, 42), "e5": (38, -8, 60), "c": (98, 34, 34), "m1": (72, 30, 62),
        "m2": (50, 74, 58), "m3": (0, 84, 56), "m0": (0, 40, 92), "q": (36, 46, 88), "o": (0, 0, 80)}
MASK = ("A B a", "B e2 a", "a e2 e1", "a e1 b", "B C e2", "C e3 e2", "C D e3", "e1 e2 e3", "e1 e3 e4", "e1 e4 e5", "b e1 e5", "b e5 n")
CHEEK = ("D c e3", "e3 c e4", "D E c", "E F c", "F m2 c", "c m1 e4", "e4 m1 e5", "e5 m1 n", "c m2 m1", "F G m2", "G H m2", "H m3 m2")
SNOUT = ("b n o", "n m1 q", "m1 m2 q", "n q m0", "q m2 m0", "m2 m3 m0")


def head(g):
    for s in (1, -1):                   # ears: one small fold each, low on the side
        e = g.sub((-190, -140, 190, 140))
        out = [(s * x, y, z) for x, y, z in ((108, -56, 0), (124, -64, 10), (142, -57, 14), (149, -40, 10), (140, -24, 4), (124, -20, 0))]
        for i in range(1, 5):
            facet(e, out[0], out[i], out[i + 1], FUR if i < 3 else "#8A4C28")
        inner = [(s * x, y, z) for x, y, z in ((120, -50, 0), (132, -52, 4), (139, -41, 2), (133, -31, 0))]
        facet(e, *inner[:3], DARK, crease=0)
        facet(e, inner[0], *inner[2:], "#55301D", crease=0)
        g.put(e)
    h = g.sub((-190, -140, 190, 160))
    for s in (1, -1):
        for names, col in ((MASK, FUR), (CHEEK, BELLY), (SNOUT, MUZZLE)):
            for t in names:
                tone = FUR if t == "b n o" else mix(BELLY, "#F08A6A", .26) if t in ("c m2 m1", "e3 c e4") else col
                facet(h, *((s * FACE[k][0], *FACE[k][1:]) for k in t.split()), tone)
    nose = [(-37, 0, 74), (-15, -9, 84), (0, -4, 92), (15, -9, 84), (37, 0, 74), (22, 24, 78), (0, 36, 80), (-22, 24, 78)]
    n = h.sub((-60, -30, 60, 60))
    fan(n, (0, 10, 104), nose, "#3A2430", amb=.55, dif=.9)
    n.fill(poly((-20, -3), (-3, 1), (-12, 6), (-24, 3)), "#FFFFFF", .42)
    h.shadow(n, "#4A2210", .45, 4, 1, 4)
    h.put(n)
    h.fill(poly((-2.4, 34), (2.4, 34), (2, 58), (-2, 58)), "#4A2314")
    for s in (1, -1):                   # the smile: two folds
        h.fill(poly((0, 55), (s * 19, 63.5), (s * 40, 60), (s * 55, 49), (s * 65, 34), (s * 59, 52), (s * 43, 66), (s * 19, 70), (0, 61)), "#4A2314")
    for s in (1, -1):                   # the eyes: cut stones, both lit from the left
        with h.at(s * 63, -20):
            ring = [(21 * math.cos(math.radians(22.5 + 45 * i)), 22 * math.sin(math.radians(22.5 + 45 * i))) for i in range(8)]
            h.fill(poly(*((x * 1.22, y * 1.2) for x, y in ring)), "#5A2E18", .8)
            for i, k in enumerate((.06, .24, .34, .16, .03, 0, 0, .02)):
                p, col = poly((0, 0), ring[i], ring[(i + 1) % 8]), mix("#1C1016", FUR, k)
                h.stroke(p, col, .8)
                h.fill(p, col)
            h.fill(poly((-14, -8), (-6, -16), (2, -8), (-6, 0)), "#FFFFFF")
            h.fill(poly((6, 8), (11, 5), (12, 11)), "#FFFFFF", .75)
    g.shadow(h, "#120B10", .50, 11, 6, 13)
    g.put(h)
    for s in (1, -1):
        for x, y, ex, ey in ((74, 34, 186, 14), (76, 44, 194, 46), (70, 54, 182, 80)):
            g.fill(poly((s * x, y - 1.7), (s * ex, ey), (s * x, y + 1.7)), "#FFF6E4", .95)


def otter(g):
    """On four short legs, its body towards the right, its face to us.  The ground is y = 0, x is -470 to 640."""
    box = (-520, -420, 680, 60)
    g.fill(poly((-330, 4), (240, -10), (640, -2), (400, 22), (-300, 26)), SHADE, .5, bl=13)
    g.fill(poly((-300, 0), (250, -4), (400, 6), (-250, 12)), SHADE, .45, bl=5)
    far = g.sub(box)
    leg(far, ((-120, -96), (-116, -60)), (-118, -22), (-196, -8), (38, 27, 20), 40, DARK, amb=.42)
    leg(far, ((262, -110), (276, -62)), (270, -24), (196, -8), (44, 28, 20), 40, DARK, amb=.42)
    g.put(far)
    b = g.sub(box)
    body(b)
    g.shadow(b, SHADE, .4, 8, 0, 8)
    g.put(b)
    near = g.sub(box)
    fan(near, (208, -128, 128), [(150, -196, 60), (120, -110, 70), (152, -58, 60), (222, -46, 60), (282, -132, 60), (232, -204, 60)], FUR)
    leg(near, ((188, -62), (186, -40)), (184, -20), (98, 6), (36, 27, 21), 40, FUR)
    fan(near, (-196, -128, 122), [(-246, -190, 60), (-262, -104, 60), (-232, -56, 50), (-168, -52, 50), (-140, -112, 60), (-168, -198, 60)], FUR)
    leg(near, ((-200, -62), (-202, -40)), (-206, -20), (-290, 6), (33, 25, 20), 40, FUR)
    g.shadow(near, SHADE, .42, 7, 2, 6)
    g.put(near)
    with g.at(-318, -268, 1.12, r=-4):
        head(g)


# --- The land --------------------------------------------------------------------------------

def hill(g, apex, left, right, foot, col, creases, z=120, drop=.55):
    """A folded pyramid: its top, its sides and the height of its foot, and where the front creases
    (x, depth) meet the ground."""
    h = g.sub((min(left, apex[0]) - 60, apex[1] - 60, max(right, apex[0]) + 60, foot + 80))
    pts = [(left, foot, 0), *((x, foot, d) for x, d in creases), (right, foot, 0)]
    top = (*apex, z)
    for p, q in zip(pts, pts[1:]):
        m = tuple((a + b) / 2 * .62 + t * .38 + e for a, b, t, e in zip(p, q, top, (0, 0, 18 if p[0] < apex[0] else -14)))
        for t in ((top, p, m), (top, m, q), (p, q, m)):
            facet(h, *t, col, amb=.54, dif=.66)
    g.shadow(h, "#08080C", drop, 12, 7, 9)
    g.put(h)


# Below the ground of a 16:9 screen, where taller ones look: water, a pleated sheet for each wave.
WAVES = ((1124, 150, "#3B4B72"), (1196, 200, "#35446A"), (1290, 262, "#303E62"), (1412, 340, "#2B385A"), (1572, 440, "#273252"),
         (1784, 560, "#232D4A"), (2050, 700, "#202842"))


def wave(g, y, step, col, low, shift):
    """A sheet of pleats, STEP wide, from the height Y down to LOW."""
    w = g.sub((0, y - .3 * step, at.WIDTH, low + 10))
    x, up = -step * shift, step * .13
    while x < at.WIDTH:
        for a, b, tone in ((x, x + step / 2, 1.07), (x + step / 2, x + step, .92)):
            ya, yb = (y, y - up) if a == x else (y - up, y)
            c = hexa(rgb(col) * tone)
            p = poly((a, ya), (b, yb), (b, low + 10), (a, low + 10))
            w.stroke(p, c, 1.1)
            w.fill(p, c)
            w.fill(poly((a, ya), (b, yb), (b, yb + 2.4), (a, ya + 2.4)), "#FFFFFF", .20 if a == x else .10)
        x += step
    g.shadow(w, "#08080C", .40, 5, 0, -4)
    g.put(w)


def boat(g):
    """The paper boat every child folds."""
    b = g.sub((-160, -150, 160, 60))
    for t, col in ((((0, -122, 40), (-58, -14, 0), (0, -14, 70)), YELLOW), (((0, -122, 40), (0, -14, 70), (58, -14, 0)), YELLOW),
                   (((-140, -44, 0), (-84, 36, 20), (0, -16, 60)), YELLOW), (((-84, 36, 20), (84, 36, 20), (0, -16, 60)), YELLOW),
                   (((140, -44, 0), (0, -16, 60), (84, 36, 20)), YELLOW)):
        facet(b, *t, col, amb=.54, dif=.66)
    g.shadow(b, "#08080C", .45, 12, 4, 10)
    g.put(b)


def star(g, x, y, size, col, turn):
    """A folded star with four points."""
    rim = []
    for i in range(8):
        a, r = math.radians(45 * i + turn), size * (1 if i % 2 == 0 else .42)
        rim.append((x + r * math.cos(a), y + r * math.sin(a), 0))
    s = g.sub((x - 2 * size, y - 2 * size, x + 2 * size, y + 2 * size))
    fan(s, (x, y, size * .6), rim, col, amb=.54, dif=.66, crease=0)
    g.put(s)


def picture(dx=0, walks=True):
    """The whole desktop picture; the otter DX further to the right, or away."""
    g = Group((0, at.TOP, at.WIDTH, at.TOP + at.HEIGHT))
    g.fill(rr(0, at.TOP, at.WIDTH, at.HEIGHT, 0), GROUND)
    for x, y, size, col, turn in ((150, -150, 22, YELLOW, 8), (1790, -250, 28, PURPLE, -6), (120, -420, 30, PINK, -10), (1760, -560, 20, YELLOW, 12),
                                  (190, -640, 19, PURPLE, 4), (1800, -740, 28, PINK, 9), (140, -780, 25, YELLOW, -7)):
        star(g, x, y, size, col, turn)
    hill(g, (166, 588), -190, 470, 1170, PURPLE, ((60, 90), (240, 130)))
    hill(g, (1870, 540), 1480, 2240, 1170, PINK, ((1740, 120), (1980, 90)))
    hill(g, (330, 700), 60, 602, 1170, PINK, ((262, 110), (432, 90)))
    hill(g, (1600, 670), 1330, 1900, 1170, PURPLE, ((1530, 120), (1700, 90)))
    hill(g, (120, 806), -150, 400, 1170, YELLOW, ((60, 110), (236, 100)))
    hill(g, (1800, 796), 1550, 2085, 1170, YELLOW, ((1735, 120), (1900, 90)))
    if walks:
        with g.at(930 + dx, 984, .92):
            otter(g)
    lows = [y for y, *_ in WAVES[1:]] + [at.TOP + at.HEIGHT]
    for i, ((y, step, col), low) in enumerate(zip(WAVES, lows)):
        wave(g, y, step, col, low, (.3, .75, .1, .55, .85, .25, .6)[i])
        if i == 4:                      # above the key line of a 3:4 screen, out of sight on a square one
            with g.at(1740, 1600, .8, r=-3):
                boat(g)
    return g


def night():
    """The 16:9 part of the land with the light out, 640x360, all in the tint of the screen after it (plymouth's
    #1F2937) and dark enough for GRUB's grey text everywhere: large folds, the hills just seen.
    Folds have no true shape, so GRUB can stretch them to an upright screen."""
    a = picture(walks=False).a[-at.TOP * SS:(1080 - at.TOP) * SS]
    light = np.array([.299, .587, .114], np.float32)
    tone = Group((0, 0, 1920, 1080))
    rng, nx, ny = np.random.default_rng(11), 6, 4

    def off(i, n, by):                  # an inner fold is moved, an outer one is over the edge
        return rng.uniform(-by, by) if 0 < i < n else -20 if i == 0 else 20
    spots = [[(1920 * i / nx + off(i, nx, 90), 1080 * j / ny + off(j, ny, 70), rng.uniform(0, 95)) for i in range(nx + 1)] for j in range(ny + 1)]
    for r, s in zip(spots, spots[1:]):
        for i in range(nx):
            q = r[i], r[i + 1], s[i + 1], s[i]
            for t in ((q[0], q[1], q[2]), (q[0], q[2], q[3])) if (i + len(r)) % 2 else ((q[0], q[1], q[3]), (q[1], q[2], q[3])):
                facet(tone, *t, "#808080", amb=.55, dif=.8, crease=0)
    ground = tone.a[..., :3] @ light
    ground = .152 + .46 * (ground - ground.mean())
    hills = a[..., :3] @ light
    there = np.clip(np.abs(a[..., :3] - rgb(GROUND)).max(-1) * 12 - .5, 0, 1)
    y = np.clip(ground * (1 - there) + (.115 + .20 * hills) * there, .085, .232)
    tint = rgb("#1F2937") - rgb("#1F2937") @ light
    ch = [np.asarray(Image.fromarray((tint[i] + y).astype(np.float32)).resize((640, 360), Image.BOX)) for i in range(3)]
    return opaque(np.stack(ch, -1))


def corner(side, name):
    """A folded corner of the paper above, with its shadow."""
    w, h = at.FOLD_SIZES[name]
    g = Group((0, 0, w, h))
    k, m = w / 270, (lambda x: x) if side == "left" else (lambda x: w - x)
    h /= k
    a, b, c, d = (m(-10 * k), -10 * k, 0), (m(246 * k), -10 * k, 0), (m(-10 * k), .9 * h * k, 0), (m(88 * k), .4 * h * k, 80 * k)
    q = g.sub((-20, -20, w + 20, h * k))
    for t in ((a, b, d), (b, c, d), (a, d, c)):
        facet(q, *t, PURPLE if side == "left" else YELLOW, amb=.54, dif=.66)
    g.shadow(q, "#08080C", .5, 7 * k, 0, 4 * k)
    g.put(q)
    a = straight(g.small(), "#08080C")
    if (side, name) == ("left", "large"):
        a[:, 0, 3] = 0                  # off, it is this column, and longer than the small fold
    return a


# --- The menu's pieces -----------------------------------------------------------------------

COLOURS = {"restore": YELLOW, "backup": PURPLE, "options": PINK, "menu": PINK, "look": PINK, "reboot": GREY, "chip": GREY, "next": GREY}


def disc(g, x, y, r, kind):
    """A round of paper, folded once, with its icon."""
    with g.at(x, y, r / 32):
        g.fill(ell(0, 3, 32), "#050508", .4, bl=4)
        g.fill(ell(0, 0, 32), COLOURS[kind])
        half = g.sub((-33, -33, 33, 33))
        half.fill(ell(0, 0, 32), COLOURS[kind])
        half.fill(poly((-40, 40), (40, -40), (40, 40)), "#000000", .10, atop=True)
        g.put(half)
        icon(g, kind, INK if kind == "restore" else WHITE, 3.6)


def words(what, scale, paper, draw):
    """A picture with words on plain PAPER, for one byte a point."""
    x, y, w, h = at.PLACES[what]

    def on_paper(g):
        g.fill(rr(x - 9, y - 9, w + 18, h + 18, 0), paper)
        draw(g)
    return encode_indexed(drawn(at.PLACES[what], scale, on_paper)[..., :3], 64, paper)


def name(g):
    g.text(0, 64, "BackOtter", QUICKSAND % "Bold", 84, WHITE, "m", track=-10)
    g.text(0, 114, "One step at a time.", QUICKSAND % "Medium", 31, GREETING, "m")


def rows(g, small):
    for i, (kind, title) in enumerate(FIRST_ROWS):
        y = at.ROWS_Y + i * at.STEP + at.ROW / 2
        disc(g, 68 - at.ROW_W / 2, y, 32, kind)
        g.text(-154, y - (3 if small else 1), title, QUICKSAND % "Bold", 40 if small else 37, WHITE)
        g.text(-153, y + (29 if small else 28), SUBTITLES[kind], LATO % "Medium", 25 if small else 22, SOFT)


def option_rows(g, small, entries, first):
    x0 = 76 - at.SHEET_W / 2
    for i, (kind, title) in enumerate(entries):
        y = at.OPTIONS_Y + (first + i) * at.SLIM_STEP + at.SLIM / 2
        disc(g, x0 - 33, y, 16.5, kind)
        main, _, more = title.partition(" (")
        x = x0 + g.text(x0, y + 8.5, main, QUICKSAND % "Bold", 25, WHITE)
        if more:
            x += 12 + g.text(x + 12, y + 8, more.removesuffix(")"), LATO % "Medium", 20, SOFT)
        assert x < at.SHEET_W / 2 - 24, f"{title}: too long for its row, {x:.0f}"


def title(g):
    """The title, and the yellow fold that holds the sheet's corner."""
    x = -at.SHEET_W / 2
    for t in (((x, 0, 0), (x + 46, 0, 0), (x + 17, 17, 14)), ((x + 46, 0, 0), (x, 46, 0), (x + 17, 17, 14)), ((x, 46, 0), (x, 0, 0), (x + 17, 17, 14))):
        facet(g, *t, YELLOW, amb=.54, dif=.66)
    g.text(x + 56, 57, "Other Options", QUICKSAND % "Bold", 40, WHITE, track=-6)


def selection(place, scale, fold, spine, hole=None):
    """The selected row's sheet, which lies over the words: nearly white, a little opaque, so that white stays white and
    the ground gets lighter; a yellow spine, a yellow corner folded up, and the shadow around."""
    w, h = place
    m = at.GLOW

    def draw(g):
        p = poly((m, m), (w - m, m), (w - m, h - m - fold), (w - m - fold, h - m), (m, h - m))

        def cut(path):
            c = g.cov(path)
            g.a[c[1]] *= (1 - c[0])[..., None]
        g.fill(p.t(T(0, 5)), "#050508", .50, bl=5.5)
        cut(p)
        g.fill(p, Lin(m, m, w * .5, h * 1.6, (0, VEIL, .19), (1, VEIL, .14)))
        g.fill(poly((m, m), (w - m, m), (w - m, m + 1.6), (m, m + 1.6)), WHITE, .22)
        if hole:                        # a row's coloured round stays as it is
            cut(ell(*hole))
        g.fill(poly((m, m), (m + spine, m), (m + spine, h - m), (m, h - m)), YELLOW)
        x, y = w - m - fold, h - m - fold
        g.fill(poly((x + fold, y), (x - 3, y - 3), (x, y + fold)), SHADE, .35, bl=2.5, atop=True)
        g.fill(poly((x + fold, y), (x, y), (x, y + fold)), Lin(x, y, x + fold, y + fold, (0, "#FFD666"), (1, "#E5A81C")))
    return drawn((0, 0, w, h), scale, draw, "#050508")


def keys(scale, back):
    """The key line on a strip of darker paper, which can lie on hills and water."""
    cap, h = ("#3B3F4B", "#858B9B"), at.KEYS_H

    def line(g, x):
        y = h / 2 - 3
        for w, label, text in ((36, "up", ""), (36, "down", "Choose"), (72, "Enter", "Start"), *(((52, "Esc", "Back"),) if back else ())):
            keycap(g, x + w / 2, y, w, label, *cap, WHITE)
            x += w + (6 if not text else 13 + g.text(x + w + 13, y + 7, text, LATO % "Semibold", 21, SOFT) + 30)
        if not back:
            x += g.text(x + 6, y + 7, "e: edit   c: command line", LATO % "Medium", 18, QUIET) + 36
        return x - 30
    wide = math.ceil(line(Group((0, 0, 900, h)), 0)) + 2 * 30

    def draw(g):
        p = poly((6, 2), (wide - 6, 2), (wide - 6, h - 22), (wide - 20, h - 8), (6, h - 8))
        g.fill(p.t(T(0, 3)), "#050508", .5, bl=2.2)
        g.fill(p, "#23262F")
        g.fill(poly((wide - 6, h - 22), (wide - 20, h - 22), (wide - 20, h - 8)), YELLOW)
        line(g, 28)
    a = drawn((0, 0, wide, h), scale, draw, "#050508")
    a[:, 0, 3] = 0                      # a size that is off shows this column
    return a


def tab():
    """The countdown's tab: its two ends, cut askew, and a middle."""
    g = Group((0, 0, 100, 26))
    g.fill(poly((0, -2), (100, -2), (89, 25), (11, 25)), YELLOW)
    a = straight(g.small(), YELLOW)
    return {"w": a[:, :16], "c": a[:, 46:54], "e": a[:, -16:]}


def pieces():
    """{file: bytes} of the menu, each size drawn for itself."""
    out = {}
    for s in at.SCALES:
        small = s <= 50
        for what, paper, draw in (("name", GROUND, name), ("rows", GROUND, lambda g: rows(g, small)), ("title", at.SHEET, title),
                                  ("tools", at.SHEET, lambda g: option_rows(g, small, OPTION_ROWS, 0)),
                                  ("firmware", at.SHEET, lambda g: option_rows(g, small, UEFI_ROWS, len(OPTION_ROWS)))):
            out[f"{what}{s}.png"] = words(what, s, paper, draw)
        out[f"bar{s}_e.png"] = encode(selection(at.BAR, s, 24 if small else 30, 9, (at.GLOW + 68, at.BAR[1] / 2, 32)))
        out[f"slim{s}_e.png"] = encode(selection(at.SLIM_BAR, s, 18, 6, (at.GLOW + 29, at.SLIM_BAR[1] / 2, 16.5)))
    for *_, s in at.KEYS:
        out[f"keys{s}.png"], out[f"keys-other{s}.png"] = encode(keys(s, False)), encode(keys(s, True))
    return out


def shadow():
    """The sheet's shadow, drawn small; GRUB stretches it."""
    w, h, m = at.SHEET_W, at.sheet_height(11), at.MARGIN

    def draw(g):
        g.fill(rr(m, m + 9, w, h, 0), "#050508", .55, bl=9)
    return drawn((0, 0, w + 2 * m, h + 3 * m), 25, draw, "#050508")


def free(x, y, w, h):
    """Where the two desktop pictures are the same, and no menu, card, corner, key line or star is on them, on
    any screen: the sides of the hills and the ground above them.  A 32:9 screen shows y 270 to 810."""
    y += at.TOP
    side = min(x, w - x)
    if not (side < 135 and 290 < y < 1060 or side < 385 and 800 < y < 980):
        return False
    if "same" not in free.__dict__:
        a, b = (np.asarray(Image.open(os.path.join(directory("origami"), f)).convert("RGB")).astype(int) for f in ("first.png", "options.png"))
        free.same = np.abs(a - b).max(-1) <= 4
    return free.same[y + -at.TOP - 8:y - at.TOP + 9, max(0, x - 8):x + 9].all()


PROBES = {"free": free, "dark": True, "side": 1080}


def write_themes(d):
    at.write(d)


def outputs():
    """{path in the theme: bytes}."""
    files = {}
    # The shadow on the ground has each of its tones, or its soft edge would show as steps.
    exact = (WHITE, *(mix(GROUND, "#0A0A10", i / 30) for i in range(1, 28)))
    for file, dx in (("first.png", at.OTTER_X), ("options.png", at.OPTIONS_X)):
        files[file] = encode_indexed(np.clip(np.rint(picture(dx).small()[..., :3] * 255), 0, 255).astype(np.uint8), 256, GROUND, exact)
    files["terminal.jpg"] = encode(night(), 92, True)
    for side in ("left", "right"):
        for size in at.FOLD_SIZES:
            files[f"fold-{side}-{size}.png"] = encode(corner(side, size))
    for file, col in (("ground.png", GROUND), ("sheet.png", at.SHEET)):
        files[file] = encode_indexed(np.rint(rgb(col) * 255).astype(np.uint8)[None, None], 2, col)
    files["sheet-shade.png"] = encode(shadow())
    return files | pieces() | box_files({
        "list": card(at.SHEET, "#565C6C", "#050508"), "line": strip(100, 24, 3, YELLOW), "count": tab(),
        "scroll": {"c": strip(100, 24, 3, "#2A2D37")["c"]}, "thumb": {"c": strip(100, 24, 3, "#8A90A0")["c"]}})
