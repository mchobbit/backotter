#!/usr/bin/env python3
"""make-qubes.sh --check's reading of the Qubes ISO index (docs/design/qubes.md, Decision 5).

  release-check.py ISO        the mirror's index page (HTML) on stdin

ISO is the pinned ISO's name, Qubes-R4.3.2-x86_64.iso.  The index's stable 4.x
ISOs (Qubes-R4.N[.P]-x86_64.iso, no -rc, -beta or -alpha) are compared with it.
It prints one line and exits:
  0   the pinned release is the newest of them
  10  a newer point release of its 4.N is there (it wins when both hold; the
      line says both)
  11  no newer point release, but a newer 4.N: a new guest's job
  1   it can't tell: the index lists no stable 4.x ISO, nothing as new as the
      pinned one, or not the pinned one itself
"""
import re
import sys

ISO_RE = re.compile(r"Qubes-R4\.(\d+)(?:\.(\d+))?-x86_64\.iso")
HREF_RE = re.compile(r"""href\s*=\s*["']?(?:[^"'\s>]*/)?([^"'\s>/]+)["']?""", re.I)


def release(name):
    """(N, P) of a stable 4.x ISO's NAME (4.3's P is 0), or None."""
    m = ISO_RE.fullmatch(name)
    return (int(m.group(1)), int(m.group(2) or 0)) if m else None


def iso_of(r):
    return f"R4.{r[0]}.{r[1]}"


def releases(index):
    """The stable 4.x releases whose ISOs INDEX (an HTML page) links to, sorted."""
    return sorted({r for r in map(release, HREF_RE.findall(index)) if r})


def check(pinned_iso, index):
    """(exit code, the line it prints)."""
    pinned = release(pinned_iso)
    if pinned is None:
        return 1, f"CANNOT TELL: {pinned_iso} is no stable 4.x ISO's name"
    have = releases(index)
    if not have:
        return 1, "CANNOT TELL: the index lists no stable 4.x ISO"
    point = max((r for r in have if r[0] == pinned[0]), default=None)
    major = have[-1] if have[-1][0] > pinned[0] else None
    later = f"release {iso_of(major)} is out" if major else ""
    if point and point > pinned:
        return 10, f"NEWER: {iso_of(point)} is out ({iso_of(pinned)} is pinned)" + (f"; and {later}" if later else "")
    if major:
        return 11, f"NEWER: {later}; no newer 4.{pinned[0]} than the pinned {iso_of(pinned)}"
    if pinned not in have:
        return 1, f"CANNOT TELL: the index doesn't list the pinned {iso_of(pinned)} (its newest is {iso_of(have[-1])})"
    return 0, f"CURRENT: {iso_of(pinned)} is the newest stable 4.x"


def main(argv):
    if len(argv) != 1 or argv[0].startswith("-"):
        sys.exit(__doc__.strip())
    code, line = check(argv[0], sys.stdin.buffer.read().decode("utf-8", "replace"))
    print(line)
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
