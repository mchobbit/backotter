#!/usr/bin/env python3
"""Check BackOtter's GRUB designs before they go into an image (docs/design/plymouth.md, "GRUB theme").

Usage: check-theme.py DIR...    exit 1, with a line for each fault, when a design is incomplete
                                or GRUB couldn't read it; make-img.sh stops on that

A missing or bad picture is not silent in GRUB: an error and a wait of 10 s at every menu
level.  Each DIR must hold theme.txt and options.txt, every picture these name, one icon for
each entry of the first screen, and terminal.jpg (the background of GRUB's text window).
A picture must be one that GRUB's own readers take: a PNG with 8-bit RGB or RGBA, not
interlaced (png.c), or a baseline 8-bit JPEG in three colours (jpeg.c).  A "NAME_*.png"
pattern is a box of up to nine pieces: GRUB skips missing ones (gfxmenu/widget-box.c), so a
box needs one piece at least, and every piece there must load.  The only font a theme may name
is the one that Secure Boot allows.  Python's standard library alone.
"""

import os
import re
import struct
import sys

PIECES = ("nw", "n", "ne", "w", "c", "e", "sw", "s", "se")
CLASSES = ("restore", "backup", "options")      # make-img.sh's --class of the first screen's entries
FONT = "GNU Unifont Regular 16"


def png_fault(data):
    if data[12:16] != b"IHDR" or len(data) < 33:
        return "not a PNG"
    w, h, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", data[16:29])
    if not w or not h or depth != 8 or colour not in (2, 6) or interlace:
        return (f"{w}x{h}, depth {depth}, colour type {colour}, interlace {interlace}: "
                "GRUB wants 8-bit RGB or RGBA, not interlaced")
    return ""


def jpeg_fault(data):
    at = 2
    while at + 4 <= len(data) and data[at] == 0xFF:
        kind, size = data[at + 1], struct.unpack(">H", data[at + 2:at + 4])[0]
        if 0xC0 <= kind <= 0xCF and kind not in (0xC4, 0xC8, 0xCC):       # a frame's header
            depth, h, w, n = struct.unpack(">BHHB", data[at + 4:at + 10])
            sampling = [data[at + 11 + 3 * i] for i in range(n)]
            if (kind != 0xC0 or depth != 8 or n != 3 or not w or not h
                    or sampling[0] not in (0x11, 0x21, 0x12, 0x22) or sampling[1:] != [0x11, 0x11]):
                return (f"frame type {kind:#x}, {w}x{h}, depth {depth}, {n} colours, sampling "
                        f"{[hex(s) for s in sampling]}: GRUB wants a baseline 8-bit JPEG in three colours")
            return ""
        at += 2 + size
    return "a JPEG without a frame"


def picture_fault(path):
    """What keeps GRUB from reading the picture at PATH, "" when nothing does."""
    try:
        with open(path, "rb") as f:
            data = f.read()
    except OSError as e:
        return e.strerror
    if path.endswith(".png"):
        return png_fault(data) if data[:8] == b"\x89PNG\r\n\x1a\n" else "not a PNG"
    return jpeg_fault(data) if data[:2] == b"\xff\xd8" else "not a JPEG"


def named(text):
    """The pictures and the fonts a theme file's TEXT names.  GRUB takes a value quoted or bare
    ("file = logo.png"): both count.  Comment lines go first, and quoted strings before the bare
    match, so that neither a comment nor the words inside a string name a file."""
    text = re.sub(r"(?m)^[ \t]*#.*$", "", text)
    files = re.findall(r'"([^"\s]*\.(?:png|jpg))"', text)
    files += re.findall(r'[=:][ \t]*([^\s"{};]+\.(?:png|jpg))(?=[\s};]|$)', re.sub(r'"[^"]*"', '""', text))
    return files, re.findall(r'font[ \t]*[=:][ \t]*"([^"]*)"', text)


def faults(d):
    want, bad = {"terminal.jpg"} | {f"icons/{c}.png" for c in CLASSES}, []
    if not re.fullmatch(r"[a-z0-9-]+", os.path.basename(d.rstrip("/"))):
        bad.append("its name isn't of a-z, 0-9 and - alone")
    for theme in ("theme.txt", "options.txt"):
        try:
            with open(os.path.join(d, theme), encoding="utf-8") as f:
                files, fonts = named(f.read())
        except OSError as e:
            bad.append(f"{theme}: {e.strerror}")
            continue
        if not files:
            bad.append(f"{theme} names no picture")
        bad += [f"{theme}: the font {x!r}, not {FONT!r}" for x in sorted(set(fonts)) if x != FONT]
        for n in sorted(set(files)):
            if "/" in n or n.count("*") > 1:
                bad.append(f"{theme}: {n}: not a plain file name or one NAME_*.png pattern")
            elif "*" in n:
                there = [p for p in (n.replace("*", x) for x in PIECES) if os.path.isfile(os.path.join(d, p))]
                if not there:
                    bad.append(f"{theme}: {n}: no piece of it")
                want.update(there)
            else:
                want.add(n)
    return bad + [f"{n}: {x}" for n in sorted(want) if (x := picture_fault(os.path.join(d, n)))]


def main(argv):
    if not argv:
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        return 2
    bad = [f"{os.path.basename(d.rstrip('/'))}: {x}" for d in argv for x in faults(d)]
    for b in bad:
        print(f"check-theme.py: {b}", file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
