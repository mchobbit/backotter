"""The GRUB design "Golden River" (docs/design/plymouth.md, "GRUB theme"): an otter afloat at
sunset.  make-grub-art.py runs outputs(); grub_pieces.py builds the menu's pieces.

The files, in stick/grub/themes/golden-river/ (sizes in design pixels: a 1080-pixel-high
screen):
  river.jpg            the scene with BackOtter's name, 2520x1080 (21:9).  GRUB keeps its
                       whole height on every screen up to that shape and cuts the sides
  terminal.jpg         the same river at nightfall, small, dark and out of focus: behind
                       GRUB's text (after Enter, "c" and "e"), stretched to the screen
  icons/*.png          a row of the first screen, icon and words; named by the entry's --class
  pill{S}_e.png        the white pill behind the selected row, for the rows at S per cent
  keys{S}_w.png, keys-other{S}_w.png  the key line of the first screen and of Other Options
  card_*.png           the card behind Other Options' list, in nine pieces
  bar_{w,c,e}.png      that list's selected row
  scroll_c.png, thumb_c.png           its scrollbar
  count_{w,c,e}.png    the countdown's plate
"""

import math

import numpy as np
from PIL import Image

from grub_pieces import QUICKSAND, ROWS, box_files, card, encode, keys, pill, row, strip
from painter import (SS, Group, Lin, Path, Rad, T, blur, ell, flat, heart, line, noise, opaque, poly, rgb, rr, spl, sym,
                     taper)

X0, X1, W, H = -300, 2220, 1920, 1080   # the picture's sides; x 0 to W is a 16:9 screen
HZ = 716                                # the far waterline
SUN = (960, 660, 384)                   # its top shows between the greeting and the first row
COCOA, RUST, CREAM = "#43200F", "#8C3A12", "#FFF7E4"
D0, D1, D2, D3 = "#4A2615", "#6A3A20", "#8A5130", "#A9693F"     # the otter, dark to light
C1, C2, C3 = "#FFEBC6", "#F3CD98", "#D59F67"
AMBER, PLATE = "#F4A24E", "#3B1408"
ROWS_AT = 43                            # the middle row's centre, per cent of the height (grub_menus.py)
PILL_SCALES = (50, 75, 100, 175)        # theme.txt's menus
KEY_SCALES = (75, 100, 175)


# --- The otter ---------------------------------------------------------------------------

def ticks(g, pts, col, w=3, al=.8):
    """Short marks in the fur: (x, y, angle, length)."""
    for x, y, a, ln in pts:
        r = math.radians(a)
        c, s = math.cos(r), math.sin(r)
        g.fill(taper([(x, y), (x + c * ln * .5 - s * ln * .12, y + s * ln * .5 + c * ln * .12),
                      (x + c * ln, y + s * ln)], [w * .4, w, .4]), col, al)


def foot(g, x, y, r, sc, far=False):
    """A webbed hind foot, its sole towards us."""
    a, b, c, e = ("#5A3019", "#3E2011", "#6E3E22", "#7C4A2B") if far else (D2, D1, D3, C3)
    with g.at(x, y, sc, r):
        f = g.sub((-90, -160, 90, 60))
        f.fill(spl([(-26, 50), (-27, 0), (-44, -50), (-55, -80), (-45, -91), (-32, -89), (-25, -104), (-12, -103),
                    (-2, -112), (12, -108), (20, -101), (34, -103), (43, -88), (54, -79), (50, -56), (33, 0),
                    (30, 50)]), b)
        for tx, ty in ((-45, -77), (-18, -91), (9, -96), (32, -89), (46, -72)):
            f.fill(taper([(tx * .2, 10), (tx * .66, ty * .5), (tx, ty)], [15, 16, 14], True), a, atop=True)
        f.fill(spl([(-30, 60), (-27, 8), (-16, -20), (10, -24), (30, -4), (32, 60)]), a, atop=True)
        f.fill(spl([(-15, 6), (-12, -14), (6, -20), (20, -8), (16, 10), (0, 16)]), e, .85, atop=True)
        g.shadow(f, "#2A1208", .35, 4, 3, 3)
        g.put(f)


