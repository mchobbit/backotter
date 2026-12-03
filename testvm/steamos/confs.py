#!/usr/bin/env python3
"""SteamOS's boot records on the ESP (SteamOS/conf/{A,B}.conf; docs/design/steamos.md).

Usage: confs.py selected CONFDIR
  prints the slot (A or B) that steamcl boots, as bko-holt's
  steamos::selected has it (steamos-efi's find_loaders and
  choose_steamos_loader): the confs sorted, stably, by image-invalid (those
  with it first) and then boot-requested-at, walked from the last, skipping
  any with boot-other set; when every one is skipped, the last one walked.
  A tie boots B.  Fails when either conf is missing or unreadable.

Read by vm-mount on a bare disk, and by the tests.
"""

import sys


def parse(text):
    """KEY: VALUE lines as a dict (the first of a repeated key)."""
    out = {}
    for line in text.splitlines():
        k, sep, v = line.partition(":")
        if sep and k.strip():
            out.setdefault(k.strip(), v.strip())
    return out


def number(conf, key):
    try:
        return int(conf.get(key) or 0)
    except ValueError:
        return 0


def selected(confs):
    """The slot steamcl boots, of CONFS {slot: parse()'s dict}."""
    order = sorted(sorted(confs), key=lambda s: (number(confs[s], "image-invalid") == 0,
                                                 number(confs[s], "boot-requested-at")))
    for s in reversed(order):
        if number(confs[s], "boot-other") == 0:
            return s
    return order[0] if order else None


def main(argv):
    if len(argv) != 2 or argv[0] != "selected":
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    confs = {}
    for s in ("A", "B"):
        try:
            with open(f"{argv[1]}/{s}.conf", encoding="utf-8", errors="replace") as f:
                confs[s] = parse(f.read())
        except OSError as e:
            print(f"no boot record of slot {s} on the ESP ({e.strerror})", file=sys.stderr)
            return 1
    print(selected(confs))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
