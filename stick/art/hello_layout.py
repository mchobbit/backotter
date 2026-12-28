"""Where everything stands in the GRUB design "Hello", and its theme files, all of which this
module writes (docs/design/plymouth.md, "GRUB theme").  hello.py draws the pictures to these
sizes.  Python's standard library alone, so that test_grub_theme.py can compare on any machine.

GRUB scales no words well, so every picture with words is drawn for each size it shows at, and
grub_menus.py's canvases let one size show.  The words are plain "image"s, which GRUB doesn't
draw again after an arrow key; only the honey bar and the key line are menus.  Of a menu that is
off, GRUB still draws 32 lines or 32 columns, its pictures squeezed into them.  Those lie at the
screen's top or left side, where every menu that is on leaves 32 pixels free, and two strips
of plain wall cover them (COVERS): the wall is one colour from left to right for that.  The left
strip ends at the ledge, where only a key line can show, and a key line begins with 32 blank
columns.
"""

import os

import grub_menus
from grub_menus import FIRST_ROWS, FONT, OFF, OPTION_ROWS, UEFI_ROWS, boot_menu, canvases, name, png_size

# The otter in otter.jpg and in upright.jpg, both 1080 high: the picture's left and right side, its
# head's middle, its size (hello.py).  At size 1 its eyes begin 211 left of that middle, its head
# ends 310 above it, its eyes 104, and its paws are PAWS wide from PAW_X on; the ledge begins at LEDGE.
WIDE, UPRIGHT_ROOM = (-300, 2220, 1420, 602, 1.10), (0, 675, 337.5, 758, .64)
EYES, CROWN, BROWS, PAW_X, PAWS, LEDGE = -211, -310, -104, -455, 230, 984

SCALES = (50, 75, 100, 133, 200)
# The cards and their shadows are drawn at these sizes alone, and GRUB stretches them to the others:
# fewer pixels to load, and a white edge and a shadow stay smooth.  Two pictures, or GRUB would mix
# the shadow's brown into the edge.
STRETCHED = {"card": 50, "efi": 50, "pc": 50, "card-shade": 25, "efi-shade": 25, "pc-shade": 25}
SMALL_KEYS = 60                         # the key line where a paw is near (640x480): without "e" and "c"

# In design pixels, from the card's left edge and the top of the name: (x, y, width, height).
CARD_W, PAD, MARGIN = 640, 14, 24       # MARGIN: room for shadows, on every side of the card
ROW, STEP = 108, 116                    # a row of the first screen, and from one to the next
SLIM, SLIM_STEP = 54, 56                # the same in Other Options
CARD_Y, OPTIONS_Y, PAD_Y = 338, 80, 12
GLOW = 14                               # round a selection bar


def card_height(rows):
    return rows * SLIM_STEP - (SLIM_STEP - SLIM) + 2 * PAD_Y if rows > 3 else rows * STEP - (STEP - ROW) + 2 * PAD


PLACES = {
    "hello": (0, 0, 480, 300),
    "card": (0, CARD_Y, CARD_W, card_height(3)),
    "rows": (30, CARD_Y + 30, 576, 312),
    "title": (0, 0, 420, 72),
    "efi": (0, OPTIONS_Y, CARD_W, card_height(11)),
    "pc": (0, OPTIONS_Y, CARD_W, card_height(9)),
    "tools": (10, OPTIONS_Y + PAD_Y, 622, 9 * SLIM_STEP),
    "firmware": (10, OPTIONS_Y + PAD_Y + 9 * SLIM_STEP, 622, 2 * SLIM_STEP),
}
PLACES |= {f"{n}-shade": (x - MARGIN, y - MARGIN, w + 2 * MARGIN, h + 3 * MARGIN)
           for n, (x, y, w, h) in PLACES.items() if n in STRETCHED}
BAR = CARD_W - 2 * PAD + 2 * GLOW, ROW + 2 * GLOW
SLIM_BAR = CARD_W - 2 * PAD_Y + 2 * GLOW, SLIM + 2 * GLOW