def usb_stick(g, x, y, r, sc):
    with g.at(x, y, sc, r):
        g.fill(rr(-14, -86, 28, 34, 3), Lin(-14, 0, 14, 0, (0, "#FFF6E2"), (.5, "#D8C6AC"), (1, "#A58B70")))
        for s in (-1, 1):
            g.fill(rr(s * 6 - 3, -76, 6, 8, 1), "#6D5442")
        g.fill(rr(-22, -56, 44, 92, 11), Lin(-22, 0, 22, 0, (0, "#F47B45"), (.55, "#E25A2C"), (1, "#B93E1B")))
        g.fill(rr(-22, -56, 11, 92, 6), "#FFB07C", .55)
        g.fill(heart(2, -24, 10), CREAM)


def otter_head(o):
    """The head, in its own coordinates; the caller has turned them."""
    box = (-190, -150, 190, 160)
    h, ears = o.sub(box), o.sub(box)
    for s in (1, -1):
        ears.fill(ell(s * 133, -40, 23, 21), D1)
        ears.fill(ell(s * 133, -38, 12, 11), D0)
    o.put(ears)
    h.fill(sym([(0, -104), (58, -100), (104, -76), (130, -36), (143, 14), (140, 54), (114, 92), (66, 112), (0, 118)]),
           Lin(-60, -100, 60, 90, (0, D3), (.45, D2), (1, D1)))
    h.fill(sym([(0, 10), (40, 6), (86, 2), (122, -20), (170, -10), (160, 130), (0, 150)]), C2, atop=True)
    h.fill(sym([(0, 24), (50, 18), (92, 18), (120, 6), (134, 30), (122, 76), (70, 100), (0, 106)]), C1, atop=True)
    h.fill(spl([(150, -40), (128, 20), (126, 70), (90, 108), (20, 122), (150, 130)]), C3, .7, atop=True)
    h.fill(spl([(-80, -80), (-20, -98), (50, -90), (10, -78), (-50, -66)]), "#C98A5A", .55, bl=3, atop=True)
    for s in (1, -1):
        h.fill(ell(s * 88, 40, 21, 14), "#F08A5A", .42, atop=True)
        h.fill(spl([(s * 36, -46), (s * 56, -58), (s * 80, -46), (s * 58, -50)]), "#C98A5A", .9)
    for s in (1, -1):
        h.fill(ell(s * 32, 50, 50, 37, r=s * 8), "#FFF8E8")
    h.fill(sym([(0, 52), (6, 60), (16, 80), (0, 92)]), C2, .6)
    for s in (1, -1):
        h.fill(taper([(0, 62), (s * 10, 77), (s * 31, 83), (s * 54, 75), (s * 68, 56)], [4, 5.4, 5.6, 4.6, 2]), D0)
        for x, y in ((36, 41), (52, 36), (46, 53), (66, 42)):
            h.fill(ell(s * x, y, 2.6), C3)
    h.fill(taper([(0, 34), (0, 63)], [4.4, 4.4]), D0)
    h.fill(sym([(0, -4), (18, -6), (34, 1), (39, 14), (29, 28), (13, 37), (0, 39)]), "#2B130B")
    h.fill(ell(-4, 4, 20, 5), "#D9A98C", .85)
    for s in (1, -1):
        h.fill(ell(s * 60, -14, 19, 21), "#241009")
        h.fill(ell(s * 60 + 3, -4, 12, 9), "#7A4524", .9)
        h.fill(ell(s * 60 - 6, -22, 7, 7.6), "#FFFFFF")
        h.fill(ell(s * 60 + 7, -7, 3), "#FFE9C0")
    o.shadow(h, D0, .4, 9, 7, 8)
    o.put(h)


