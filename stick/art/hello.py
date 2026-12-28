"""The GRUB design "Hello" (docs/design/plymouth.md, "GRUB theme"): a very large otter peeks over
a ledge, beside a card with the menu.  make-grub-art.py runs outputs(); hello_layout.py says
where everything stands and writes the menus into the theme files.

The files, in stick/grub/themes/hello/ (sizes in design pixels: a 1080-pixel-high screen):
  otter.jpg            the wall, the ledge and the otter, 2520x1080 (21:9); no words.  GRUB keeps
                       its whole height on every screen up to that shape and cuts the sides
  upright.jpg          the same for upright screens, the otter below the menu; stretched to the screen
  terminal.jpg         the same wall and ledge in the evening, without the otter, small: behind
                       GRUB's text (after Enter, "c" and "e"), stretched to the screen
  and at each of S per cent (hello_layout.py's SCALES), drawn for that size, never scaled:
  helloS.png           the name and the greeting
  rowsS.png            the first screen's rows: their icons and words, above the selection
  barS_e.png           the honey bar behind the selected row
  keysS_w.png, keys-otherS_w.png  the key line of the first screen and of Other Options
  titleS.png           Other Options' title
  toolsS.png, firmwareS.png   its first 9 rows, and the 2 that only UEFI has
  slimS_e.png          the honey bar behind its selected row
  and at one size alone, which GRUB stretches (hello_layout.py's STRETCHED):
  card50.png, efi50.png, pc50.png  the cards: the first screen's, and Other Options' for 11 rows
                       (UEFI) and for 9 (BIOS); *-shade25.png are their shadows
  list_*.png, line_*.png, scroll_c.png, thumb_c.png  options.txt's plain list
  wall-top.jpg, wall-left.jpg  plain wall, over what a menu that is switched off shows
  count_{w,c,e}.png    the countdown's plate
"""

import math

import numpy as np
from PIL import Image

import hello_layout as at
from grub_menus import FIRST_ROWS, OPTION_ROWS, UEFI_ROWS
from grub_pieces import LATO, OFF, QUICKSAND, blank, box_files, card, encode, icon, keycap, strip
from painter import SS, Group, Lin, Rad, T, ell, line, opaque, rr, spl, straight, sym, taper

H = 1080                                # the picture's height, in design pixels
LEDGE = at.LEDGE                        # the ledge's upper edge
INK, SOFT, SUB, QUIET, RUST = "#33231A", "#6A5546", "#62493A", "#75604F", "#A8481C"
# One tint, lighter and darker: GRUB's JPEG reader counts tints in whole steps, and a slow change of
# tint would show as bands of pink and green.
WALL, GLOW = ((0, "#FEF5E8"), (.45, "#FBF2E5"), (1, "#EEE5D8")), "#FFF7EA"
ORANGE, TEAL, BROWN, SLATE = ("#F58A4B", "#E4632C"), ("#3FA7A0", "#22807C"), ("#A08B7C", "#7C685B"), ("#8393A3", "#5D6E80")
SHADE = "#5A3A20"


# --- The otter -----------------------------------------------------------------------------

def body(g):
    b = g.sub((-620, 120, 620, 700))
    b.fill(sym([(0, 150), (230, 190), (352, 290), (440, 420), (480, 640), (470, 760), (0, 780)]),
           Lin(0, 200, 0, 520, (0, "#56331F"), (.5, "#7C4E30"), (1, "#7C4E30")))
    b.fill(sym([(0, 250), (190, 280), (255, 400), (270, 700), (0, 740)]), "#E9CDA2", bl=26, atop=True)
    b.fill(ell(0, 320, 400, 110), "#3E2213", .55, bl=40, atop=True)
    b.fur((-520, 160, 520, 420), lambda x, y: 90 - x * .06, lambda x, y: 34, 9000, 3, 3, .09)
    g.put(b)