# Lines from, to, columns from, to (None: no limit), the menu's per cent, the key line's, the card's
# left edge and the name's top in the screen, the key line's middle (no per cent: KEY_LINES has it).  A "to" isn't quite sharp
# (grub_menus.py, beyond()): the next starts right after it.  The card and its shadow keep OFF
# pixels from the left side, the name from the top.
LEFT = "10%-28"
MENUS = (
    (400, 622, None, None, 50, SMALL_KEYS, "10%-15", "32%-121", 95),
    (627, 864, 798, None, 75, 75, LEFT, "26%-131", 95),
    (871, 1252, 798, 1258, 75, SMALL_KEYS, LEFT, "30%-170", 95),
    (871, 1252, 1277, None, 100, 100, "12%-97", "30%-217", 95),
    (1268, 1700, 1310, None, 133, None, "9%-50", "30%-298", None),
    (1723, None, 2534, None, 200, 200, "14%-272", "30%-448", 95),
    # Upright screens: in the middle, above the otter.
    (627, None, 480, 790, 50, 75, "50%-160", "3%+14", 97),
    (1268, 1700, 798, 1290, 75, 75, "50%-240", "3%+10", 97),
    (1723, None, 798, 2400, 100, None, "50%-320", "3%+0", None),
)
# Where the upright picture covers the wide one.  Switched off it is one line or one column of plain
# wall and ledge (GATE), which the wide picture has there too.
UPRIGHT = (627, None, 480, 790), (1268, None, 798, 1290), (1723, None, 1310, 1700), (2450, None, 1751, 2400)
# Key lines on their own, where one menu needs two: lines and columns as in MENUS, the per cent, the left
# edge, the middle.  In the wide picture they end left of the paw, on nearly square screens too; in the
# upright one they are below the paws.  They end where the menu they belong to does, or where the next key
# line begins (beyond()).
KEY_LINES = (
    (1268, 1700, 1310, 1700, 100, "9%-50", 95),
    (1268, 1700, 1721, None, 133, "9%-50", 95),
    (1723, None, 798, 1700, 100, "50%-320", 97),
    (2450, None, 1751, 2473, 100, "50%-320", 97),
    (1723, 2398, 1751, 2473, 100, "9%+0", 95),
)
GATE = "left = 0 top = 0 width = 200%-63 height = 200%-63"

COVERS = ("wall-top.jpg", ("100%", OFF)), ("wall-left.jpg", (OFF, "91%+1"))