def otter(g):
    """Afloat on its back; the waterline is y = 0, the otter about 900 wide."""
    box = (-520, -330, 620, 60)
    o = g.sub(box)
    t = o.sub(box)                      # the tail, lying on the water
    t.fill(taper([(210, -12), (330, -8), (450, -20), (560, -62)], [92, 74, 46, 8], True),
           Lin(0, -60, 0, 30, (0, D2), (.6, D1), (1, D0)))
    ticks(t, [(300, -18, 4, 34), (360, -6, 2, 34), (420, -22, -8, 30), (470, -28, -18, 28), (345, -30, 2, 28)], D3, 4, .7)
    o.put(t)
    foot(o, 326, -44, 33, .84, True)
    b = o.sub(box)                      # the body, its belly turned up to the light
    b.fill(spl([(-250, 40), (-262, -40), (-214, -92), (-130, -120), (-20, -136), (90, -132), (190, -106), (262, -62),
                (290, -14), (270, 40, 0), (-250, 40, 0)]), Lin(0, -130, 0, 20, (0, "#94592F"), (.5, D1), (1, D0)))
    b.fill(spl([(-120, -140), (-20, -146), (100, -142), (214, -108), (280, -50), (210, -70), (110, -92), (0, -98),
                (-100, -92)]), "#B57647", .9, atop=True)
    b.fill(spl([(-60, -146), (40, -146), (130, -134), (200, -108), (120, -114), (30, -120), (-50, -116)]),
           "#CE9361", .75, atop=True)
    b.fill(spl([(-260, -110), (-150, -150), (-84, -140), (-96, -104), (-150, -62), (-260, -20)]), C2, atop=True)
    for x, y, a in ((-60, -62, 10), (40, -70, 12), (128, -58, 20), (-10, -30, 9), (90, -26, 14), (-120, -34, 8),
                    (172, -30, 26)):
        ticks(b, [(x, y, a, 26), (x + 19, y - 9, a, 22), (x + 21, y + 9, a, 20)], D3, 3.6, .6)
    o.put(b)
    foot(o, 250, -66, 4, .92)
    n = o.sub(box)                      # the near thigh
    n.fill(spl([(158, -30), (180, -78), (224, -96), (264, -78), (286, -20), (270, 40), (164, 40)]),
           Lin(0, -96, 0, 10, (0, "#94592F"), (1, D0)))
    ticks(n, [(196, -62, 44, 24), (216, -74, 46, 22), (212, -46, 44, 20)], "#B57647", 3.6, .65)
    o.shadow(n, "#2A1208", .3, 6, -3, 3)
    o.put(n)
    o.fill(taper([(-140, -112), (-92, -146), (-42, -158)], [44, 40, 36], True), D1)     # the far paw
    usb_stick(o, -20, -152, 12, 1.12)
    n = o.sub(box)                      # the near arm and its paw round the stick
    n.fill(taper([(-190, -52), (-132, -84), (-72, -112), (-30, -134)], [60, 54, 46, 40], True),
           Lin(-120, -134, -92, -50, (0, "#B57647"), (.45, D2), (1, D1)))
    ticks(n, [(-128, -84, -27, 24), (-112, -98, -27, 22), (-108, -78, -27, 20)], "#C98A5A", 3.4, .6)
    n.fill(spl([(-54, -152), (-30, -162), (-4, -158), (10, -142), (8, -122), (-10, -110), (-36, -110), (-52, -118)]),
           Lin(0, -162, 0, -108, (0, "#94592F"), (1, D1)))
    for a, c in (((-14, -148), (7, -146)), ((-13, -136), (9, -134)), ((-14, -124), (4, -121))):
        n.stroke(line(a, c), D0, 2.8)
    o.shadow(n, "#2A1208", .45, 5, 2, 6)
    o.put(n)
    with o.at(-300, -108, r=-9):
        otter_head(o)

    # The sun's rim along the top edge.
    al = o.a[..., 3].copy()
    k, sh = int(6 * SS), np.zeros_like(al)
    sh[k:] = al[:-k]
    rim = np.clip(al - blur(sh, 1.6 * SS), 0, 1) * al
    o.a[..., :3] += rim[..., None] * (rgb("#FFE2A0") * al[..., None] - o.a[..., :3]) * .85
    # Cut off, softly, at the wavy waterline.
    lx, ly = o.grid((slice(0, o.h), slice(0, o.w)))
    cut = 1 / (1 + np.exp(np.clip((ly - 7 - 2.2 * np.sin(lx * .045) - 1.4 * np.sin(lx * .11 + 1)) / .6, -60, 60)))
    o.a *= cut[..., None].astype(np.float32)
    # The reflection, then the otter over it.
    r = g.sub((-560, -20, 660, 330))
    mx, off = r.grid((slice(0, r.h), slice(0, r.w)))
    amp = 3 + off * .05
    sx = mx + np.sin(off * .42 + mx * .01) * amp + np.sin(off * .17 + 1) * amp * .8
    sy = 4 - (off + 14) * .82
    px = ((g.m[0] * sx + g.m[4]) - o.x0).astype(int)
    py = ((g.m[3] * sy + g.m[5]) - o.y0).astype(int)
    ok = (px >= 0) & (px < o.w) & (py >= 0) & (py < o.h) & (off > -14)
    q = np.where(ok[..., None], o.a[np.clip(py, 0, o.h - 1), np.clip(px, 0, o.w - 1)], 0)
    q[..., :3] *= np.array([.62, .42, .34], np.float32)
    r.a = (q * np.clip(.72 - off / 330, 0, 1)[..., None]).astype(np.float32)
    g.put(r)
    g.fill(ell(0, 15, 420, 14), "#3A150A", .5, bl=7)
    g.put(o)
    with g.at(-300, -108, r=-9):        # the whiskers, over the water too
        for s in (1, -1):
            for x, y, ex, ey, cy in ((52, 36, 176, 10, 17), (66, 42, 192, 44, 36), (80, 62, 180, 88, 72),
                                     (80, 52, 190, 64, 54)):
                g.fill(taper([(s * x, y), (s * (x + ex) / 2, cy), (s * ex, ey)], [2.6, 2, .6]), "#FFF6E0", .95)
    for x0, x1, y, w, a in ((-470, -395, 12, 4, .9), (-380, -180, 17, 4.5, .85), (-150, 40, 13, 4, .7),
                            (70, 250, 15, 4.5, .85), (290, 470, 13, 4, .9), (500, 610, 6, 3, .7),
                            (-560, -430, 34, 4, .6), (-330, -40, 42, 4.5, .55), (30, 330, 40, 4.5, .6),
                            (400, 640, 32, 4, .6), (-240, 180, 70, 5, .35), (260, 560, 64, 5, .4),
                            (-600, -350, 66, 5, .4)):
        g.fill(taper([(x0, y - 3), ((x0 + x1) / 2, y + 3), (x1, y - 4)], [.6, w, .6]), "#FFE3A6", a)


