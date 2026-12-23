#!/usr/bin/env python3
"""l2.py: RescueGrind1's L2, restore breadth (docs/design/rescuegrind1.md §4.2, §14 Open 2 and
Open 4; build step RG1-4).

`+img` (the platform's rescue image as the rescuer, its own bko-holt and rustic-bko doing the
load, judged by judge.py and fsmeta.py as HoltTest2 judges) for every HoltTest2 source the image
can rescue, not only ImgTest2's panel (classes.json holt.img_panel).  `rg l2` runs it; this
module holds the list and the overlay.

    l2.py list [--repo R] [--tsv F] [--check | --write] [--json]

The list (img-wide.tsv beside this file, Open 4's answer) is derived from the specs alone:
every HoltTest2 source (classes.json holt.families, holt.no_family and the arm64 block's
families) with its platform (holt/spec.json: the entry's plat, else its kind's) and its kind's
driver.  A source is
    panel   in holt.img_panel: ImgTest2's panel runs it already
    wide    its kind runs +img (holt/spec.json kinds.KIND.variants_run) and its platform is
            one of the seven images': L2's cells
    out     no image can rescue it: a kind with no +img (offline: ht1-offline.sh reads the
            source off its disks), a platform with no image (linux-arm64), no spec entry
`--check` exits 1 when the committed list is not what the specs say now (a source added,
moved or dropped: `--write` it again).

How the wide cells run without re-keying anything real (Open 2): t2 takes a GUEST+img cell only
for guests holt.img_panel names (t2lib/plan.py known_names, words.py), and it reads classes.json
from its own checkout (plan.Ctx.classes: CHECKOUT/testvm/test2/classes.json, no override).  So
`rg l2 tree` makes a private clone of the commit under the grind's notes dir whose
classes.json, uncommitted, is the commit's with img_panel widened by the wide rows (overlay();
nothing else of it changes, only_panel_changed() checks it), and `rg l2 plan|run` runs that
clone's t2 in the isolated t2 world.  A holt cell's key has no classes.json input (keys.py:
holt/spec.json's entry, kind and variant), so a wide cell keys exactly as it would in the real
world, and no real cell's key moves.
"""

import argparse
import copy
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
TSV = os.path.join(HERE, "img-wide.tsv")
# The seven rescue images (t2lib/words.py PLATS: the platforms img_panel may name).
PLATS = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")
STATUSES = ("panel", "wide", "out")
COLUMNS = ("platform", "source", "status", "kind", "why")
CLASSES = os.path.join("testvm", "test2", "classes.json")
HOLT_SPEC = os.path.join("testvm", "test2", "holt", "spec.json")

TSV_HEAD = """\
# RescueGrind1 L2's sources (docs/design/rescuegrind1.md §4.2, §14 Open 4; build step RG1-4):
# which HoltTest2 sources each platform's rescue image can rescue under +img.  Derived from
# testvm/test2/classes.json (holt.families, no_family, the arm64 block, img_panel) and
# testvm/test2/holt/spec.json (each entry's plat and kind, the kind's variants_run) by
# `testvm/rescuegrind/l2.py list --write`; `l2.py list --check` (and test_l2.py) holds it to them.
# status: panel (ImgTest2's panel, classes.json holt.img_panel), wide (L2's cells: `rg l2 run`),
# out (no image can rescue it; why says why).  Tab-separated.
"""


class L2Error(ValueError):
    """A list, an overlay or a cell name that can't be used."""