def ear(g, side):
    with g.at(sx=side, sy=1):
        e = g.sub((280, -240, 480, -20))
        p = spl([(318, -172), (352, -192), (393, -186), (415, -153), (410, -112), (382, -82), (336, -78)])
        e.fill(p, Lin(320, -190, 410, -90, (0, "#A06C44"), (1, "#7C4E30")))
        e.fill(spl([(348, -158), (376, -164), (394, -144), (390, -114), (368, -100), (340, -108)]), "#452616", .9, bl=7,
               atop=True)
        e.fill(ell(371, -118, 17, 12), "#C08765", .5, bl=6, atop=True)
        e.fur((300, -200, 420, -70), lambda x, y: math.degrees(math.atan2(y + 128, x - 345)), lambda x, y: 11, 1700, 4,
              2.4, .08)
        e.edge_fur(p, 8, 41, 2.2, spread=9, lean=lambda x, y: 38)
        g.put(e)


def eye(g, x, y, side):
    with g.at(x, y):
        g.fill(ell(0, 2, 56, 55), "#2E1A10", .7, bl=7)
        g.fill(ell(0, 0, 49, 50), "#120A07")
        e = g.sub((-60, -60, 60, 60))
        e.fill(ell(0, 0, 46, 47), "#120A07")
        e.fill(ell(0, 16, 38, 28), "#7A4A28", .9, bl=11, atop=True)
        e.fill(ell(0, 0, 25, 26), "#0A0504", .9, bl=4, atop=True)
        g.put(e)
        g.fill(ell(-14, -18, 15, 16), "#FFFFFF", .98, bl=.8)
        g.fill(ell(17, 17, 6.5), "#FFFFFF", .75, bl=1)
        with g.at(sx=side, sy=1):       # the upper lid, with a lash at the outer end
            g.fill(taper([(-49, -4), (-46, -22), (-26, -45), (2, -52), (30, -43), (48, -18), (58, 6)],
                         [1, 6, 9, 9, 8, 3]), "#1A0E08", .95)
        g.fill(taper([(-40, 40), (0, 55), (40, 40)], [2, 5, 2]), "#D3A273", .5, bl=2.5)


def muzzle(h):
    m = h.sub((-300, 0, 300, 330))
    m.fill(ell(0, 232, 92, 60), Lin(0, 180, 0, 290, (0, "#D9B98C"), (.6, "#FFF3DE"), (1, "#F0D9B3")))
    for s in (1, -1):
        p = m.sub((-300, 0, 300, 330))
        p.fill(ell(s * 86, 130, 136, 100, r=s * 8), Rad(s * 70, 90, 170, (0, "#FFFAF0"), (.55, "#FFF1DA"), (1, "#E5C698")))
        m.shadow(p, "#8A5A34", .35, 12, 0, 8)
        m.put(p)
    m.fill(ell(0, 150, 14, 70), "#C39A6B", .55, bl=12, atop=True)
    m.fur((-215, 20, 215, 292), lambda x, y: math.degrees(math.atan2(y - 60, x if abs(x) > 1 else 1)), lambda x, y: 13,
          7000, 14, 2.2, .05, .5)
    h.put(m)
    h.fill(ell(0, 58, 125, 74), "#7A4E30", .35, bl=16, atop=True)
    for s in (1, -1):                   # the mouth, and the dots the whiskers grow from
        h.fill(taper([(0, 170), (s * 20, 204), (s * 74, 222), (s * 132, 206), (s * 170, 172)], [7, 9, 9, 7, 2]), "#5A301C", .95)
        h.fill(ell(s * 173, 170, 16, 9, r=-s * 50), "#B77C55", .5, bl=6)
    h.fill(taper([(0, 92), (0, 130), (0, 172)], [8, 6, 7]), "#5A301C", .95)
    for s in (1, -1):
        for x, y in ((70, 112), (108, 96), (146, 100), (84, 142), (124, 134), (162, 138), (104, 166), (146, 164)):
            h.fill(ell(s * x, y, 4.4), "#9A6B45", .75)
    n = h.sub((-130, -30, 130, 140))
    n.fill(sym([(0, 2), (44, -4), (84, 10), (98, 40), (76, 74), (38, 98), (0, 106)]),
           Lin(0, 0, 0, 106, (0, "#4A332B"), (.45, "#2B1B17"), (1, "#1A100E")))
    n.fill(ell(0, 14, 62, 13), "#C9B2A8", .75, bl=9, atop=True)
    for s in (1, -1):
        n.fill(spl([(s * 30, 60), (s * 56, 46), (s * 80, 50), (s * 70, 68), (s * 46, 78)]), "#0A0504", .95, bl=3, atop=True)
        n.fill(ell(s * 52, 84, 26, 7, r=-s * 28), "#7A5A50", .5, bl=5, atop=True)
    h.shadow(n, "#4A2A18", .4, 9, 0, 6)
    h.put(n)