# --- The river -----------------------------------------------------------------------------

def ridge(pts, base, seed, tree, step):
    """A hill's outline, and firs of about TREE high along it (none when 0)."""
    q = flat(spl(pts, False), 20)
    xs, ys = [p[0] for p in q], [p[1] for p in q]
    hill, firs = poly((q[0][0], base), *q, (q[-1][0], base)), Path()
    if tree:
        rng = np.random.default_rng(seed)
        x = min(xs)
        while x < max(xs):
            y = float(np.interp(x, xs, ys))
            h = tree * rng.uniform(.55, 1.25)
            w, side = h * .30, [(x, y - h)]
            for j in range(1, 5):
                f = j / 4
                side += [(x + w * f, y - h * (1 - f) + h * .02), (x + w * f * .55, y - h * (1 - f) - h * .03)]
            left = [(2 * x - a, b) for a, b in side[1:]][::-1]
            firs = firs + poly(*side, (x + w * .2, y + 6), (x - w * .2, y + 6), *left)
            x += step * rng.uniform(.6, 1.5)
    return hill, firs


def reeds(g, seed, x0, x1, base, hmin, hmax, n, cols, lean, cat):
    """N reeds between X0 and X1, taller at the outer side, a share CAT of them cattails."""
    rng = np.random.default_rng(seed)
    for _ in range(n):
        x = rng.uniform(x0, x1)
        f = 1 - abs((x - (x0 if lean > 0 else x1)) / (x1 - x0))
        h = (hmin + (hmax - hmin) * f) * rng.uniform(.75, 1.1)
        b = lean * rng.uniform(.03, .30) * h + rng.normal(0, 12)
        c = cols[int(rng.integers(len(cols)))]
        tip, mid = (x + b, base - h), (x + b * .28, base - h * .55)
        if rng.uniform() < cat:
            g.stroke(spl([(x, base), mid, tip], False), c, 3.4)
            with g.at(tip[0], tip[1], r=math.degrees(math.atan2(tip[1] - mid[1], tip[0] - mid[0])) + 90):
                g.fill(rr(-7.5, -8, 15, 62, 7.5), c)
                g.fill(rr(-7.5, -8, 4.4, 60, 2.2), "#F6A860", .55)
                g.stroke(line((0, -8), (0, -30)), c, 2.4)
        else:
            tip = (tip[0] + b * .5, tip[1] + abs(b) * .18)
            g.fill(taper([(x, base), mid, tip], [10, 9, .8]), c)
            if rng.uniform() < .55:
                g.fill(taper([(x - 2, base), (mid[0] - 2.5, mid[1]), (tip[0] - 1, tip[1] + 2)], [1, 2.4, .4]),
                       "#F0934C", .5)


