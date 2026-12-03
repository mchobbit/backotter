#!/usr/bin/env python3
"""version.py TOP: the KDE Linux version that vm-chroot composes, printed, TOP
being the btrfs top level as vm-mount mounts it (the ESP at TOP/@system/boot):
the newest with its image file kde-linux_V.erofs, its UKI on the ESP
(EFI/Linux/kde-linux_V[+LEFT[-DONE]].efi, LEFT not 0: systemd-boot passes a
spent one by) and its /etc layer etc.mstack.v/etc_V.mstack/rw/{data,work}.
An update not booted yet has no layer (the first boot makes it), so it is
passed by for the version booted before it; a line on stderr says so.
docs/design/kde-linux.md, "What KDE Linux is"."""
import os
import re
import sys

UKI = re.compile(r"kde-linux_([0-9]+)(?:\+([0-9]+)(?:-[0-9]+)?)?\.efi\Z")


def versions(top):
    """[V] newest first with an image file and a UKI with tries left, and of those the ones with an /etc layer."""
    try:
        names = os.listdir(os.path.join(top, "@system/boot/EFI/Linux"))
    except OSError:
        names = []
    ms = [m for m in (UKI.match(n) for n in names) if m and (m[2] is None or int(m[2]))]
    boots = sorted({m[1] for m in ms if os.path.isfile(os.path.join(top, f"kde-linux_{m[1]}.erofs"))},
                   key=int, reverse=True)
    layer = os.path.join(top, "etc.mstack.v/etc_{}.mstack/rw/{}")
    return boots, [v for v in boots if all(os.path.isdir(layer.format(v, d)) for d in ("data", "work"))]


def main(argv):
    if len(argv) != 2:
        sys.exit(__doc__)
    boots, whole = versions(argv[1])
    if not whole:
        sys.exit(f"KDE Linux: no version has an image file, a UKI and an /etc layer (image and UKI: {' '.join(boots) or 'none'})")
    if whole[0] != boots[0]:
        print(f"KDE Linux: {boots[0]} has no /etc layer yet (not booted): {whole[0]}", file=sys.stderr)
    print(whole[0])


if __name__ == "__main__":
    main(sys.argv)
