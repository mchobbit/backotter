"""Where everything stands in the GRUB design "Origami", and its theme files, all of which this
module writes (docs/design/plymouth.md, "GRUB theme").  origami.py draws the pictures to these
sizes.  Python's standard library alone, so that test_grub_theme.py can compare on any machine.
What is the same as in Hello comes from hello_layout.py.

The screen.  GRUB scales the desktop picture to the screen's width and cuts it above and below
("crop"; the picture is as tall as a 9:16 screen).  So every screen from 16:9 to 9:16 shows the
whole otter, in its middle.  The menu is above the otter, its middle in the screen's middle.

The sizes.  Each picture with words is drawn for every size it shows at.  A size is on from some
number of lines and columns on, which GRUB works out exactly (grub_menus.canvases); so a large
screen has several sizes on.  The largest comes first in the file, so it is painted last, and its
plate, a sheet of plain ground from the top of the screen down to the menu's end, hides the
smaller ones.  No size needs an upper end, so no screen falls between two sizes, and each picture
is named, and loaded, once in a file (Other Options' larger sizes, twice).
A size that is off is the screen's first line or its first column (hello_layout.GATE).  Plain
ground covers the line, and the column down to COVER_H, under the folded corners.  At a few
heights and widths, none that screens have, it is up to 31 lines, which that ground covers too,
or up to 31 columns, which show.

Fast.  All pictures but the selection, the key line, the corners and the shadow are opaque PNGs
with a palette: GRUB unpacks one byte a point, not four.  Words can be opaque because the ground
is one flat colour.  The selection is over the words, not under them: nearly white, a little
opaque, which leaves white words white.
"""

import os

from grub_menus import FIRST_ROWS, OFF, OPTION_ROWS, UEFI_ROWS, png_size
from hello_layout import GLOW, image, plus, px, selection, switch

GROUND, SHEET = "#2C2F39", "#3A3E4B"
# The desktop pictures, first.png and options.png: a 16:9 screen shows y 0 to 1080.
WIDTH, HEIGHT, TOP = 1920, 3414, -1167
# The otter's place in them; at 0 its head is OTTER_HEAD (left, top, right), its eyes begin at OTTER_EYES (left, top).
OTTER_X, OPTIONS_X = 0, -307
OTTER_HEAD, OTTER_EYES = (478, 632, 792), (540, 690)

SCALES = (200, 133, 100, 75, 50)
# In design pixels, from the menu's middle and its top.
ROW, STEP, SLIM, SLIM_STEP = 92, 100, 48, 52         # the steps are whole pixels at 50 and 75 per cent, or the bar would drift
ROW_W, SHEET_W = 560, 640
ROWS_Y, OPTIONS_Y, PAD = 166, 84, 12
MENU_H = ROWS_Y + 2 * STEP + ROW


def sheet_height(rows):
    return OPTIONS_Y + rows * SLIM_STEP + PAD