def lens(x, y, ln, th, tilt=0.0):
    """A thin pointed streak: light on the water, or a swell."""
    return spl([(x - ln / 2, y, 0), (x - ln * .1, y - th / 2), (x + ln / 2, y + tilt, 0), (x + ln * .08, y + th / 2)])


def water(g):
    """Below HZ: the scene upside down, stirred, and the sun on it."""
    h0 = HZ * SS
    n = g.h - h0
    Y, X = np.mgrid[0:n, 0:g.w].astype(np.float32)
    d = Y / SS
    nz = noise(n, g.w, 60, 3, 2)
    dx = (np.sin(d * (.52 - .0006 * d) + nz * 3) + nz * 2.2) * (1.5 + d * .085) * SS
    src = np.clip(h0 - 2 - (d * 1.42 * SS + nz * d * .10).astype(int), 0, h0 - 1)
    ref = g.a[src, np.clip((X + dx).astype(int), 0, g.w - 1)][..., :3]
    t = np.clip(d / (H - HZ), 0, 1)[..., None]
    tint, k = rgb("#D9793C") * (1 - t) + rgb("#7E3517") * t, .22 + .62 * t ** .8
    g.a[h0:, :, :3] = (ref * (1 - k) + tint * k) * (1 - .16 * t)
    g.a[h0:, :, 3] = 1
    g.fill(rr(X0, HZ - 1.5, X1 - X0, 3, 0), "#FFEFC4", .55, bl=.8)
    rng = np.random.default_rng(4)
    for _ in range(420):
        u = rng.uniform() ** 1.25
        y, sg = HZ + 4 + u * (H - HZ - 10), 120 + u * 150
        x, ln = SUN[0] + rng.normal(0, sg * .52), (14 + u * 96) * rng.uniform(.5, 1.5)
        th, k = (1.6 + u * 5.4) * rng.uniform(.6, 1.2), math.exp(-((x - SUN[0]) / (sg * 1.05)) ** 2)
        g.fill(lens(x, y, ln, th, rng.uniform(-1, 1)), "#FFF0BE" if rng.uniform() < .7 else "#FFD27A",
               (.25 + .65 * k) * (1 - .35 * u) * min(1, max(0, (1000 - y) / 60)))
    for _ in range(200):
        u = rng.uniform() ** .8
        y, x, ln = HZ + 14 + u * (H - HZ - 20), rng.uniform(X0 - 50, X1 + 50), (40 + u * 190) * rng.uniform(.6, 1.4)
        g.fill(lens(x, y, ln, 1.5 + u * 4, 1), "#6B2A12" if rng.uniform() < .6 else "#F6A85C", .22)


