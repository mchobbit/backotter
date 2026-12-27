"""The sizes of a GRUB design's menu: the end of its theme.txt and options.txt, from the comment
"# The menus" on (docs/design/plymouth.md, "GRUB theme"; golden-river's theme.txt explains the
arithmetic).  make-grub-art.py writes them after it has drawn a design's pictures, since they
repeat the pictures' sizes.  A design can place its rows elsewhere: ROWS_AT, the middle row's
centre, in per cent of the screen's height (GRUB takes whole numbers alone).
Python's standard library alone, so that test_grub_theme.py can compare on any machine.
"""

import math
import os
import struct

FIRST = "\n# The menus: one of them shows (written by stick/art/grub_menus.py)\n"
ROWS_AT = 43
FONT = '"GNU Unifont Regular 16"'
OFF = 32                                # what GRUB makes of a size of 0 or less (grub_pieces.py)

# The menu's entries as make-img.sh writes them, (picture, title), for the designs whose rows are
# pictures: the first screen's; Other Options'; and those that only UEFI has, after them.
FIRST_ROWS = (("restore", "Restore this PC"), ("backup", "Back up this PC"), ("options", "Other Options..."))
OPTION_ROWS = (("restore", "Restore this PC (serial console ttyS0)"),
               ("backup", "Back up this PC (serial console ttyS0)"),
               ("menu", "BackOtter menu"),
               ("menu", "BackOtter menu (safe graphics)"),
               ("menu", "BackOtter menu (serial console ttyS0)"),
               ("menu", "BackOtter menu (run from RAM)"),
               ("menu", "BackOtter menu (run from RAM, serial console ttyS0)"),
               ("look", "BackOtter rescue (dry run)"),
               ("reboot", "Reboot"))
UEFI_ROWS = (("chip", "UEFI firmware settings"), ("next", "Boot from next volume"))

# (lines from, to, columns from, to; the rows' and the key line's per cent).  None: no limit.
# A "to" is not quite sharp: for a few lines or columns more (beyond()) the menu stands as if the
# screen were smaller.  The next menu starts right after them, so there is always exactly one.
SIZES = ((400, 622, None, None, 50, 75),
         (627, 800, 790, None, 75, 100),
         (805, 1252, 790, None, 100, 100),
         (1270, None, 1336, None, 175, 175),
         # Upright and other narrow screens: as large as the width allows.
         (627, None, 480, 782, 50, 75),
         (1270, None, 790, 1314, 100, 100))
# The largest screen.  GRUB multiplies in 32 bits: a factor times a size must stay under 32768.
LINES, COLUMNS = 4320, 10240
# grub_pieces.py's CAP, the pill's round end, after which a row's words start, and ROW_LEFT.
PILL_END, ROW_LEFT = 46, 128
# At each scale: a row's step down, the pill itself, a row's picture, the key line's distance from the edge.
STEP = {50: 51, 75: 76, 100: 102, 175: 178}
PILL = {50: (298, 46), 75: (448, 69), 100: (598, 92), 175: (1048, 161)}
ICON = {50: (280, 32), 75: (420, 48), 100: (560, 64), 175: (980, 112)}
EDGE = {75: 9, 100: 16, 175: 28}