MARGIN = 24                             # round the sheet, for its shadow
PLACES = {
    "name": (-214, 0, 428, 128),
    "rows": (-256, ROWS_Y + 2, 500, 2 * STEP + ROW - 4),
    "title": (-SHEET_W // 2, 0, 330, OPTIONS_Y - 6),
    "tools": (-SHEET_W // 2 + 14, OPTIONS_Y, 606, 9 * SLIM_STEP - 4),
    "firmware": (-SHEET_W // 2 + 14, OPTIONS_Y + 9 * SLIM_STEP, 370, 2 * SLIM_STEP - 4),
}
BAR = ROW_W + 2 * GLOW, ROW + 2 * GLOW
SLIM_BAR = SHEET_W, SLIM + 2 * GLOW
KEYS_H, KEYS_AT = 56, 96                # the key line with its shadow, and its middle in the screen

# Lines and columns from which a size is on; its per cent; its top.  Largest first.
MENUS = ((1790, 1500, 200, "24%-396"), (1268, 1040, 133, "35%-404"), (871, 780, 100, "19%-131"), (704, None, 75, "14%-54"),
         (400, None, 50, "10%-15"))
# Other Options...: the sheet is right of the otter's face, or above it on upright screens.
OPTIONS = ((1790, 2550, 200, "16%-238"), (3000, 1500, 200, "16%-238"), (1268, 1680, 133, "18%-194"), (2000, 1060, 133, "18%-194"),
           (871, 1270, 100, "18%-123"), (1580, 800, 100, "18%-123"), (627, 940, 75, "4%+8"), (1000, 700, 75, "4%+8"),
           (400, None, 50, "7%+0"))
KEYS = (1790, 1500, 200), (1268, 1040, 133), (871, 780, 100), (400, None, 75)
CAP = 2600                              # no menu but the largest reckons with more lines: its plate must cover them

# How far down plain ground covers the first column.  It ends above the hills, or it would be a dark line
# over them.  Below it no size that is off shows on the first screen and in the plain list (a key line's
# first column is transparent), nor in Other Options on usual screens of 4:3 and wider.  On narrower ones
# the first column of a larger sheet, in the sheet's grey, shows from here to that sheet's end.
COVER_H = "50%+90"

# The folded corners above, on top of everything: columns from, name, width.  Both are as high, but the large
# one is at least its picture's 142 lines, and off it is a column that long: so its first column is transparent.
FOLDS, FOLD_H = ((1700, "large", "12%+6"), (None, "small", "8%+60")), "7%+84"
FOLD_SIZES = {"large": (210, 142), "small": (108, 105)}

HEAD = f'''title-text: ""
desktop-image: "%s"
desktop-image-scale-method: "crop"
desktop-color: "{GROUND}"
title-font: "GNU Unifont Regular 16"
message-font: "GNU Unifont Regular 16"
message-color: "#FFFFFF"
message-bg-color: "{GROUND}"
terminal-font: "GNU Unifont Regular 16"
terminal-left: "0"
terminal-top: "0"
terminal-width: "100%%"
terminal-height: "100%%"
terminal-border: "0"

# The countdown, a tab at the top of the screen: hidden until GRUB counts down (a release image waits
# with no timeout).  GRUB draws its two ends beside its width, so it is 232 wide.
+ progress_bar {{
    id = "__timeout__"
    left = 50%%-116
    top = 0
    width = 200
    height = 26
    font = "GNU Unifont Regular 16"
    text_color = "#2B2417"
    bar_style = "count_*.png"
    text = "Starting in %%d s"
}}
'''
ABOUT = {
    "theme.txt": '''# BackOtter's GRUB theme "Origami", the first screen (docs/design/plymouth.md, "GRUB theme").
# Installed as /boot/grub/themes/origami/ on the ISO tree by make-img.sh; amd64 only.  All of this
# file is written by stick/art/origami_layout.py, whose comments explain it; the pictures come from
# stick/art/origami.py.  "make-grub-art.py origami" does both: don't edit them here.
#
# The rows' words are pictures, drawn for these titles.  make-img.sh stops when its menu has
# other rows:
''',
    "options-": '''# BackOtter's GRUB theme "Origami", "Other Options..." with %s
# (theme.txt's comment first).  The rows' words are pictures, drawn for these titles.  When the
# menu that make-img.sh writes has other rows, it leaves this file out of the image, and the
# menu takes options.txt, which shows the entries' own titles:
''',
    "options.txt": '''# BackOtter's GRUB theme "Origami", a plain list (theme.txt's comment first): the entries' own
# titles in GRUB's font.  For "Other Options..." when options-efi.txt or options-pc.txt isn't
# in the image.
''',
}
# Its sheet holds 11 rows of 24 pixels, on 640x480 too; the scrollbar comes only with more.
PLAIN = '''
+ boot_menu {
    left = 50%-256
    top = 12%-22
    width = 512
    height = 330
    menu_pixmap_style = "list_*.png"
    item_font = "GNU Unifont Regular 16"
    selected_item_font = "GNU Unifont Regular 16"
    item_color = "#FFFFFF"
    selected_item_color = "#2B2417"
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
MIDDLE = "50%+0"


def picture(what, scale, top, indent):
    """The picture WHAT in the menu whose top is TOP."""
    x, y, _, _ = PLACES[what]
    return image(f"{what}{scale}.png", plus(MIDDLE, px(x, scale)), plus(top, px(y, scale)), indent)


def flat(file, scale, top, x, y, w, h, indent):
    """A picture of the menu stretched to a place in design pixels."""
    return image(file, plus(MIDDLE, px(x, scale)), plus(top, px(y, scale)), indent, (px(w, scale), px(h, scale)))


def plate(scale, top, width, height, indent):
    """Plain ground from the top of the screen to HEIGHT design pixels below TOP, over the smaller menus."""
    return image("ground.png", plus(MIDDLE, -px(width / 2, scale)), "0", indent, (px(width, scale), plus(top, px(height, scale))))


def capped(inner, scale):
    if scale == SCALES[0]:
        return inner
    return lambda at: f"{' ' * at}+ canvas {{ left = 0 top = 0 width = 100% height = {CAP}\n" + inner(at + 4) + f"{' ' * at}}}\n"


def first_screen(d, scale, top, at):
    return (selection(d, "bar", scale, 3, -ROW_W / 2, ROWS_Y, STEP, MIDDLE, top, at)
            + picture("rows", scale, top, at) + picture("name", scale, top, at) + plate(scale, top, BAR[0], MENU_H, at))


def options(d, scale, top, at, efi):
    rows = len(OPTION_ROWS) + len(UEFI_ROWS) * efi
    high = sheet_height(rows)
    return (selection(d, "slim", scale, rows, -SHEET_W / 2 + GLOW, OPTIONS_Y, SLIM_STEP, MIDDLE, top, at)
            + picture("title", scale, top, at) + picture("tools", scale, top, at) + (picture("firmware", scale, top, at) if efi else "")
            + flat("sheet.png", scale, top, -SHEET_W / 2, 0, SHEET_W, high, at)
            + flat("sheet-shade.png", scale, top, -SHEET_W / 2 - MARGIN, -MARGIN, SHEET_W + 2 * MARGIN, high + 3 * MARGIN, at)
            + plate(scale, top, SHEET_W + 2 * MARGIN, 60, at))


def key_line(d, words, scale, at):
    width, height = png_size(d, f"{words}{scale}.png")
    return image(f"{words}{scale}.png", f"50%-{width // 2}", f"{KEYS_AT}%-{height // 2 + 1}", at)


def right_edge(width):
    """Where a picture WIDTH ("P%+N") wide stands at the screen's right side."""
    share, more = width.split("%")
    return f"{100 - int(share)}%-{int(more)}"


def theme(d, file):
    """The text of the theme file FILE of the design in the directory D."""
    kind = file.removesuffix(".txt")
    titles = {"theme": FIRST_ROWS, "options-efi": OPTION_ROWS + UEFI_ROWS, "options-pc": OPTION_ROWS}.get(kind, ())
    about = (ABOUT["options-"] % {"options-efi": "UEFI's rows", "options-pc": "a BIOS PC's rows"}[kind]
             if kind.startswith("options-") else ABOUT[file])
    out = about + "".join(f"# row: {title}\n" for _, title in titles) + "\n"
    out += HEAD % ("first.png" if kind == "theme" else "options.png")
    if kind == "options":
        out += PLAIN
    out += "\n# The folded corners above, the larger ones over the smaller.\n"
    for columns, name, wide in FOLDS:
        def folds(at):
            return "".join(image(f"fold-{side}-{name}.png", left, "0", at, (width, FOLD_H)) for side, left, width in (
                ("left", "0", wide), ("right", right_edge(wide), plus(wide, 2))))
        out += switch((None, None, columns, None), folds, True) if columns else folds(0)
    out += "\n# Over the lines and the column that a size which is off still shows.\n"
    out += image("ground.png", "0", "0", 0, ("100%", OFF)) + image("ground.png", "0", "0", 0, (1, COVER_H))
    out += "\n# The key line, and the menu, in each size.  What comes first is painted on top.\n"
    for lines, columns, scale in KEYS:
        out += switch((lines, None, columns, None),
                      lambda at: key_line(d, "keys" if kind == "theme" else "keys-other", scale, at), True)
    for lines, columns, scale, top in {"theme": MENUS, "options": ()}.get(kind, OPTIONS):
        def inner(at):
            return first_screen(d, scale, top, at) if kind == "theme" else options(d, scale, top, at, kind == "options-efi")
        out += switch((lines, None, columns, None), capped(inner, scale), True)
    return out


FILES = ("theme.txt", "options.txt", "options-efi.txt", "options-pc.txt")
MARK = "drawn-rows.txt", """This file tells GRUB's menu and check-theme.py that the first screen's rows are pictures in
theme.txt, so that the design needs no icons/ directory.  (origami_layout.py writes it.)
"""


def write(d):
    for file, text in [(f, theme(d, f)) for f in FILES] + [MARK]:
        with open(os.path.join(d, file), "w", encoding="utf-8") as f:
            f.write(text)
