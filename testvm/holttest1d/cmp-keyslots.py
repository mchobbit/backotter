#!/usr/bin/env python3
"""The LUKS keyslots of a HoltTest1 run's source and of its restored system, side by side:
the two records of probe/luks-keyslots.sh (README "Comparison runs").

    cmp-keyslots.py RUN_DIR                 its logs/probe-src.txt and logs/probe-dst.txt
    cmp-keyslots.py probe-src.txt probe-dst.txt

Per container (by its UUID): each side's active keyslots, their cost, and which of the
user's keys opens each; then what differs.  A keyslot no key opens is named: on the restored
side that is what load's temporary key would look like.

Exit: 0 the same; 1 something differs, but every key that opened a container in the source
opens it still; 3 a user's key opened a keyslot in the source and opens none now, or a
container is gone; 2 the records can't be compared (one missing, cut short or with an ERR
line, no container, the passphrase tried on one side only, or no key that opened the
source's)."""

import sys
from pathlib import Path


class Bad(Exception):
    pass


def read(path):
    """{UUID: {"dev", "version", "name", "slots": {N: cost}, "keys": {KEY: [N...]}, "missing": {KEY}}}"""
    try:
        lines = Path(path).read_text(errors="replace").splitlines()
    except OSError as e:
        raise Bad(f"{path}: {e.strerror}") from None
    if not lines or lines[-1] != "END PROBE":
        raise Bad(f"{path}: no END PROBE line: the probe didn't end")
    out = {}
    for line in lines[:-1]:
        f = line.split("\t")
        try:
            if f[0] == "LUKS":
                out[f[1]] = {"dev": f[2], "version": f[3], "name": f[4], "slots": {}, "keys": {}, "missing": set()}
            elif f[0] == "SLOT":
                out[f[1]]["slots"][int(f[2])] = f[3]
            elif f[0] == "KEY":
                c = out[f[1]]
                c["keys"][f[2]] = [] if f[3] in ("none", "missing") else [int(n) for n in f[3].split(",")]
                if f[3] == "missing":
                    c["missing"].add(f[2])
            elif f[0] == "ERR":
                raise Bad(f"{path}: {' '.join(f[1:])}")
            else:
                raise ValueError
        except (IndexError, KeyError, ValueError):
            raise Bad(f"{path}: a line that isn't the probe's: {line!r}") from None
    if not out:
        raise Bad(f"{path}: no LUKS container")
    return out


def nums(slots):
    return ", ".join(map(str, sorted(slots))) or "none"


def show(side, c):
    print(f"  {side} ({c['dev']}, open as {c['name']}): active keyslots {nums(c['slots'])}")
    for n, cost in sorted(c["slots"].items()):
        by = [k for k, s in c["keys"].items() if n in s]
        print(f"    {n}: {cost}; opened by {', '.join(by) or 'NO KEY TRIED'}")


def compare(src, dst):
    """Prints the comparison; its exit status."""
    tried = [{k for c in side.values() for k in c["keys"] if k not in c["missing"]} for side in (src, dst)]
    if ("passphrase" in tried[0]) != ("passphrase" in tried[1]):
        raise Bad("the passphrase was tried on one side only (HT_PROBE_KEY=1?)")
    if "passphrase" not in tried[0]:
        print("NOTE: the passphrase was tried on neither side (HT_PROBE_KEY=1 gives it)")
    differs, lost = 0, 0
    for u, a in src.items():
        print(f"{u} (LUKS{a['version']})")
        show("source  ", a)
        b = dst.get(u)
        if b is None:
            print("  LOST: no such container in the restored system")
            lost += 1
            continue
        show("restored", b)
        said = []
        if a["version"] != b["version"]:
            said.append(f"LUKS{a['version']} -> LUKS{b['version']}")
        if set(a["slots"]) != set(b["slots"]):
            said.append(f"keyslot numbers: {nums(a['slots'])} -> {nums(b['slots'])}")
        for k in {**a["keys"], **b["keys"]}:
            was, now = a["keys"].get(k, []), b["keys"].get(k, [])
            if was and not now:
                print(f"  LOST: {k} opened keyslot {nums(was)} in the source and opens none now"
                      + (" (no such file in the restored system)" if k in b["missing"] or k not in b["keys"] else ""))
                lost += 1
            elif was != now:
                said.append(f"{k}: opened keyslot {nums(was)}, opens {nums(now)} now")
        for n in sorted(set(a["slots"]) & set(b["slots"])):
            if a["slots"][n] != b["slots"][n]:
                said.append(f"keyslot {n}'s cost: {a['slots'][n]} -> {b['slots'][n]}")
        for n in sorted(b["slots"]):
            if not any(n in s for s in b["keys"].values()):
                said.append(f"the restored keyslot {n} is opened by no key tried (load's temporary key, left?)")
        for s in said:
            print(f"  DIFFERS: {s}")
        differs += len(said)
    for u in dst:
        if u not in src:
            print(f"{u}\n  DIFFERS: a container the source hadn't ({dst[u]['dev']})")
            differs += 1
    if not any(s for c in src.values() for s in c["keys"].values()):
        raise Bad("no key tried opened a container of the source, so the records say nothing (HT_PROBE_KEY=1?)")
    if lost:
        print(f"RESULT: {lost} LOST, {differs} other difference(s)")
        return 3
    print(f"RESULT: {differs} difference(s); every user key that opened a container opens it still" if differs else
          "RESULT: the same keyslots, costs and keys")
    return 1 if differs else 0


def main(argv):
    if len(argv) == 1 and Path(argv[0]).is_dir():
        argv = [str(Path(argv[0]) / "logs" / f"probe-{s}.txt") for s in ("src", "dst")]
    if len(argv) != 2 or any(a.startswith("-") for a in argv):
        print(__doc__, file=sys.stderr)
        return 2
    try:
        return compare(read(argv[0]), read(argv[1]))
    except Bad as e:
        print(f"cmp-keyslots: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