HILLS = (   # left side, right side, colour above and below, height of the firs
    ([(-320, 520), (-190, 498), (-60, 470), (110, 430), (270, 482), (430, 560), (560, 610), (700, 672), (830, 700), (960, 708)],
     [(960, 708), (1090, 698), (1220, 664), (1370, 588), (1500, 540), (1650, 452), (1800, 416), (1990, 470), (2110, 512), (2240, 530)],
     "#F7B87A", "#FFDFA6", 0),
    ([(-320, 470), (-190, 498), (-60, 540), (90, 560), (240, 540), (380, 604), (520, 656), (660, 694), (780, 711)],
     [(1130, 711), (1270, 690), (1420, 634), (1560, 600), (1700, 548), (1830, 560), (1990, 510), (2110, 478), (2240, 492)],
     "#E99A5A", "#F9C88A", 11),
    ([(-320, 606), (-190, 578), (-60, 590), (110, 618), (270, 624), (400, 668), (540, 702), (610, 714)],
     [(1290, 714), (1400, 694), (1550, 654), (1700, 636), (1850, 604), (1990, 610), (2110, 584), (2240, 600)],
     "#C9713C", "#EDA765", 24),
    ([(-320, 622), (-190, 634), (-60, 648), (120, 668), (260, 690), (370, 712)],
     [(1530, 712), (1650, 690), (1790, 672), (1990, 640), (2110, 628), (2240, 612)],
     "#8F4726", "#B9683A", 44))
CLOUDS = (  # centre, width, height, colour, opacity
    (330, 214, 430, 13, "#FFE9C0", .75), (470, 236, 300, 9, "#F58F4C", .35), (1590, 176, 480, 14, "#FFE9C0", .7),
    (1460, 200, 300, 9, "#F58F4C", .35), (150, 330, 330, 10, "#FFEFCB", .7), (1770, 318, 330, 11, "#FFEFCB", .7),
    (1640, 338, 200, 7, "#F9A25E", .4), (280, 90, 300, 9, "#FFC987", .6), (1640, 66, 360, 10, "#FFC987", .6),
    (-150, 150, 330, 11, "#FFE9C0", .6), (2090, 226, 340, 11, "#FFE9C0", .65), (2060, 110, 220, 8, "#FFC987", .5))
FAR_REEDS, NEAR_REEDS = ["#8A4423", "#9C5029"], ["#4A1F10", "#5A2814"]