def beyond(lo, hi):
    """The factor for a "to", and the first size at which the menu is off."""
    for f in range(32767 // hi, 0, -1):
        off = hi + (hi - lo) // f + 1
        if f * off < 32768:
            return f, off


def canvases(lo, hi, largest):
    """The sizes, outermost first, of canvases one in the other: the innermost is as large as the
    screen from LO to HI, and OFF at most on any other (but see beyond())."""
    if lo is None:
        return []
    f, out = 32767 // largest, []
    if hi:                              # never more than OFF: a smaller number, a larger factor
        f, off = beyond(lo, hi)
        out = [f"{off}", f"-{f}00%+{(f + 1) * hi}"]
    n = 1
    while f ** n < lo:                  # each makes F of a line that is missing to LO
        n += 1
    return out + [f"{f}00%-{(f - 1) * lo}"] * n


def png_size(d, name):
    with open(os.path.join(d, name), "rb") as f:
        return struct.unpack(">II", f.read(24)[16:])


def boot_menu(indent, left, top, width, height, style, item, spacing, icon):
    # GRUB takes scrollbar_left_pad (2 by default) from a menu's width without a scrollbar too.
    pad = " " * indent
    return "".join([f"{pad}+ boot_menu {{\n"] + [f"{pad}    {k} = {v}\n" for k, v in (
        ("left", left), ("top", top), ("width", width), ("height", height), ("item_font", FONT),
        ("selected_item_pixmap_style", f'"{style}_*.png"'), ("item_height", item), ("item_spacing", spacing),
        ("item_padding", 0), ("icon_width", icon[0]), ("icon_height", icon[1]), ("item_icon_space", 10000),
        ("scrollbar", "false"), ("scrollbar_left_pad", 0))] + [f"{pad}}}\n"])


def rows(d, scale, indent, at):
    """The three rows, in a canvas that ends where the pill's picture does."""
    width, item = png_size(d, f"pill{scale}_e.png")
    (pill, _), icon, spacing = PILL[scale], ICON[scale], STEP[scale] - item
    height = 3 * item + 2 * spacing
    up = height // 2 + (1 if scale < 100 else 2)
    # The row's picture has ROW_LEFT blank columns; the menu starts so far left that it fits the pill.
    whole = width + ROW_LEFT * scale // 100 - math.ceil((width - pill) / 2 + PILL_END * scale / 100)
    pad = " " * indent
    return (f"{pad}+ canvas {{ left = 0 top = 0 width = 50%+{width // 2 - 1} height = 100%\n"
            + boot_menu(indent + 4, f"100%-{whole}", f"{at}%-{up}", whole, height, f"pill{scale}", item, spacing, icon)
            + f"{pad}}}\n")


def key_line(d, name, scale, indent):
    width, height = png_size(d, f"{name}{scale}_w.png")
    below = height + EDGE[scale]
    return boot_menu(indent, f"50%-{(width - OFF) // 2 + OFF}", f"100%-{below}", width, below, f"{name}{scale}", height, 0, (1, 1))


def name(what, lo, hi):
    return "" if lo is None else f"{lo} to {hi} {what}" if hi else f"{lo} {what} and more"


def blocks(d, theme, at=ROWS_AT):
    out = FIRST
    for top, bottom, left, right, scale, keys in SIZES:
        high, wide = canvases(top, bottom, LINES), canvases(left, right, COLUMNS)
        n = max(len(high), len(wide))
        high, wide = (["100%"] * (n - len(c)) + c for c in (high, wide))
        out += f"\n# {', '.join(filter(None, (name('lines', top, bottom), name('columns', left, right))))}\n"
        out += "".join(f"{' ' * 4 * i}+ canvas {{ left = 0 top = 0 width = {w} height = {h}\n"
                       for i, (w, h) in enumerate(zip(wide, high)))
        out += (rows(d, scale, 4 * n, at) + key_line(d, "keys", keys, 4 * n) if theme == "theme.txt"
                else key_line(d, "keys-other", keys, 4 * n))
        out += "".join(f"{' ' * 4 * i}}}\n" for i in reversed(range(n)))
    return out


def with_blocks(d, theme, at=ROWS_AT):
    """The theme file of the design in directory D with its blocks as they should be."""
    with open(os.path.join(d, theme), encoding="utf-8") as f:
        return f.read().split(FIRST)[0].rstrip("\n") + "\n" + blocks(d, theme, at)


def write(d, at=ROWS_AT):
    for theme in ("theme.txt", "options.txt"):
        text = with_blocks(d, theme, at)
        with open(os.path.join(d, theme), "w", encoding="utf-8") as f:
            f.write(text)