def load_json(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def sources_of(classes):
    """Every HoltTest2 source name, the arm64 block's too (its families are merged only for a
    run with an arm64 host, plan.arch_classes; they are sources all the same)."""
    h = classes.get("holt") or {}
    names = set(h.get("no_family") or ())
    for gs in (h.get("families") or {}).values():
        names.update(gs)
    for gs in (((classes.get("arm64") or {}).get("holt") or {}).get("families") or {}).values():
        names.update(gs)
    return names


def panel_of(classes):
    """{source: its img_panel platform}."""
    out = {}
    for p, e in ((classes.get("holt") or {}).get("img_panel") or {}).items():
        for g in (e or {}).get("guests") or ():
            out[g] = p
    return out


def derive(repo=REPO, classes=None, spec=None):
    """The list's rows ({platform, source, status, kind, why}), from REPO's classes.json and
    holt/spec.json (or the dicts given), sorted by platform (PLATS first), status, source."""
    classes = classes if classes is not None else load_json(os.path.join(repo, CLASSES))
    spec = spec if spec is not None else load_json(os.path.join(repo, HOLT_SPEC))
    panel = panel_of(classes)
    kinds = spec.get("kinds") or {}
    entries = spec.get("entries") or {}
    rows = []
    for g in sorted(sources_of(classes)):
        e = entries.get(g)
        if not isinstance(e, dict):
            rows.append({"platform": "?", "source": g, "status": "out", "kind": "?",
                         "why": "no holt/spec.json entry"})
            continue
        kind = e.get("kind") or "?"
        k = kinds.get(kind) or {}
        plat = e.get("plat") or k.get("plat") or "?"
        driver = os.path.basename(k.get("driver") or "?")
        row = {"platform": plat, "source": g, "kind": kind}
        if plat not in PLATS:
            row.update(status="out", why=f"no {plat} rescue image (the images are {', '.join(PLATS)}: "
                                         f"t2lib/words.py PLATS, which img_panel's keys must be)")
        elif "img" not in (k.get("variants_run") or ()):
            row.update(status="out", why=f"kind {kind} ({driver}) has no +img (holt/spec.json "
                                         f"kinds.{kind}.variants_run): the source is read off its disks "
                                         f"by the Linux rescuer VM, not rescued by an image")
        elif g in panel:
            if panel[g] != plat:
                raise L2Error(f"img_panel {panel[g]} names {g}, whose platform is {plat}")
            row.update(status="panel", why=f"{driver}: ImgTest2's panel (classes.json holt.img_panel.{plat})")
        else:
            row.update(status="wide", why=f"{driver} (HT_VARIANT=img)")
        rows.append(row)
    order = {p: i for i, p in enumerate(PLATS)}
    rows.sort(key=lambda r: (order.get(r["platform"], len(PLATS)), r["platform"],
                             STATUSES.index(r["status"]), r["source"]))
    return rows


def write_tsv(rows, path=TSV):
    tmp = f"{path}.tmp.{os.getpid()}"
    with open(tmp, "w", encoding="utf-8") as f:
        f.write(TSV_HEAD)
        f.write("\t".join(COLUMNS) + "\n")
        for r in rows:
            f.write("\t".join(str(r[c]) for c in COLUMNS) + "\n")
    os.replace(tmp, path)


def read_tsv(path=TSV):
    rows = []
    with open(path, encoding="utf-8") as f:
        lines = [x.rstrip("\n") for x in f if x.strip() and not x.startswith("#")]
    if not lines or tuple(lines[0].split("\t")) != COLUMNS:
        raise L2Error(f"{path}: the first row must be the header {' '.join(COLUMNS)}")
    for n, line in enumerate(lines[1:], 2):
        cols = line.split("\t")
        if len(cols) != len(COLUMNS) or cols[2] not in STATUSES:
            raise L2Error(f"{path}: row {n} {line!r}: {len(COLUMNS)} tab-separated columns, status one of "
                          f"{', '.join(STATUSES)}")
        rows.append(dict(zip(COLUMNS, cols)))
    return rows


def check(repo=REPO, path=TSV):
    """The committed list against the specs now: [difference lines] (empty: the same)."""
    want = {r["source"]: r for r in derive(repo)}
    try:
        have = {r["source"]: r for r in read_tsv(path)}
    except OSError as e:
        return [f"{path}: {e.strerror}"]
    out = []
    for g in sorted(set(want) | set(have)):
        a, b = have.get(g), want.get(g)
        if a is None:
            out.append(f"{g}: not in the list (the specs: {b['platform']} {b['status']})")
        elif b is None:
            out.append(f"{g}: in the list ({a['platform']} {a['status']}) but no source now")
        elif a != b:
            diff = ", ".join(f"{c} {a[c]!r} -> {b[c]!r}" for c in COLUMNS if a[c] != b[c])
            out.append(f"{g}: {diff}")
    return out


def wide_by_plat(rows):
    """{platform: [wide sources]} in the rows' order, every one of PLATS present."""
    out = {p: [] for p in PLATS}
    for r in rows:
        if r["status"] == "wide":
            out.setdefault(r["platform"], []).append(r["source"])
    return out


def overlay(classes, rows):
    """CLASSES (a classes.json dict, not changed) with each platform's img_panel guests followed
    by its wide sources: what `rg l2 tree` writes into its clone.  Nothing else differs."""
    out = copy.deepcopy(classes)
    h = out.setdefault("holt", {})
    srcs = sources_of(classes)
    panel = h.setdefault("img_panel", {})
    for p, gs in wide_by_plat(rows).items():
        if not gs:
            continue
        if p not in PLATS:
            raise L2Error(f"wide sources on {p}, which is no image's platform")
        bad = [g for g in gs if g not in srcs]
        if bad:
            raise L2Error(f"not HoltTest2 sources: {', '.join(bad)}")
        e = panel.setdefault(p, {})
        have = list(e.get("guests") or ())
        e["guests"] = have + [g for g in gs if g not in have]
    if not only_panel_changed(classes, out):
        raise L2Error("the overlay would change more than holt.img_panel")
    return out


def only_panel_changed(a, b):
    """Whether classes dicts A and B differ only in holt.img_panel."""
    a, b = copy.deepcopy(a), copy.deepcopy(b)
    for d in (a, b):
        if isinstance(d.get("holt"), dict):
            d["holt"].pop("img_panel", None)
    return a == b


def dumps(classes):
    """The overlay's bytes (stable: the same input gives the same file, so the same copy id)."""
    return json.dumps(classes, indent=2, ensure_ascii=False) + "\n"


def cells(tokens, rows, panel_too=True):
    """t2 HoltTest2 words' GUEST+img names for TOKENS: `all` (every wide source), a platform (its
    wide sources), GUEST or GUEST+img (a wide source; a panel one too when PANEL_TOO).  An out
    source, or a name that isn't a source, is refused with why.  In the rows' order, once each."""
    by = {r["source"]: r for r in rows}
    want = []
    for t in tokens:
        t = t.strip()
        if not t:
            continue
        if t == "all":
            want += [r["source"] for r in rows if r["status"] == "wide"]
            continue
        if t in PLATS:
            want += [r["source"] for r in rows if r["status"] == "wide" and r["platform"] == t]
            continue
        g = t[:-len("+img")] if t.endswith("+img") else t
        if "+" in g:
            raise L2Error(f"{t}: L2 runs +img only")
        r = by.get(g)
        if r is None:
            raise L2Error(f"{t}: no HoltTest2 source {g!r} (img-wide.tsv)")
        if r["status"] == "out":
            raise L2Error(f"{t}: no image rescues {g}: {r['why']}")
        if r["status"] == "panel" and not panel_too:
            raise L2Error(f"{t}: {g} is ImgTest2's panel, not L2's")
        want.append(g)
    order = {r["source"]: i for i, r in enumerate(rows)}
    seen = []
    for g in sorted(set(want), key=lambda x: order[x]):
        seen.append(f"{g}+img")
    return seen


def summary(rows):
    """Lines: per platform, its panel, wide and out counts and its wide sources."""
    out = []
    plats = list(PLATS) + sorted({r["platform"] for r in rows} - set(PLATS))
    for p in plats:
        rs = [r for r in rows if r["platform"] == p]
        if not rs:
            continue
        n = {s: [r["source"] for r in rs if r["status"] == s] for s in STATUSES}
        out.append(f"{p}: {len(n['panel'])} panel, {len(n['wide'])} wide, {len(n['out'])} out"
                   + (f"; wide: {' '.join(n['wide'])}" if n["wide"] else "")
                   + (f"; out: {' '.join(n['out'])}" if n["out"] else ""))
    tot = {s: sum(1 for r in rows if r["status"] == s) for s in STATUSES}
    out.append(f"total: {len(rows)} sources, {tot['panel']} panel, {tot['wide']} wide, {tot['out']} out")
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(prog="l2.py", description="RescueGrind1 L2's sources (rescuegrind1.md §4.2).")
    sub = ap.add_subparsers(dest="cmd", required=True)
    ls = sub.add_parser("list")
    ls.add_argument("--repo", default=REPO)
    ls.add_argument("--tsv", default=TSV)
    g = ls.add_mutually_exclusive_group()
    g.add_argument("--check", action="store_true")
    g.add_argument("--write", action="store_true")
    ls.add_argument("--json", action="store_true")
    a = ap.parse_args(argv)
    try:
        rows = derive(a.repo)
        if a.check:
            diff = check(a.repo, a.tsv)
            for x in diff:
                print(x)
            print(f"{a.tsv}: " + ("as the specs say" if not diff else f"{len(diff)} difference(s): l2.py list --write"))
            return 1 if diff else 0
        if a.write:
            write_tsv(rows, a.tsv)
            print(f"{a.tsv}: {len(rows)} rows written")
        if a.json:
            print(json.dumps(rows, indent=1))
        else:
            for x in summary(rows):
                print(x)
        return 0
    except (L2Error, OSError, ValueError) as e:
        sys.stderr.write(f"l2.py: {e}\n")
        return 2


if __name__ == "__main__":
    sys.exit(main())