def head(g):
    h = g.sub((-480, -370, 480, 430))
    p = sym([(0, -290), (140, -283), (258, -243), (335, -160), (380, -48), (410, 66), (402, 176), (338, 274), (212, 334),
             (90, 356), (0, 360)])
    h.fill(p, Lin(0, -300, 0, 330, (0, "#A87247"), (.35, "#8E5B38"), (.75, "#7B4D2F"), (1, "#6B4229")))
    h.fill(ell(0, -256, 250, 84), "#D8A470", .60, bl=45, atop=True)         # light on the crown
    cream = sym([(0, 58), (92, 40), (150, 44), (222, 38), (300, 8), (372, -30), (450, 20), (450, 330), (200, 420), (0, 430)])
    h.fill(cream, "#E9CDA2", .9, bl=30, atop=True)
    h.fill(cream.t(T(0, 26)), "#FBEBD0", 1, bl=26, atop=True)
    h.fill(ell(0, 372, 330, 62), "#B98C5C", .55, bl=30, atop=True)
    for s in (1, -1):
        h.fill(ell(s * 428, 170, 60, 190), "#A9764A", .55, bl=34, atop=True)        # the cheek turning away
        h.fill(ell(s * 170, -45, 92, 80), "#5A3621", .50, bl=26, atop=True)         # the eye's socket
        h.fill(ell(s * 165, -142, 72, 26, r=s * 10), "#C48E5E", .60, bl=17, atop=True)
        h.fill(ell(s * 262, 120, 90, 60), "#F2A98A", .30, bl=36, atop=True)
    h.fill(sym([(0, -190), (46, -120), (58, -30), (70, 30), (0, 60)]), "#6A4229", .55, bl=20, atop=True)

    def crown(y):                       # 1 on the crown, 0 from the brows down
        return min(1, max(0, (-120 - y) / 130))

    def lie(x, y):                      # away from the nose; on the crown, combed down to the sides
        out = math.degrees(math.atan2((y - 30) * 1.05, x if abs(x) > 1 else 1))
        out += (12 if x > 0 else -12) * max(0, min(1, (y - 20) / 150))
        side = min(1, abs(x) / 60) * crown(y) * 52
        return out + (side if x > 0 else -side)

    def long(x, y):
        return (11 + min(20, math.hypot(x, y - 30) * .06)) * (1 - .22 * crown(y))
    h.fur((-430, -320, 430, 380), lie, long, 38000, 11, 2.8, .07, .5)
    h.fur((-430, -320, 430, 380), lie, lambda x, y: long(x, y) * .8, 26000, 12, 1.5, .11, .45)

    def lean(x, y):                     # sleek along the crown, soft at the cheeks
        s = 1 if x > 0 else -1
        return s * (62 * min(1, abs(x) / 50 + .25) * crown(y) + 10 * max(0, min(1, (y + 200) / 200)))
    h.edge_fur(p, 11, 42, 2.4, step=1.2, spread=7, lean=lean, short=lambda x, y: 1 - .58 * crown(y))
    muzzle(h)
    for s in (1, -1):
        eye(h, s * 165, -44, s)
    g.shadow(h, "#2A150A", .35, 26, 0, 20)
    g.put(h)