HEAD = '''title-text: ""
desktop-image: "otter.jpg"
desktop-image-scale-method: "crop"
desktop-color: "#FBF5EA"
title-font: "GNU Unifont Regular 16"
message-font: "GNU Unifont Regular 16"
message-color: "#33231A"
message-bg-color: "#FFFFFF"
terminal-font: "GNU Unifont Regular 16"
terminal-left: "0"
terminal-top: "0"
terminal-width: "100%"
terminal-height: "100%"
terminal-border: "0"

# The countdown: hidden until GRUB counts down (a release image waits with no timeout).  GRUB draws
# the plate's two round ends beside its width, so it is 232 wide.
+ progress_bar {
    id = "__timeout__"
    left = 100%-248
    top = 16
    width = 200
    height = 32
    font = "GNU Unifont Regular 16"
    text_color = "#33231A"
    bar_style = "count_*.png"
    text = "Starting in %d s"
}
'''
ABOUT = {
    "theme.txt": '''# BackOtter's GRUB theme "Hello", the first screen (docs/design/plymouth.md, "GRUB theme").
# Installed as /boot/grub/themes/hello/ on the ISO tree by make-img.sh; amd64 only.  All of this
# file is written by stick/art/hello_layout.py, whose comments explain it; the pictures come from
# stick/art/hello.py.  "make-grub-art.py hello" does both: don't edit them here.
#
# The rows' words are pictures, drawn for these titles; an entry's own title, which the serial
# line and the plain menu show, is moved out of the screen.  make-img.sh stops when its menu
# has other rows:
''',
    "options-": '''# BackOtter's GRUB theme "Hello", "Other Options..." with %s
# (theme.txt's comment first).  The rows' words are pictures, drawn for these titles.  When the
# menu that make-img.sh writes has other rows, it leaves this file out of the image, and the
# menu takes options.txt, which shows the entries' own titles:
''',
    "options.txt": '''# BackOtter's GRUB theme "Hello", a plain list (theme.txt's comment first): the entries' own
# titles in GRUB's font.  For "Other Options..." when options-efi.txt or options-pc.txt isn't
# in the image.
''',
}
# Its card holds 11 rows of 24 pixels, on 640x480 too; the scrollbar comes only with more.
PLAIN = '''
+ boot_menu {
    left = 10%-54
    top = 12%-30
    width = 512
    height = 330
    menu_pixmap_style = "list_*.png"
    item_font = "GNU Unifont Regular 16"
    selected_item_font = "GNU Unifont Regular 16"
    item_color = "#33231A"
    selected_item_color = "#33231A"
    selected_item_pixmap_style = "line_*.png"
    item_height = 22
    item_spacing = 2
    item_padding = 0
    icon_width = 1
    icon_height = 1
    item_icon_space = 0
    scrollbar = true
    scrollbar_slice = "center"
    scrollbar_width = 6
    scrollbar_left_pad = 6
    scrollbar_frame = "scroll_*.png"
    scrollbar_thumb = "thumb_*.png"
}
'''


def px(v, scale):
    """V design pixels at SCALE per cent."""
    return int(v * scale / 100 + (.5 if v >= 0 else -.5))


def plus(place, n):
    """The "P%+N" value PLACE and N pixels more."""
    share, more = place.split("%")
    return f"{share}%{int(more) + n:+d}"


def image(file, left, top, indent, size=None):
    """A picture at LEFT, TOP: as large as it is drawn, or stretched to SIZE."""
    pad = " " * indent
    size = f"{pad}    width = {size[0]}\n{pad}    height = {size[1]}\n" if size else ""
    return f'{pad}+ image {{\n{pad}    file = "{file}"\n{pad}    left = {left}\n{pad}    top = {top}\n{size}{pad}}}\n'


def picture(what, scale, left, top, indent):
    x, y, w, h = PLACES[what]
    drawn = STRETCHED.get(what, scale)
    return image(f"{what}{drawn}.png", plus(left, px(x, scale)), plus(top, px(y, scale)), indent,
                 None if drawn == scale else (px(w, scale), px(h, scale)))


def selection(d, style, scale, rows, x, y, step, left, top, indent):
    """The bar behind the selected row, the first one's at X, Y.  Its menu is in a canvas that ends
    where the bar does: GRUB would make it as wide as item_icon_space asks (list_get_minimal_size)."""
    width, item = png_size(d, f"{style}{scale}_e.png")
    x, y, step = px(x - GLOW, scale), px(y - GLOW, scale), px(step, scale)
    pad = " " * indent
    return (f"{pad}+ canvas {{ left = 0 top = 0 width = {plus(left, x + width)} height = 100%\n"
            + boot_menu(indent + 4, f"100%-{width}", plus(top, y), width, rows * step + item - step, f"{style}{scale}", item,
                        step - item, (1, 1))
            + f"{pad}}}\n")


