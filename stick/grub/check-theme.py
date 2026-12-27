#!/usr/bin/env python3
"""Check BackOtter's GRUB designs before they go into an image (docs/design/plymouth.md, "GRUB theme").

Usage: check-theme.py DIR...    exit 1, with a line for each fault, when a design is incomplete
                                or GRUB couldn't read it; make-img.sh stops on that
       check-theme.py --rows GRUB_CFG DIR...
                                print the options-*.txt files, as DESIGN/FILE, whose rows aren't
                                the ones in the menu GRUB_CFG: make-img.sh leaves them out.
                                Exit 3 when a theme.txt's rows aren't: it stops on that

A missing or bad picture is not silent in GRUB: an error and a wait of 10 s at every menu
level.  Each DIR must hold theme.txt and options.txt, every picture these name, and
terminal.jpg (the background of GRUB's text window); and icons/ with one picture for each
entry of the first screen, unless it has the file drawn-rows.txt: then its theme.txt has the
rows' words in other pictures (make-img.sh's menu looks for the same file).  Such a theme says which titles it shows, one "# row: TITLE" line each, since GRUB can't show
that a title has changed; options-efi.txt and options-pc.txt, which are optional, must too.
A picture must be one that GRUB's own readers take: a PNG with 8-bit RGB, RGBA or a palette without
transparent colours, not interlaced (png.c), or a baseline 8-bit JPEG in three colours (jpeg.c).  A "NAME_*.png"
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
DRAWN_ROWS = "drawn-rows.txt"
OTHER_ROWS = 3                                  # --rows' exit code; Python's own for a crash is 1
ROW_THEMES = {"options-efi.txt": "efi", "options-pc.txt": "pc"}     # and the $grub_platform they are for


def png_fault(data):
    if data[12:16] != b"IHDR" or len(data) < 33:
        return "not a PNG"
    w, h, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", data[16:29])
    if not w or not h or depth != 8 or colour not in (2, 3, 6) or interlace:
        return (f"{w}x{h}, depth {depth}, colour type {colour}, interlace {interlace}: "
                "GRUB wants 8-bit RGB, RGBA or palette, not interlaced")
    if colour == 3:
        at, kinds = 8, set()
        while at + 8 <= len(data):
            size, kind = struct.unpack(">I4s", data[at:at + 8])
            kinds.add(kind)
            at += 12 + size
        if b"PLTE" not in kinds or b"tRNS" in kinds:
            return "a palette PNG " + ("with transparent colours, which GRUB draws solid" if b"tRNS" in kinds else "without its palette")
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


def rows_named(path):
    """The titles of the rows whose words are in the theme file's pictures."""
    with open(path, encoding="utf-8") as f:
        return re.findall(r"(?m)^# row: (.+)$", f.read())


# GRUB's words (script/yylex.l): quoted and bare parts written together, a ${NAME} among them.
PART = r"""'[^']*'|"(?:[^"\\]|\\.)*"|\$\{[^}]*\}|\\.|[^\s{}|&;<>'"\\]"""
TOKEN = re.compile(rf"""(?P<skip>[^\S\n]+|\\\n|\#[^\n]*)|(?P<word>(?:{PART})+)|(?P<sign>\n|.)""", re.S)
VALUED = {"--class", "--users", "--hotkey", "--source", "--id"}     # menuentry's options that take a word


def commands(text):
    """The commands of the GRUB script TEXT, each a list of its words as they are written.  A keyword
    and a brace that ends a block are commands of their own; a "{" that begins one is the
    last word of its command."""
    words = []
    for m in TOKEN.finditer(text):
        w = m["word"] or m["sign"]
        if w is None:
            continue
        if m["sign"] and w not in "{}<>":               # a new line, ";", "|" or "&"
            yield words
            words = []
        elif w == "{":
            yield words + [w]
            words = []
        elif w == "}" or not words and w in ("if", "elif", "then", "else", "fi", "while", "until", "do", "done"):
            yield words
            yield [w]
            words = []
        else:
            words.append(w)
    yield words