def otter(g):
    """Its head's middle at 0, 0; about 960 wide with the whiskers."""
    body(g)
    ear(g, 1)
    ear(g, -1)
    head(g)
    for s in (1, -1):
        for x, y, ex, ey, cy in ((146, 100, 430, 40, 40), (162, 138, 480, 118, 92), (162, 138, 470, 196, 140),
                                 (192, 170, 446, 262, 200), (124, 134, 455, 82, 66), (176, 212, 396, 322, 252),
                                 (108, 96, 385, -2, 24)):
            g.fill(taper([(s * x, y), (s * (x + ex) / 2, cy + (y - cy) * .1), (s * ex, ey)], [3.6, 3, .8]), "#6B4A35", .22, bl=2)
            g.fill(taper([(s * x, y), (s * (x + ex) / 2, cy), (s * ex, ey - 4)], [3.8, 2.6, .6]), "#FFFDF8", .95)


def paw(g, side):
    """A forepaw over an edge at y = 0, its webbed fingers hanging down."""
    with g.at(sx=side, sy=1):
        p = g.sub((-180, -160, 180, 110))
        back = spl([(-100, 6), (-106, -44), (-78, -100), (0, -120), (80, -102), (110, -44), (104, 6), (60, 30), (-56, 30)])
        p.fill(back, Lin(0, -120, 0, 40, (0, "#94603C"), (.6, "#744830"), (1, "#5A3622")))
        for i, (x, low) in enumerate(((-78, 34), (-27, 50), (27, 51), (79, 36))):
            f = p.sub((x - 60, -80, x + 60, 110))
            finger = sym([(0, -60), (22, -48), (30, -10), (33, low - 24), (22, low - 4), (0, low + 2)]).t(T(x))
            f.fill(finger, Lin(0, -60, 0, low, (0, "#8B5838"), (.5, "#7A4C31"), (1, "#5B3823")))
            f.fill(ell(x - 3, -2, 14, 26), "#C08A5C", .45, bl=9, atop=True)
            f.fur((x - 33, -60, x + 33, low - 3), lambda a, b, x=x: 90 + (a - x) * .9, lambda a, b: 8, 1300, 20 + i, 2.2, .08)
            f.fill(taper([(x, low - 9), (x + .5, low + 1), (x + 1, low + 7)], [10, 9, 3]), "#33201A")
            f.fill(ell(x - 1.5, low - 4, 1.6, 4), "#A08478", .6, bl=1)
            p.shadow(f, "#2A150A", .5, 5, 2, 0)
            p.put(f)
        p.fur((-108, -118, 108, -34), lambda x, y: 90 - x * .35, lambda x, y: 13, 3600, 31, 2.4, .08)
        p.edge_fur(back, 7, 43, 2.2, spread=9, lean=lambda x, y: 40 if x > 0 else -40, keep=lambda x, y: y < -8)
        g.shadow(p, SHADE, .35, 14, 0, 12)
        g.put(p)


def room(x0, x1, x, y, size):
    """The wall, the ledge and the otter from X0 to X1, its head's middle at X, Y.  At the top and
    at the left side the wall is plain, one colour from left to right, and alike in both pictures:
    hello_layout.py's COVERS and GATE need that."""
    g = Group((x0, 0, x1, H))
    g.fill(rr(x0, 0, x1 - x0, H, 0), Lin(0, 0, 0, LEDGE, *WALL))
    reach = min(800 * size, x - x0)     # light behind the head
    g.fill(ell(x, y, .62 * reach, min(.62 * reach, y - 260)), GLOW, .9, bl=.14 * reach)
    with g.at(x, y, size):
        otter(g)
    g.fill(rr(x0 - 200, LEDGE - 6, x1 - x0 + 400, 200, 0), SHADE, .24, bl=13)
    g.fill(rr(x0 - 40, LEDGE, x1 - x0 + 80, 200, 0), Lin(0, LEDGE, 0, H, (0, "#FFFEFB"), (1, "#F7EEDF")))
    g.fill(rr(x0 - 40, LEDGE, x1 - x0 + 80, 2, 0), "#FFFFFF")
    for s in (1, -1):
        with g.at(x + s * 351 * size, LEDGE + 2, .965 * size):
            paw(g, s)
    return g