def scene():
    """The river at sunset with the otter, no words."""
    g = Group((X0, 0, X1, H))
    sx, sy, sr = SUN
    g.fill(rr(X0, 0, X1 - X0, H, 0), Lin(0, 0, 0, HZ, (0, "#F39A4C"), (.32, "#F9B765"), (.66, "#FED48C"), (1, "#FFE6B2")))
    g.fill(rr(X0, 0, X1 - X0, H, 0), Rad(sx, 604, 1000, (0, "#FFF3CB", .85), (.30, "#FFE9B4", .7), (.6, "#FFDB98", .3),
                                         (1, "#FFD48A", 0)))
    for x, y, w, h, c, a in CLOUDS:
        g.fill(spl([(x - w / 2, y, 0), (x - w * .2, y - h * .5), (x + w * .1, y - h * .35), (x + w / 2, y, 0),
                    (x + w * .15, y + h * .5), (x - w * .25, y + h * .4)]), c, a, bl=1.2)
    g.fill(ell(sx, sy, sr + 40), "#FFF6D8", .34, bl=24)
    g.fill(ell(sx, sy, sr), Lin(0, sy - sr, 0, sy + sr * .4, (0, "#FFF6D6"), (.5, "#FFE9AE"), (1, "#FFD684")))
    for i, (left, right, a, b, tree) in enumerate(HILLS):
        for k, pts in enumerate((left, right)):
            hill, firs = ridge(pts, HZ + 4, 10 * i + k, tree, 5 + i * 3.4)
            p = Lin(0, min(q[1] for q in pts[1:-1]) - 20, 0, HZ, (0, a), (1, b))
            g.fill(hill, p)
            if tree:
                g.fill(firs, p)
            else:
                g.stroke(spl(pts, False), "#FFE9B8", 2.4, .6)
    water(g)
    for x, y, s in ((404, 372, 1), (452, 350, .8), (486, 382, .65)):
        g.stroke(spl([(x - 15 * s, y - 4 * s), (x - 7 * s, y - 8 * s), (x, y), (x + 7 * s, y - 8 * s),
                      (x + 15 * s, y - 4 * s)], False), "#7A3C1E", 2.6 * s)
    reeds(g, 15, X0 - 30, 60, 1090, 200, 500, 56, FAR_REEDS, 1, .16)
    reeds(g, 16, 1870, X1 + 30, 1090, 200, 520, 56, FAR_REEDS, -1, .16)
    reeds(g, 5, -30, 250, 1090, 180, 470, 46, FAR_REEDS, 1, .16)
    reeds(g, 6, 1680, 1950, 1090, 180, 500, 46, FAR_REEDS, -1, .16)
    g.fill(rr(X0 - 100, 990, X1 - X0 + 200, 200, 0), "#481808", .80, bl=30)
    with g.at(975, 936):
        otter(g)
    reeds(g, 17, X0 - 40, 20, 1100, 200, 470, 60, NEAR_REEDS, 1, .2)
    reeds(g, 18, 1900, X1 + 40, 1100, 200, 490, 60, NEAR_REEDS, -1, .2)
    reeds(g, 7, -40, 190, 1100, 110, 400, 48, NEAR_REEDS, 1, .2)
    reeds(g, 8, 1740, 1960, 1100, 110, 420, 48, NEAR_REEDS, -1, .2)
    return g


def evening(g):
    """The 16:9 part of the scene G at nightfall, 480x270 and out of focus.  Dark enough for
    GRUB's white text everywhere; blurred, so that being stretched to a 4:3 screen, or lying
    askew to the menu's cropped picture, doesn't show."""
    a = g.a[:, -X0 * SS:(W - X0) * SS, :3]
    a = np.stack([blur(a[..., i], 13 * SS) for i in range(3)], -1)
    grey = (a @ np.array([.30, .59, .11], np.float32))[..., None]
    a = (a * .55 + grey * .45) ** 1.25 * np.array([.34, .235, .215], np.float32) + np.array([.030, .016, .022], np.float32)
    ch = [np.asarray(Image.fromarray(a[..., i]).resize((480, 270), Image.BOX)) for i in range(3)]
    return opaque(np.stack(ch, -1))


def outputs():
    """{path in the theme: bytes}."""
    g = scene()
    files = {"terminal.jpg": encode(evening(g), 88)}
    g.text(960, 170, "BackOtter", QUICKSAND % "Bold", 124, COCOA, "m", track=-20)
    g.text(960, 235, "Take your time. We\u2019ll do this together.", QUICKSAND % "Medium", 36, "#54270F", "m")
    files["river.jpg"] = encode(opaque(g.small()), 88)
    for kind, words in ROWS:
        files[f"icons/{kind}.png"] = encode(row(kind, words, RUST, COCOA))
    key_colours = PLATE, .86, ("#5C2611", "#E9A765"), CREAM, "#FDE3BF"
    boxes = {f"pill{s}": pill(s, "#FFFFFF", "#FFF4DA", AMBER, "#9A4312", "#FFE9B0") for s in PILL_SCALES}
    boxes |= {f"keys{s}": {"w": keys(s, False, *key_colours)} for s in KEY_SCALES}
    boxes |= {f"keys-other{s}": {"w": keys(s, True, *key_colours)} for s in KEY_SCALES}
    boxes |= {"card": card("#FFF9EC", AMBER, "#7A3410"), "bar": strip(100, 24, 12, RUST),
              "count": strip(100, 28, 14, PLATE, "#E9A765"),
              "scroll": {"c": strip(100, 24, 12, "#F0D9B4")["c"]}, "thumb": {"c": strip(100, 24, 12, "#B8622C")["c"]}}
    return files | box_files(boxes)
