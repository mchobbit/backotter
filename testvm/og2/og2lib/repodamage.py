"""S4a's damaged repository (ottergrind2.md §4.4, "damaged repo"): one pack of a restic-format
repository truncated or one byte flipped, before load reads it.  Run by og2-loadkill on the case's
own copy of the repository (BS2_REPO_BIND=0: never the preparation's), as root (`sudo -n python3 -I
repodamage.py REPO HOW PICK FRAC`) because ht1's run dir is root's.  Prints what it did as JSON.

  HOW   truncate | flip
  PICK  an integer: the pack is packs()[PICK % len(packs)] (sorted paths under REPO/data)
  FRAC  0..1: the offset as a fraction of the pack's size
"""

import json
import os
import sys


def packs(repo):
    out = []
    base = os.path.join(repo, "data")
    for dp, dns, fns in os.walk(base):
        dns.sort()
        for fn in sorted(fns):
            p = os.path.join(dp, fn)
            if os.path.isfile(p) and not os.path.islink(p) and os.path.getsize(p) > 0:
                out.append(p)
    return sorted(out)


def damage(repo, how, pick, frac):
    ps = packs(repo)
    if not ps:
        return {"done": False, "why": f"no pack under {repo}/data"}
    p = ps[int(pick) % len(ps)]
    size = os.path.getsize(p)
    off = min(size - 1, max(0, int(float(frac) * size)))
    if how == "truncate":
        os.truncate(p, off)
        return {"done": True, "how": how, "pack": os.path.relpath(p, repo), "size": size, "offset": off}
    if how == "flip":
        with open(p, "r+b") as f:
            f.seek(off)
            b = f.read(1)
            f.seek(off)
            f.write(bytes([b[0] ^ 0xFF]))
        return {"done": True, "how": how, "pack": os.path.relpath(p, repo), "size": size, "offset": off,
                "was": b[0]}
    return {"done": False, "why": f"no damage {how!r} (truncate, flip)"}


if __name__ == "__main__":
    if len(sys.argv) != 5:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    r = damage(sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4])
    print(json.dumps(r, sort_keys=True))
    sys.exit(0 if r.get("done") else 1)