def lamp(x, y):
    """The evening's light on the wall and the ledge at X, Y (design pixels), 0 to 1."""
    return np.clip(1 - ((x - 1420) / 1330) ** 2 - ((y - 700) / 980) ** 2, 0, 1) ** 2


def night():
    """The same wall and ledge in the evening, 384x216: the otter has gone, and a lamp out of sight
    leaves a warm, soft light where it was.  At the left it is as good as the screen after it (plymouth's
    #1F2937), so the step from the light menu is a calm one; and it is dark enough for GRUB's grey
    text everywhere.  Nothing in it has a shape that GRUB could spoil by stretching it to upright screens."""
    y, x = ((np.mgrid[:216, :384] + .5) * H / 216).astype(np.float32)
    lit = lamp(x, y)
    top = 1 / (1 + np.exp(np.minimum((LEDGE - y) / 5, 50)))         # 0 on the wall, 1 on the ledge
    tone = .1363 + .0945 * lit + top * (.008 + .008 * lit) - (1 - top) * .028 * np.exp(-np.maximum(LEDGE - y, 0) / 22)
    # As a JPEG has it: red and blue against the tone.  From slate on, red gains as much as blue loses, and
    # the two add up to a whole number.  Then GRUB, which counts in whole steps, takes both at the same
    # places, and no rings of pink and green show.
    red, blue = (-5.75 + 17.4 * lit) / 255, (8.75 - 17.4 * lit) / 255
    return opaque(np.stack([tone + 1.402 * red, tone - .714 * red - .344 * blue, tone + 1.772 * blue], -1))


# --- The menu's pieces -----------------------------------------------------------------------

def drawn(place, scale, draw, under="#FFFFFF"):
    """What DRAW(g) draws in PLACE (x, y, width, height in design pixels), at SCALE per cent."""
    x, y, w, h = place
    g = Group((0, 0, at.px(w, scale), at.px(h, scale)))
    with g.at(-at.px(x, scale), -at.px(y, scale), scale / 100):
        draw(g)
    return straight(g.small(), under)


def greeting(g):
    g.text(2, 30, "BackOtter", QUICKSAND % "Bold", 40, RUST)
    g.text(-10, 214, "Hello.", QUICKSAND % "Bold", 186, INK, track=-28)
    g.text(2, 282, "Let\u2019s look after this PC.", QUICKSAND % "Medium", 38, SOFT)


def paper(g, name):
    """The white card NAME or, if NAME ends in -shade, the shadow of one."""
    p = rr(*at.PLACES[name.removesuffix("-shade")], 34)
    if name.endswith("-shade"):
        g.fill(p.t(T(0, 12)), SHADE, .20, bl=12)
        g.fill(p.t(T(0, 2)), SHADE, .16, bl=2.5)
    else:
        g.fill(p, "#FFFFFF")


def tile(g, x, y, size, kind, colours):
    """A coloured tile with a white icon, its middle at X, Y."""
    with g.at(x, y, size / 68):
        q = g.sub((-50, -50, 50, 50))
        q.fill(rr(-34, -34, 68, 68, 18), Lin(0, -34, 0, 34, (0, colours[0]), (1, colours[1])))
        q.stroke(rr(-33.3, -33.3, 66.6, 66.6, 17.5), "#FFFFFF", 1.4, .28)
        g.shadow(q, SHADE, .25, 4, 0, 3)
        g.put(q)
        icon(g, kind, "#FFFFFF", 3.8)


