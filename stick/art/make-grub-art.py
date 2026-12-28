#!/usr/bin/env python3
"""The pictures of BackOtter's GRUB designs (docs/design/plymouth.md, "GRUB theme").

Usage: make-grub-art.py DESIGN...  draw the designs' pictures again into stick/grub/themes/DESIGN/,
                                   write their digests into stick/art/DESIGN.sha256, and the
                                   menus' sizes into its theme files (grub_menus.py)
       make-grub-art.py --check    compare every design's committed pictures with those digests
                                   (exit 1 and name them if one changed, is missing or is not
                                   listed)
       make-grub-art.py --probes DESIGN...  print the designs' entries for boot-test.py's
                                   GRUB_DESIGNS, by which it knows their screens

--check needs Python's standard library alone, so it runs on any machine.  Drawing needs
numpy, pycairo, Pillow (Debian: python3-numpy python3-cairo python3-pil) and two fonts:
Quicksand (fonts-quicksand) for the words and Lato (fonts-lato) for the key line.  No image
build runs this script: make-img.sh takes the committed pictures, and checks only that GRUB
can read them.  Other versions of those packages may give other bytes for the same picture,
so --check compares digests and never draws.  After drawing, look at the pictures and commit
them together with the digests.

Quicksand and Lato are under the SIL Open Font License 1.1 (/usr/share/doc/fonts-quicksand
and fonts-lato, copyright).  The themes ship drawn lettering only, no font file.

A new design: grub_pieces.py's comment says what it is made of.
"""

import importlib
import sys

import grub_menus
import grub_pieces


def main(argv):
    if argv == ["--check"]:
        bad = [b for name in grub_pieces.designs() for b in grub_pieces.check(name)]
        for b in bad:
            print(f"make-grub-art.py: stick/grub/themes/{b}", file=sys.stderr)
        return 1 if bad else 0
    show, argv = argv[:1] == ["--probes"], [a for a in argv if a != "--probes"]
    if not argv or any(a not in grub_pieces.designs() for a in argv):
        print(__doc__.strip().split("\n\n")[1], file=sys.stderr)
        print("Designs: " + ", ".join(grub_pieces.designs()), file=sys.stderr)
        return 2
    if grub_pieces.DRAWING:
        print(f"make-grub-art.py: can't draw here: {grub_pieces.DRAWING}", file=sys.stderr)
        return 1
    if show:
        for name in argv:
            design = importlib.import_module(name.replace("-", "_"))
            print(grub_pieces.probes(name, **getattr(design, "PROBES", {})))
        return 0
    for name in argv:
        design = importlib.import_module(name.replace("-", "_"))
        grub_pieces.write(name, design.outputs())
        # A design with a menu of its own shape writes its theme files itself (hello_layout.py).
        if hasattr(design, "write_themes"):
            design.write_themes(grub_pieces.directory(name))
        else:
            grub_menus.write(grub_pieces.directory(name), design.ROWS_AT)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