def switch(where, inner, gate=False):
    """INNER(indent) on the screens WHERE (lines from, to, columns from, to) alone."""
    top, bottom, left, right = where
    high, wide = canvases(top, bottom, grub_menus.LINES), canvases(left, right, grub_menus.COLUMNS)
    n = max(len(high), len(wide))
    high, wide = (["100%"] * (n - len(c)) + c for c in (high, wide))
    out = f"\n# {', '.join(filter(None, (name('lines', top, bottom), name('columns', left, right))))}\n"
    out += "".join(f"{' ' * 4 * i}+ canvas {{ left = 0 top = 0 width = {w} height = {h}\n" for i, (w, h) in enumerate(zip(wide, high)))
    if gate:
        out += f"{' ' * 4 * n}+ canvas {{ {GATE}\n"
        n += 1
    return out + inner(4 * n) + "".join(f"{' ' * 4 * i}}}\n" for i in reversed(range(n)))


def key_line(d, what, scale, left, middle, indent):
    width, height = png_size(d, f"{what}{scale}_w.png")
    if left.startswith("50%"):
        left = f"50%-{(width - OFF) // 2}"
    # Far-apart rows: one at most in the menu, so that the key line stays where it is.
    more = px(6, scale) if middle == 95 else 0          # 95% and 6 more: the middle of the ledge
    return boot_menu(indent, plus(left, -OFF), f"{middle}%{more - height // 2:+d}", width, height, f"{what}{scale}", height, 2000,
                     (1, 1))


def theme(d, file):
    """The text of the theme file FILE of the design in the directory D."""
    kind = file.removesuffix(".txt")
    titles = {"theme": FIRST_ROWS, "options-efi": OPTION_ROWS + UEFI_ROWS, "options-pc": OPTION_ROWS}.get(kind, ())
    about = (ABOUT["options-"] % {"options-efi": "UEFI's rows", "options-pc": "a BIOS PC's rows"}[kind]
             if kind.startswith("options-") else ABOUT[file])
    out = about + "".join(f"# row: {title}\n" for _, title in titles) + "\n" + HEAD
    if kind == "options":
        out += PLAIN
    out += "\n# Over what a menu that is switched off still shows.\n" + "".join(image(f, "0", "0", 0, size) for f, size in COVERS)
    out += "\n# The menu in each size, of which one shows.  What comes first is painted on top.\n"
    words = "keys" if kind == "theme" else "keys-other"
    for *where, scale, keys, left, top, middle in MENUS:
        def inner(at):
            line = key_line(d, words, keys, left, middle, at) if keys else ""
            if kind == "theme":
                return (picture("rows", scale, left, top, at)
                        + selection(d, "bar", scale, 3, PAD, CARD_Y + PAD, STEP, left, top, at)
                        + picture("hello", scale, left, top, at) + picture("card", scale, left, top, at)
                        + picture("card-shade", scale, left, top, at) + line)
            if kind == "options":
                return line
            card = kind.removeprefix("options-")
            return (picture("tools", scale, left, top, at)
                    + (picture("firmware", scale, left, top, at) if kind == "options-efi" else "")
                    + selection(d, "slim", scale, len(titles), PAD_Y, OPTIONS_Y + PAD_Y, SLIM_STEP, left, top, at)
                    + picture("title", scale, left, top, at) + picture(card, scale, left, top, at)
                    + picture(f"{card}-shade", scale, left, top, at) + line)
        out += switch(where, inner)
    for *where, keys, left, middle in KEY_LINES:
        out += switch(where, lambda at: key_line(d, words, keys, left, middle, at))
    out += "\n# The otter below the menu, on upright screens.  Stretched to the screen: nearly all are 10:16 or 9:16.\n"
    for where in UPRIGHT:
        out += switch(where, lambda at: image("upright.jpg", "0", "0", at, ("100%", "100%")), True)
    return out


FILES = ("theme.txt", "options.txt", "options-efi.txt", "options-pc.txt")
MARK = "drawn-rows.txt", """This file tells GRUB's menu and check-theme.py that the first screen's rows are pictures in
theme.txt, so that the design needs no icons/ directory.  (hello_layout.py writes it.)
"""


def write(d):
    for file, text in [(f, theme(d, f)) for f in FILES] + [MARK]:
        with open(os.path.join(d, file), "w", encoding="utf-8") as f:
            f.write(text)