SUBTITLES = {"restore": "Put everything back from a backup", "backup": "Save a copy of its system and files",
             "options": "More tools and ways to start"}
TILES = {"restore": ORANGE, "backup": TEAL, "options": BROWN, "menu": BROWN, "look": BROWN, "reboot": SLATE, "chip": SLATE,
         "next": SLATE}


def rows(g, scale):
    """The first screen's rows.  At half size the words are larger, to stay easy to read."""
    small = scale <= 50
    for i, (kind, title) in enumerate(FIRST_ROWS):
        y = at.CARD_Y + at.PAD + i * at.STEP + at.ROW / 2
        tile(g, at.PAD + 62, y, 68, kind, TILES[kind])
        g.text(134, y - (4 if small else 3), title, QUICKSAND % "Bold", 40 if small else 36, INK)
        g.text(135, y + (30 if small else 28), SUBTITLES[kind], LATO % "Medium", 26 if small else 22, SUB)
        g.stroke(line((586, y - 10), (596, y), (586, y + 10)), "#7F6049", 3.6)


def option_rows(g, scale, entries, first):
    """Rows of Other Options, from the one numbered FIRST on: the title, what it has in brackets lighter."""
    small, x0 = scale <= 50, 70 if scale <= 50 else 84
    for i, (kind, title) in enumerate(entries):
        y = at.OPTIONS_Y + at.PAD_Y + (first + i) * at.SLIM_STEP + at.SLIM / 2
        tile(g, x0 - 39, y, 36, kind, TILES[kind])
        main, _, more = title.partition(" (")
        x = x0 + g.text(x0, y + 9, main, QUICKSAND % "Bold", 26, INK)
        if more:
            x += 12 + g.text(x + 12, y + 8, more.removesuffix(")"), LATO % "Medium", 21 if small else 20, SUB)
        assert x < at.CARD_W - 2 * at.PAD_Y, f"{title}: too long for its row at {scale} per cent"


def bar(place, scale, radius):
    """The honey bar with its glow."""
    w, h = place

    def draw(g):
        p = rr(at.GLOW, at.GLOW, w - 2 * at.GLOW, h - 2 * at.GLOW, radius)
        g.fill(p.t(T(0, 3)), "#C9812A", .34, bl=3.6)
        g.fill(p, Lin(0, at.GLOW, 0, h - at.GLOW, (0, "#FFE2A6"), (1, "#FFCF7A")))
        g.stroke(rr(at.GLOW + 1, at.GLOW + 1, w - 2 * at.GLOW - 2, h - 2 * at.GLOW - 2, radius - 1), "#F3B34E", 2)
    return drawn((0, 0, w, h), scale, draw, "#FFCF7A")


def key_line(g, back, hint, gap):
    """The key line from x = 1 on, its middle at y = 22, GAP between its parts; its width."""
    near = min(11, gap - 2)

    def key(x, w, label):
        g.fill(rr(x, 6.5, w, 36, 8.6), "#D3BFA5")
        keycap(g, x + w / 2, 22, w, label, "#FFFFFF", "#D3BFA5", INK)
    key(1, 36, "up")
    key(43, 36, "down")
    x = 89 + g.text(89, 29, "Choose", LATO % "Semibold", 21, SOFT) + gap
    for w, label, words in ((70, "Enter", "Start"), (52, "Esc", "Back"))[:2 if back else 1]:
        key(x, w, label)
        x += w + near + g.text(x + w + near, 29, words, LATO % "Semibold", 21, SOFT) + gap
    if hint:
        x += 4 + g.text(x + 4, 29, "e: edit   c: command line", LATO % "Medium", 18, QUIET) + gap
    return x - gap + 2