def title(words):
    """The title of a menuentry or submenu command; None when it isn't plain text."""
    words = iter(words[1:])
    for w in words:
        if w in VALUED:
            next(words, None)
        elif not w.startswith("--"):
            parts = re.findall(PART, w)
            if w == "{" or any("$" in p for p in parts if p[0] != "'"):
                return None
            return "".join(p[1:-1] if p[0] == "'" else re.sub(r"\\(.)", r"\1", p[1:-1] if p[0] == '"' else p) for p in parts)
    return None


def menu_rows(text, platform):
    """The titles in the grub.cfg TEXT, on PLATFORM: the first screen's and its submenu's.  None for an
    entry whose title can't be read, or that is there on some condition other than the platform."""
    first, other, blocks = [], [], []       # blocks: [what begins it, whether it runs: True, False, None (unknown)]
    test = None                             # the commands since "if" or "elif"
    for c in commands(text):
        if not c:
            continue
        what = c[0]
        if what in ("if", "while", "until", "for", "elif"):
            if what == "elif" and blocks:
                blocks.pop()
            blocks.append([what, None])
            test = []
        elif what == "then" and blocks:
            m = re.fullmatch(r'\[ "\$grub_platform" = "(\w+)" \]', " ; ".join(map(" ".join, test or [])))
            if blocks[-1][0] == "if" and m:
                blocks[-1][1] = m[1] == platform
            test = None
        elif what == "else" and blocks:
            blocks[-1][1] = None if blocks[-1][1] is None else not blocks[-1][1]
        elif what in ("fi", "done", "}"):
            if not blocks:
                return [None], [None]       # not a script this can read
            blocks.pop()
        else:
            if test is not None:
                test.append(c)
            entry = what in ("menuentry", "submenu")
            if entry and not any(runs is False or kind == "menuentry" for kind, runs in blocks):
                depth = sum(kind == "submenu" for kind, _ in blocks)
                if depth < 2:
                    (other if depth else first).append(None if any(runs is None for _, runs in blocks) else title(c))
            if c[-1] == "{":                # a function's entries come when it is called: unknown
                blocks.append([what, True if entry else None])
    return ([None], [None]) if blocks else (first, other)


def misfits(cfg, d):
    """The theme files of the design in D that show other rows than the menu CFG has."""
    with open(cfg, encoding="utf-8", errors="surrogateescape") as f:
        text = f.read()
    out = [t for t, platform in ROW_THEMES.items()
           if os.path.isfile(p := os.path.join(d, t)) and rows_named(p) != menu_rows(text, platform)[1]]
    want = rows_named(os.path.join(d, "theme.txt"))
    return out + ["theme.txt"] * any(want and want != menu_rows(text, p)[0] for p in ROW_THEMES.values())


def faults(d):
    want, bad = {"terminal.jpg"}, []
    by_rows = [t for t in ROW_THEMES if os.path.isfile(os.path.join(d, t))]
    if not os.path.isfile(os.path.join(d, DRAWN_ROWS)):
        want |= {f"icons/{c}.png" for c in CLASSES}
    else:
        by_rows.append("theme.txt")
    bad += [f"{t}: no \"# row: TITLE\" lines" for t in by_rows
            if os.path.isfile(os.path.join(d, t)) and not rows_named(os.path.join(d, t))]
    if not re.fullmatch(r"[a-z0-9-]+", os.path.basename(d.rstrip("/"))):
        bad.append("its name isn't of a-z, 0-9 and - alone")
    for theme in ("theme.txt", "options.txt", *(t for t in ROW_THEMES if t in by_rows)):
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
    if argv[:1] == ["--rows"] and len(argv) > 2:
        out = [(os.path.basename(d.rstrip("/")), t) for d in argv[2:] for t in misfits(argv[1], d)]
        for name, t in out:
            print(f"{name}/{t}", file=sys.stderr if t == "theme.txt" else sys.stdout)
        return OTHER_ROWS if any(t == "theme.txt" for _, t in out) else 0
    if not argv or argv[0].startswith("-"):
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        return 2
    bad = [f"{os.path.basename(d.rstrip('/'))}: {x}" for d in argv for x in faults(d)]
    for b in bad:
        print(f"check-theme.py: {b}", file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