def keys(scale, back, hint):
    gap = 10 if scale == at.SMALL_KEYS else 26          # at 640x480 the paw is near
    w = math.ceil(key_line(Group((0, 0, 900, 46)), back, hint, gap))
    return blank(drawn((0, 0, w, 46), scale, lambda g: key_line(g, back, hint, gap)), OFF)


def pieces():
    """{file: pixels} of the menu, each size drawn for itself."""
    out = {}
    for s in at.SCALES:
        for name, draw in (("hello", greeting),
                           ("rows", lambda g, s=s: rows(g, s)),
                           ("title", lambda g: g.text(0, 50, "Other Options", QUICKSAND % "Bold", 62, INK, track=-12)),
                           ("tools", lambda g, s=s: option_rows(g, s, OPTION_ROWS, 0)),
                           ("firmware", lambda g, s=s: option_rows(g, s, UEFI_ROWS, len(OPTION_ROWS)))):
            out[f"{name}{s}.png"] = drawn(at.PLACES[name], s, draw)
        out[f"bar{s}_e.png"] = bar(at.BAR, s, 24)
        out[f"slim{s}_e.png"] = bar(at.SLIM_BAR, s, 16)
    for name, s in at.STRETCHED.items():
        out[f"{name}{s}.png"] = drawn(at.PLACES[name], s, lambda g, n=name: paper(g, n),
                                      SHADE if name.endswith("-shade") else "#FFFFFF")
    for s in sorted({m[5] for m in at.MENUS if m[5]} | {k[4] for k in at.KEY_LINES}):
        out[f"keys{s}_w.png"] = keys(s, False, s != at.SMALL_KEYS)
        out[f"keys-other{s}_w.png"] = keys(s, True, False)
    return out


# Where boot-test.py looks: the otter and what is right of the menu, below the countdown; on upright
# screens the otter, below the card and above the key line.
PROBES = {"free": lambda x, y, w, h: 1330 < x < w / 2 + .62 * h and .13 * h < y,
          "upright": lambda x, y, w, h: .57 * h < y < .93 * h,
          "dark": True,
          "text": lambda x, y, w, h: not .05 < lamp(1920 * x / w, H * y / h) < .8}      # terminal.jpg's dark side, and its light


def write_themes(d):
    at.write(d)


def outputs():
    """{path in the theme: bytes}."""
    g = room(*at.WIDE)
    wide = opaque(g.small())
    files = {"otter.jpg": encode(wide, 84, True), "terminal.jpg": encode(night(), 95, True)}
    u = room(*at.UPRIGHT_ROOM)
    # On an upright screen the strip at the left covers more of this narrow picture (32 of 600 pixels are
    # 36 of its 675): up to there plain wall and ledge, and at the right the same.
    x = np.arange(u.a.shape[1]) / SS
    keep = np.clip((np.minimum(x, 675 - x) - 34) / 11, 0, 1)[None, :, None]
    plain = u.a[:, :1].copy()
    u.a[:] = plain + (u.a - plain) * keep
    files["upright.jpg"] = encode(opaque(u.small(1024 / H)), 84, True)
    # What the wide picture has at its left side, down to the 91% where GRUB ends the strip; 400 high,
    # since GRUB makes no picture smaller than it is.
    left = Image.fromarray(wide[:H * 91 // 100, 40:42]).resize((2, 400), Image.BOX)
    files |= {"wall-left.jpg": encode(np.asarray(left), 95, True), "wall-top.jpg": encode(np.asarray(left)[:2], 95, True)}
    files |= {name: encode(a) for name, a in pieces().items()}
    return files | box_files({
        "list": card("#FFFFFF", "#EADCC6", SHADE), "line": strip(100, 24, 9, "#FFD78C"),
        "count": strip(100, 32, 16, "#FFFFFF", "#F3B34E"),
        "scroll": {"c": strip(100, 24, 12, "#F1E6D4")["c"]}, "thumb": {"c": strip(100, 24, 12, "#C99A5B")["c"]}})
