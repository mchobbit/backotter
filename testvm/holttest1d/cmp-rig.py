#!/usr/bin/env python3
"""The fsmeta/judge comparisons' rigs' host side (the user's of 2026-12-23):
cmp-loop.sh's (case 01-L) and cmp-blkdebug.sh's (case 07-R), and R11's ht1
runs on debian13-zfs (~/backotter-work/r10-r11-cmp/R11.md).  Each judges
the records its rig left in OUT, so a verdict can be had again from them
alone, on any machine:

  cmp-rig.py raws LAYOUT.json [--leave-out VG/LV]...
      the raw volumes a dump lists (storage.backup_sources' fstype "raw" at
      /.bko-holt/raw/VG/LV.img), a line each, "VG LV SIZE_BYTES PATH", as
      ht1.sh's rawvol_stage reads them; a line "? SOURCE ? PATH" for one that
      isn't /dev/VG/LV there, SIZE "?" for one the dump gives no size; those
      named by --leave-out left out (case B stages no image of rawvg/snap)
  cmp-rig.py marker IMAGE MARKER FIRST_BYTE LAST_BYTE
      the 512-byte sector of IMAGE where MARKER (its bytes, as given) first
      starts, between FIRST_BYTE and LAST_BYTE: a file's first data sector
      in a FAT made there; exit 1 when it isn't there
  cmp-rig.py loop OUT
      cmp-loop.sh's records judged (below, "loop"), a PASS, FAIL, NOTE or
      HARNESS line each, then "RESULT: ..."; exit 0 PASS, 1 anything else
  cmp-rig.py blkdebug OUT
      cmp-blkdebug.sh's, the same way (below, "blkdebug")
  cmp-rig.py r11 RUN_DIR --side base|fix --case a|c|s [--other RUN_DIR]
                 [--judge JUDGE.py]
      an ht1 run of R11 (its guest dir: report.txt, logs/, dumps/) judged the
      same way (below, "r11"); --other, the other side's run, adds the sides'
      zfs create lines compared (R11-A); --judge (case a) has JUDGE.py judge
      the run's two dumps again, its verdict instead of the one ht1 had in
      the run (logs/judge.txt, and report.txt's line of it)

loop: OUT/case (rawvol-A or rawvol-B), OUT/sides (a side's name a line, the
first the one whose dump the backup was made from), OUT/harness.txt (the
rig's own failures, a line each), OUT/src/ (dump-SIDE.json and .rc, each
side's dump of the source; lv.txt, "VG/LV SIZE SHA256 ZERO" a line), and for
each side OUT/SIDE/ (plan.txt and .rc; for case B try-K.args, try-K-plan.json
and .rc, try-K.rc and edges-K.txt, edges-0.txt before the first try; proceeded;
load-STAGE.rc; lv.txt; judge.txt and .rc, fsjudge.txt and .rc).  What each
side must show is the 01-L design's (the challenged plan, cases[01-L].judge):

  rawvol-A, every side: every stage exits 0, judge.py 0 outside IGNORED,
    judge.py fs 0, every LV the source's SHA-256; the sides' plan.txt
    byte for byte the same.
  rawvol-B, side "base": every try refused (try 1 exit 4 with a
    raw_image_missing that names no lv; tries 2 and 3, --accept-empty
    rawvg/thin and rawvg/snap, exit 4, or 2 for a flag it doesn't take), the
    targets' first and last MiB unchanged after each, no stage run.
  rawvol-B, side "fix": try 1 exit 4 with exactly one raw_image_missing, lv
    rawvg/snap; try 2 (rawvg/thin, whose image is there) exit 4; both write
    nothing; try 3 (rawvg/snap) exit 0 and its plan names rawvg/snap; then
    every stage exits 0, judge.py's differences all rawvg/snap's (by its
    index in the dumps' volume group, or its name in the line), judge.py fs
    0, rand, table and thin the source's SHA-256 and snap all zeros.
  Any other side's name: its facts as NOTE lines, judged by hand.
  Both cases: the sides' dumps of the source compared (NOTE: 01 doesn't
  change the dump; P1 is the dump-identity case).

blkdebug: OUT/disk (the faulty drive's name in the guest, vtbd1), OUT/p1-start
(its freebsd-boot partition's first sector), OUT/p1-bytes (its size, default
524288), OUT/harness.txt, and for each of
base and fix src-SIDE.json, SIDE.err, SIDE.rc (the boot-area fault's boot),
src-SIDE-clean.json (boot 1, no fault) and, when the ESP case ran (OUT/esp),
src-esp-SIDE.json and esp-SIDE.err.  Accepted (07-R's judge) when fix's
partition has boot_code kind "unread", image_b64 null and an error "reading
stopped at byte N of P1-BYTES", and a warning names --accept-empty DISKp1;
rejected (and 07-B stopped) when fix stores an image for it, or neither dump
has the disk.  base's object and warnings are NOTE lines, whatever they are;
so are the ESP boot's.  The partitions' objects go to OUT/shape-SIDE.json
(07-B's inputs).

r11: RUN_DIR's report.txt (its RESULT and load lines), logs/probe-src.txt and
probe-dst.txt (probe/zfs-r11-probe.sh's, by HT_PROBE), logs/judge.txt and
fsjudge.txt, logs/rebuild-dry-partition.err, rebuild-assemble.err and
rebuild-load.log (the zfs create lines, also of the stages' .out and .err),
dumps/src.json (its warnings too: dump prints none on stderr) and
src-other.json (HT_SOURCE_REDUMP's other=, the other side's bko-holt on the
same boot).  What each must show is R11.md's section 6:
  case a, fix: ht1 PASS; every PROP of the source's probe the restored one's,
    hex for hex; sparse and sparse16k refreservation none (default) on both,
    thick the same local value, thinafter local none; ENC the same, the vault
    aes-256-gcm, keyed and mounted; the blob's sha256 the same.
  case a, base: ht1's only FAIL the dumps'; PROP the source's but bko:tab and
    bko:mix cut at their first tab (kid's inherited ones too), kid's bko:own
    "k", bko:nl (props, kid, sparse) and bko:trail missing, and sparse and
    sparse16k with a local refreservation; judge.py's DIFFs only those
    refreservations and the cut sources.
  case a, both: fsmeta 0; the dumps of the source differ in storage only in
    props', kid's and sparse's properties, but for the space in use (R11_SPACE:
    ht1 copies the other bko-holt onto the pool between the two); with --other,
    the sides' zfs create lines differ only for sparse, sparse16k, props and
    kid.
  case c, fix: one warning in the dump naming rpool/r11/out, not vault/inroot;
    the dry run exits 4 with one zfs-2 problem, out's, names no vault/inroot
    and asks no key; the partition stage exits 4 and load ran no command.
    ht1's FAIL is by design.
  case c, base (HT_THROUGH=format): no warning, no refusal through format;
    rpool/r11/out made with no -o encryption, vault/inroot made.
  case s (load makes the zvols in its assemble stage): fix's assemble and
    format exit 0, big made -s -V 68719476736; base's assemble fails with
    "out of space" for big, made -V 68719476736 with no -s, and no format
    stage runs.
The JSON view (zfs get -j) is a NOTE, as are ht1's RESULT for case c and s.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from collections import Counter

STAGES = ("partition", "assemble", "format", "mount", "restore", "boot", "close")


def read(path, default=None):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return default


def rc_of(path):
    """An .rc file's exit status, None when it isn't there or isn't a number."""
    t = (read(path) or "").strip()
    return int(t) if re.fullmatch(r"-?\d+", t) else None


def load_json(path):
    t = read(path)
    if t is None:
        return None
    try:
        return json.loads(t)
    except ValueError:
        return None


# --- raws -------------------------------------------------------------------------------

def raws(layout, leave_out=()):
    d = load_json(layout)
    if not isinstance(d, dict):
        raise SystemExit(f"cmp-rig: {layout}: no dump")
    st = d.get("storage") or {}
    size = {}
    for g in (st.get("lvm") or {}).get("volume_groups") or []:
        for lv in g.get("logical_volumes") or []:
            size[(g.get("name"), lv.get("name"))] = lv.get("size_bytes")
    out = []
    for b in st.get("backup_sources") or []:
        p, src = str(b.get("path") or ""), str(b.get("source") or "")
        if b.get("fstype") != "raw" or not p.startswith("/.bko-holt/raw/"):
            continue
        w = src[len("/dev/"):].split("/") if src.startswith("/dev/") else []
        if len(w) != 2 or not all(w) or p != f"/.bko-holt/raw/{w[0]}/{w[1]}.img":
            out.append(f"? {src or '?'} ? {p}")
            continue
        if f"{w[0]}/{w[1]}" in leave_out:
            continue
        out.append(f"{w[0]} {w[1]} {size.get((w[0], w[1])) or '?'} {p}")
    return out


# --- marker -----------------------------------------------------------------------------

def marker(image, mark, first, last):
    with open(image, "rb") as f:
        f.seek(first)
        buf = f.read(last - first)
    i = buf.find(mark)
    return None if i < 0 else (first + i) // 512


# --- loop -------------------------------------------------------------------------------

class Verdict:
    def __init__(self):
        self.lines, self.fails, self.harness = [], 0, []

    def ok(self, t):
        self.lines.append(f"PASS {t}")

    def bad(self, t):
        self.lines.append(f"FAIL {t}")
        self.fails += 1

    def note(self, t):
        self.lines.append(f"NOTE {t}")

    def rig(self, t):
        self.lines.append(f"HARNESS {t}")
        self.harness.append(t)

    def check(self, cond, t):
        (self.ok if cond else self.bad)(t)
        return cond

    def result(self):
        if self.harness:
            r = f"RESULT: HARNESS: {self.harness[0]}"
        elif self.fails:
            r = f"RESULT: FAIL ({self.fails} FAIL)"
        else:
            r = "RESULT: PASS"
        return self.lines + [r], 0 if r == "RESULT: PASS" else 1


def lv_table(path):
    """lv.txt: {VG/LV: (size, sha256, zero)}; None when it isn't there."""
    t = read(path)
    if t is None:
        return None
    out = {}
    for line in t.splitlines():
        w = line.split()
        if len(w) == 4:
            out[w[0]] = (w[1], w[2], w[3])
    return out


def problems(doc, code):
    """Every object in DOC (a load --json document, any depth) whose code is CODE."""
    out = []
    def walk(v):
        if isinstance(v, dict):
            if v.get("code") == code:
                out.append(v)
            for x in v.values():
                walk(x)
        elif isinstance(v, list):
            for x in v:
                walk(x)
    walk(doc)
    return out


def flat(v, path="", out=None):
    out = {} if out is None else out
    if isinstance(v, dict):
        for k, x in v.items():
            flat(x, f"{path}.{k}" if path else k, out)
    elif isinstance(v, list):
        for i, x in enumerate(v):
            flat(x, f"{path}.{i}" if path else str(i), out)
    else:
        out[path] = v
    return out


def lv_names(dump):
    """{(vg index, lv index): "VG/LV"} of a dump's volume groups."""
    out = {}
    if not isinstance(dump, dict):
        return out
    for gi, g in enumerate(((dump.get("storage") or {}).get("lvm") or {}).get("volume_groups") or []):
        for li, lv in enumerate(g.get("logical_volumes") or []):
            out[(gi, li)] = f"{g.get('name')}/{lv.get('name')}"
    return out


LV_PATH = re.compile(r"storage\.lvm\.volume_groups\.(\d+)\.logical_volumes\.(\d+)\.")


def snap_diff(line, names, lv="rawvg/snap"):
    """Whether judge.py's DIFF LINE is LV's: its path an index of LV in either dump, or
    LV's name in the line (/dev/rawvg/snap, rawvg-snap, rawvg/snap)."""
    m = LV_PATH.search(line)
    if m and any(n.get((int(m.group(1)), int(m.group(2)))) == lv for n in names):
        return True
    vg, name = lv.split("/")
    return any(s in line for s in (lv, f"{vg}-{name}"))


def edges_same(d, k):
    a, b = read(os.path.join(d, "edges-0.txt")), read(os.path.join(d, f"edges-{k}.txt"))
    if not a or not b:
        return None
    return a == b


def judge_side_tries(v, side, d, base):
    """rawvol-B's three tries on one side; -> the try that went on (or None)."""
    went = (read(os.path.join(d, "proceeded")) or "").strip() or None
    for k in (1, 2, 3):
        args = (read(os.path.join(d, f"try-{k}.args")) or "").strip()
        rc, prc = rc_of(os.path.join(d, f"try-{k}.rc")), rc_of(os.path.join(d, f"try-{k}-plan.rc"))
        doc = load_json(os.path.join(d, f"try-{k}-plan.json"))
        rim = problems(doc, "raw_image_missing") if doc is not None else None
        lvs = None if rim is None else [p.get("lv") for p in rim]
        same = edges_same(d, k)
        what = f"{side}: try {k} ({args or '?'}): exit {rc}, plan --json exit {prc}, raw_image_missing lv {lvs}"
        if rc is None:
            if base or k < 3 or went is None:
                v.bad(f"{side}: try {k} ({args or '?'}) has no exit status (the run stopped before it)")
            continue
        if base:
            if k == 1:
                v.check(rc == 4 and rim is not None and len(rim) >= 1 and all(x is None for x in lvs),
                        f"{what}: want exit 4 and raw_image_missing with no lv")
            else:
                v.check(rc in (2, 4), f"{what}: want refused (exit 4, or 2 for a flag BASE hasn't)")
            v.check(same is True, f"{side}: try {k} left the targets' first and last MiB as they were"
                    + ("" if same is not None else " (no edges record)"))
        elif k == 1:
            v.check(rc == 4 and rim is not None and lvs == ["rawvg/snap"],
                    f"{what}: want exit 4 and exactly one raw_image_missing, lv rawvg/snap")
            v.check(same is True, f"{side}: try 1 left the targets' first and last MiB as they were")
        elif k == 2:
            v.check(rc == 4, f"{what}: want exit 4 (rawvg/thin's image is in the backup)")
            v.check(same is True, f"{side}: try 2 left the targets' first and last MiB as they were")
        else:
            v.check(rc == 0 and went == "3", f"{what}: want exit 0, and the stages go on from it")
    return went


def judge_restore(v, out, side, d, case, fix_b):
    for st in STAGES:
        rc = rc_of(os.path.join(d, f"load-{st}.rc"))
        if not v.check(rc == 0, f"{side}: load --only {st} --commit exit {rc}"):
            return
    src_lv, dst_lv = lv_table(os.path.join(out, "src", "lv.txt")), lv_table(os.path.join(d, "lv.txt"))
    if src_lv is None or dst_lv is None:
        v.bad(f"{side}: no LV table ({'src/lv.txt' if src_lv is None else side + '/lv.txt'})")
    elif not fix_b:
        diff = sorted(n for n in set(src_lv) | set(dst_lv) if src_lv.get(n, (None, None))[:2] != dst_lv.get(n, (None, None))[:2])
        v.check(not diff, f"{side}: every LV's size and SHA-256 the source's ({len(src_lv)} LVs)"
                + (f"; differ: {', '.join(diff)}" if diff else ""))
    else:
        keep = [n for n in sorted(src_lv) if n != "rawvg/snap"]
        diff = [n for n in keep if src_lv[n][:2] != dst_lv.get(n, (None, None))[:2]]
        v.check(not diff, f"{side}: {', '.join(keep)}: size and SHA-256 the source's" + (f"; differ: {', '.join(diff)}" if diff else ""))
        s = dst_lv.get("rawvg/snap")
        v.check(s is not None and s[2] == "yes" and s[0] == src_lv.get("rawvg/snap", ("?",))[0],
                f"rawvol-B {side}: rawvg/snap all zeros, the source's size ({s})")
    jrc = rc_of(os.path.join(d, "judge.rc"))
    jt = read(os.path.join(d, "judge.txt")) or ""
    diffs = [x for x in jt.splitlines() if x.startswith("DIFF ")]
    if not fix_b:
        v.check(jrc == 0, f"{side}: judge.py src dst exit {jrc}, {len(diffs)} DIFF lines" + (f": {diffs[0][:160]}" if diffs else ""))
    else:
        names = [lv_names(load_json(os.path.join(out, "src", "layout.json"))), lv_names(load_json(os.path.join(d, "dst.json")))]
        other = [x for x in diffs if not snap_diff(x, names)]
        v.check(jrc in (0, 1) and not other,
                f"rawvol-B {side}: judge.py exit {jrc}, {len(diffs)} DIFF lines, {len(other)} not rawvg/snap's"
                + (f": {other[0][:160]}" if other else ""))
    frc = rc_of(os.path.join(d, "fsjudge.rc"))
    ft = [x for x in (read(os.path.join(d, "fsjudge.txt")) or "").splitlines() if x.startswith("DIFF")]
    v.check(frc == 0, f"{side}: judge.py fs exit {frc}" + (f": {ft[0][:160]}" if ft else ""))


def judge_loop(out):
    v = Verdict()
    case = (read(os.path.join(out, "case")) or "").strip()
    sides = [s for s in (read(os.path.join(out, "sides")) or "").split() if s]
    for h in (read(os.path.join(out, "harness.txt")) or "").splitlines():
        if h.strip():
            v.rig(h.strip())
    if case not in ("rawvol-A", "rawvol-B") or not sides:
        v.rig(f"no case or sides in {out} (case '{case}', sides {sides})")
        return v.result()
    dumps = {}
    for s in sides:
        rc = rc_of(os.path.join(out, "src", f"dump-{s}.rc"))
        dumps[s] = load_json(os.path.join(out, "src", f"dump-{s}.json"))
        v.check(rc == 0 and isinstance(dumps[s], dict), f"{s}: dump of the source (chroot, --only-disk vdb vdc) exit {rc}")
    if len(sides) > 1 and all(isinstance(dumps[s], dict) for s in sides):
        a = flat(dumps[sides[0]])
        for s in sides[1:]:
            b = flat(dumps[s])
            diff = sorted(k for k in set(a) | set(b) if a.get(k, "<absent>") != b.get(k, "<absent>"))
            v.note(f"dump identity: {sides[0]}'s and {s}'s dumps of the source: "
                   + ("the same" if not diff else f"{len(diff)} fields differ: {', '.join(diff[:6])}{' ...' if len(diff) > 6 else ''}"))
    for s in sides:
        d = os.path.join(out, s)
        if not os.path.isdir(d):
            v.bad(f"{s}: no records ({d}: the run stopped before its rebuild)")
            continue
        prc = rc_of(os.path.join(d, "plan.rc"))
        plan = read(os.path.join(d, "plan.txt")) or ""
        if case == "rawvol-A":
            v.check(prc == 0, f"{s}: plan exit {prc}")
            judge_restore(v, out, s, d, case, False)
            continue
        if s not in ("base", "fix"):
            v.note(f"{s}: a side of no known expectation: tries {[rc_of(os.path.join(d, f'try-{k}.rc')) for k in (1, 2, 3)]}, "
                   f"proceeded {(read(os.path.join(d, 'proceeded')) or '').strip() or 'none'}")
            continue
        went = judge_side_tries(v, s, d, s == "base")
        if s == "base":
            v.check(went is None and not any(os.path.exists(os.path.join(d, f"load-{st}.rc")) for st in STAGES),
                    f"base: no stage ran (proceeded: {went or 'none'})")
            continue
        v.check(prc == 0 and "rawvg/snap" in plan, f"fix: plan with --accept-empty rawvg/snap exit {prc}, names rawvg/snap")
        if went == "3":
            judge_restore(v, out, s, d, case, True)
    if case == "rawvol-A" and len(sides) > 1:
        plans = {s: read(os.path.join(out, s, "plan.txt")) for s in sides}
        v.check(all(p is not None for p in plans.values()) and len(set(plans.values())) == 1,
                f"the sides' plan.txt byte for byte the same ({', '.join(sides)})")
    return v.result()


# --- blkdebug ---------------------------------------------------------------------------

def find_part(dump, disk, start_sector):
    """The partition object of DISK (name, else serial BKOBAD) at START_SECTOR, and whether the disk is there."""
    if not isinstance(dump, dict):
        return None, False
    for x in (dump.get("storage") or {}).get("disks") or []:
        if x.get("name") != disk and x.get("serial") != "BKOBAD":
            continue
        for p in x.get("partitions") or []:
            sb = p.get("start_bytes")
            if p.get("name") == f"{disk}p1" or (isinstance(sb, int) and sb == start_sector * 512):
                return p, True
        return None, True
    return None, False


def warnings_naming(dump, err, word):
    """How many of the dump's warnings, and how many stderr lines, name WORD."""
    js = 0
    if isinstance(dump, dict):
        js = sum(1 for w in flat({"w": dump.get("warnings")}).values() if isinstance(w, str) and word in w)
    return js, sum(1 for line in (err or "").splitlines() if word in line)


def esp_part(dump, disk):
    if not isinstance(dump, dict):
        return None
    for x in (dump.get("storage") or {}).get("disks") or []:
        if x.get("name") == disk or x.get("serial") == "BKOBAD":
            for p in x.get("partitions") or []:
                if p.get("name") == f"{disk}p2":
                    return p
    return None


def short(o):
    if not isinstance(o, dict):
        return repr(o)
    c = dict(o)
    if isinstance(c.get("image_b64"), str):
        c["image_b64"] = f"<{len(c['image_b64'])} chars of base64>"
    return json.dumps(c, sort_keys=True)[:300]


def judge_blkdebug(out):
    v = Verdict()
    for h in (read(os.path.join(out, "harness.txt")) or "").splitlines():
        if h.strip():
            v.rig(h.strip())
    disk = (read(os.path.join(out, "disk")) or "").strip()
    st = (read(os.path.join(out, "p1-start")) or "").strip()
    if not disk or not st.isdigit():
        v.rig(f"no faulty disk's name or p1 start in {out} (disk '{disk}', p1-start '{st}')")
        return v.result()
    start = int(st)
    sz = (read(os.path.join(out, "p1-bytes")) or "524288").strip()
    size = int(sz) if sz.isdigit() else 524288
    word = f"--accept-empty {disk}p1"
    seen, parts = {}, {}
    for s in ("base", "fix"):
        rc = rc_of(os.path.join(out, f"{s}.rc"))
        dump = load_json(os.path.join(out, f"src-{s}.json"))
        p, has = find_part(dump, disk, start)
        seen[s], parts[s] = has, p
        js, es = warnings_naming(dump, read(os.path.join(out, f"{s}.err")), word)
        bc = p.get("boot_code") if isinstance(p, dict) else None
        v.note(f"{s}: dump exit {rc}, {disk} {'in' if has else 'NOT in'} the dump; {disk}p1's boot_code {short(bc)}; "
               f"warnings naming '{word}': {js} in the dump, {es} on stderr")
        if isinstance(p, dict):
            with open(os.path.join(out, f"shape-{s}.json"), "w", encoding="utf-8") as f:
                json.dump(p, f, indent=1, sort_keys=True)
        clean = load_json(os.path.join(out, f"src-{s}-clean.json"))
        cp, _ = find_part(clean, disk, start)
        cbc = cp.get("boot_code") if isinstance(cp, dict) else None
        v.note(f"{s}: with no fault (boot 1), {disk}p1's boot_code {short(cbc)}")
    if not v.check(seen["fix"] or seen["base"], f"{disk} is in a dump (base {seen['base']}, fix {seen['fix']})"):
        return v.result()
    bc = parts["fix"].get("boot_code") if isinstance(parts["fix"], dict) else None
    if not isinstance(bc, dict):
        v.bad(f"fix: {disk}p1 has no boot_code ({short(parts['fix'])})")
    else:
        v.check(bc.get("image_b64") is None, f"fix: no image stored for the damaged area (image_b64 {'null' if bc.get('image_b64') is None else 'SET'})")
        v.check(bc.get("kind") == "unread", f"fix: boot_code kind {bc.get('kind')!r}, want 'unread'")
        e = str(bc.get("error") or "")
        m = re.fullmatch(r"reading stopped at byte (\d+) of (\d+)", e)
        v.check(m is not None and int(m.group(2)) == size, f"fix: error {e!r}, want 'reading stopped at byte N of {size}' (N whatever FreeBSD gives)")
    fdump = load_json(os.path.join(out, "src-fix.json"))
    js, es = warnings_naming(fdump, read(os.path.join(out, "fix.err")), word)
    v.check(js + es >= 1, f"fix: a warning names '{word}' ({js} in the dump's warnings, {es} on stderr; the design wants one)")
    if os.path.exists(os.path.join(out, "esp")):
        for s in ("base", "fix"):
            dump = load_json(os.path.join(out, f"src-esp-{s}.json"))
            p = esp_part(dump, disk)
            if not isinstance(p, dict):
                v.note(f"esp: {s}: no {disk}p2 in its dump (exit {rc_of(os.path.join(out, f'esp-{s}.rc'))})")
                continue
            img, err = p.get("esp_image"), p.get("esp_image_error")
            v.note(f"esp: {s}: {disk}p2 esp_image {'none' if img is None else 'stored'}, esp_image_error {err!r}"
                   + (" (unexpected for fix: an image despite the read error)" if s == "fix" and img is not None else ""))
    return v.result()


# --- r11 --------------------------------------------------------------------------------

R11 = "rpool/r11"
R11_MARK = "key of rpool/r11/vault"
R11_ZFS2 = ("ZFS dataset rpool/r11/out (a clone of rpool/r11/vault/data@r11) "
            "is encrypted with the key of rpool/r11/vault")


def r11_hex(s):
    """A value as the probe gives it: its bytes and zfs get's newline, in hex."""
    return s.encode().hex() + "0a"


def r11_probe(path):
    """probe/zfs-r11-probe.sh's file: {"prop": {(ds, prop): (source, hex)}, "zvol" and
    "enc": {(ds, prop): (value, source)}, "file": {path: sha256}, "json": text or None,
    "end": the END PROBE line seen, "none": its NONE line}; None when it isn't there."""
    t = read(path)
    if t is None:
        return None
    p = {"prop": {}, "zvol": {}, "enc": {}, "file": {}, "json": None, "end": False, "none": False}
    for line in t.splitlines():
        f = line.split("\t")
        if f[0] == "PROP" and len(f) == 5:
            p["prop"][(f[1], f[2])] = (f[3], f[4])
        elif f[0] in ("ZVOL", "ENC") and len(f) == 5:
            p[f[0].lower()][(f[1], f[2])] = (f[3], f[4])
        elif f[0] == "FILE" and len(f) == 3:
            p["file"][f[1]] = f[2]
        elif f[0] == "JSON" and len(f) >= 2:
            p["json"] = None if f[1:] == ["none"] else "\t".join(f[1:])
        elif f[0] == "NONE":
            p["none"] = True
        elif line == "END PROBE":
            p["end"] = True
    return p


def r11_props_want(base):
    """{(ds, prop): (source, hex) or None (no such line)}: what the restored system's
    probe must say for the r11 user properties that differ by side.  FIX: the source's
    (None here: the probes are compared whole).  BASE (dd38f811's splitn(4) parser): a
    value cut at its first tab, a value with a newline dropped."""
    if not base:
        return {}
    P, K, S = f"{R11}/props", f"{R11}/props/kid", f"{R11}/sparse"
    inh = f"inherited from {P}"
    return {
        (P, "bko:tab"): ("local", r11_hex("a")), (K, "bko:tab"): (inh, r11_hex("a")),
        (P, "bko:mix"): ("local", r11_hex("x")), (K, "bko:mix"): (inh, r11_hex("x")),
        (K, "bko:own"): ("local", r11_hex("k")),
        (P, "bko:nl"): None, (K, "bko:nl"): None, (S, "bko:nl"): None,
        (P, "bko:trail"): None, (K, "bko:trail"): None,
    }


def r11_nores(v):
    return v in ("0", "none")


def r11_report(run):
    """report.txt's lines, its RESULT, and {stage name: exit} of its load lines."""
    lines = (read(os.path.join(run, "report.txt")) or "").splitlines()
    res = next((x for x in reversed(lines) if x.startswith("RESULT: ")), None)
    rcs = {}
    for x in lines:
        m = re.match(r"^PASS load (\S+) \(exit (\d+)\)$", x) or re.match(r"^FAIL load (\S+): exit (\d+), want \d+", x)
        if m:
            rcs[m.group(1)] = int(m.group(2))
    return lines, res, rcs


def r11_open_quote(line):
    """Whether LINE ends inside single quotes, read as shell_quote writes words
    (holt/src/load/mod.rs): 'x' quoted, \\' a quote outside them."""
    inq = esc = False
    for c in line:
        if esc:
            esc = False
        elif inq:
            inq = c != "'"
        elif c == "\\":
            esc = True
        elif c == "'":
            inq = True
    return inq


def r11_creates(run):
    """The zfs create (and clone) lines of the rebuild's records: load's log and the stages' output.
    load's log writes a value's newline raw inside its quotes, so a command whose quoted word is
    still open at the end of a line goes on into the next lines (joined with their newlines; a
    quote that no line in the next 32 closes, or a stage header, leaves the line alone: a
    stray apostrophe in a stage's output)."""
    out = []
    logs = os.path.join(run, "logs")
    names = ["rebuild-load.log"] + [f"rebuild-{s}.{e}" for s in STAGES for e in ("out", "err")]
    for n in names:
        lines = (read(os.path.join(logs, n)) or "").split("\n")
        i = 0
        while i < len(lines):
            line = lines[i]
            i += 1
            if not re.search(r"\bzfs (create|clone)\b", line):
                continue
            j, whole = i, line
            while r11_open_quote(whole) and j < len(lines) and j - i < 32 and not lines[j].startswith("===="):
                whole += "\n" + lines[j]
                j += 1
            if not r11_open_quote(whole):
                line, i = whole, j
            out.append(line.strip())
    return out


def r11_names(line):
    return [w for w in line.replace("'", " ").replace('"', " ").split() if w.startswith(R11)]


def r11_vol(line):
    """(sparse, size) of a zfs create line's -s and -V flags (size None with no -V)."""
    w = line.split()
    size = w[w.index("-V") + 1] if "-V" in w[:-1] else None
    return "-s" in w, size


def r11_dataset_of(line):
    """The dataset a zfs create line makes: its last rpool/r11 word."""
    w = r11_names(line)
    return w[-1] if w else None


def r11_ds_index(*dumps):
    """{index: name} of the dumps' storage.zfs.tools.datasets (the first dump's name wins)."""
    out = {}
    for d in dumps:
        if not isinstance(d, dict):
            continue
        for i, x in enumerate((((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}).get("datasets") or []):
            out.setdefault(i, (x or {}).get("name"))
    return out


R11_DS_PROP = re.compile(r"^storage\.zfs\.tools\.datasets\.(\d+)\.properties\.(.+?)(?:\.(?:value|source))?$")

# The fields that count the space in use, of the mounts, the datasets and the
# pool: judge.py's IGNORED has them all.  A ZFS mount's size is what it uses and
# what the pool has left, so it moves with them; another filesystem's doesn't.
R11_SPACE = re.compile(r"^storage\.(mounts\.\d+\.(used_bytes|available_bytes|size_bytes)"
                       r"|zfs\.tools\.datasets\.\d+\.(used|available|referenced|usedbysnapshots)"
                       r"|zfs\.tools\.imported_pools\.\d+\.(allocated|free|vdevs\..+\.alloc_space))$")


def r11_space(k, *dumps):
    """Whether field K (flat()'s path) of the flat DUMPS counts the space in use."""
    return bool(R11_SPACE.match(k)) and (not k.endswith(".size_bytes") or
                                         all(d.get(k[: -len("size_bytes")] + "fstype") == "zfs" for d in dumps))


def r11_judge_again(run, judge):
    """JUDGE's (a judge.py's) output on the run's dumps, called as ht1.sh calls it for a plain
    run (no flags), or None and why it gave no verdict.  The run's own records stay as they are."""
    src, dst = (os.path.join(run, "dumps", x) for x in ("src.json", "dst.json"))
    for p in (judge, src, dst):
        if not os.path.isfile(p):
            return None, f"no {p}"
    r = subprocess.run([sys.executable, "-I", judge, src, dst], capture_output=True, text=True, errors="replace", check=False)
    m = re.fullmatch(r"(\d+) differences, \d+ ignored, of \d+ fields", (r.stdout.splitlines() or [""])[-1])
    if m is None or r.returncode != (1 if int(m.group(1)) else 0):
        return None, f"exit {r.returncode}, {(r.stderr.strip().splitlines() or ['no last line of its count'])[-1][:200]}"
    return r.stdout, None


def r11_judge_diffs(v, run, side, again=None):
    """judge.py's DIFF lines (logs/judge.txt's, or AGAIN's, --judge's output): FIX none; BASE
    only the refreservation load gave BASE's sparse zvols and the sources BASE's dump cut
    (bko:tab, bko:mix, kid's bko:own)."""
    t = again if again is not None else read(os.path.join(run, "logs", "judge.txt"))
    if t is None:
        v.bad(f"{side}: no logs/judge.txt (the run stopped before its verify)")
        return
    diffs = [x[5:] for x in t.splitlines() if x.startswith("DIFF ")]
    if side == "fix":
        v.check(not diffs, f"fix: judge.py, {len(diffs)} DIFF lines" + (f": {diffs[0][:160]}" if diffs else ""))
        return
    names = r11_ds_index(load_json(os.path.join(run, "dumps", "src.json")), load_json(os.path.join(run, "dumps", "dst.json")))
    allowed = {(f"{R11}/sparse", "refreservation"), (f"{R11}/sparse16k", "refreservation"),
               (f"{R11}/props", "bko:tab"), (f"{R11}/props", "bko:mix"), (f"{R11}/props/kid", "bko:own")}
    seen, other = set(), []
    for d in diffs:
        m = R11_DS_PROP.match(d.split(": ", 1)[0])
        who = (names.get(int(m.group(1))), m.group(2)) if m else None
        if who in allowed:
            seen.add(who)
        else:
            other.append(d)
    v.check(not other, f"base: judge.py's DIFF lines are only the sparse zvols' refreservation and the cut sources "
            f"({len(diffs)} DIFF lines, {len(other)} others)" + (f": {other[0][:160]}" if other else ""))
    missing = sorted(allowed - seen)
    if missing:
        v.note(f"base: judge.py didn't name {', '.join(f'{d} {p}' for d, p in missing)} (the probe is the oracle)")


def r11_fsjudge(v, run, side):
    t = read(os.path.join(run, "logs", "fsjudge.txt"))
    if t is None:
        v.bad(f"{side}: no logs/fsjudge.txt (the run stopped before fsmeta's judge)")
        return
    d = [x for x in t.splitlines() if x.startswith("DIFF")]
    v.check(not d, f"{side}: judge.py fs, {len(d)} DIFF lines" + (f": {d[0][:160]}" if d else ""))


def r11_redump(v, run, side):
    """src.json against src-other.json (the other side's bko-holt, the same boot): only the
    r11 datasets with a tab or newline value differ, and only in their properties.  The space
    in use is left out, and counted in a note: ht1's ht_redump copies the other bko-holt to
    /root, on the pool, between the two dumps."""
    a = load_json(os.path.join(run, "dumps", "src.json"))
    b = load_json(os.path.join(run, "dumps", "src-other.json"))
    if not isinstance(a, dict) or not isinstance(b, dict):
        v.rig(f"{side}: no dumps/{'src.json' if not isinstance(a, dict) else 'src-other.json'} (HT_SOURCE_REDUMP=other=...)")
        return
    fa, fb = flat(a), flat(b)
    diff = sorted(k for k in set(fa) | set(fb) if fa.get(k, "<absent>") != fb.get(k, "<absent>"))
    names = r11_ds_index(a, b)
    want = {f"{R11}/props", f"{R11}/props/kid", f"{R11}/sparse"}
    zfs, other, space, hit = [], [], [], set()
    for k in diff:
        m = re.match(r"^storage\.zfs\.tools\.datasets\.(\d+)\.properties\.", k)
        if m and names.get(int(m.group(1))) in want:
            hit.add(names.get(int(m.group(1))))
        elif r11_space(k, fa, fb):
            space.append(k)
        elif k.startswith("storage."):
            zfs.append(k)
        else:
            other.append(k)
    v.check(not zfs, f"{side}: dump identity: src.json and src-other.json differ in storage only in the properties of "
            f"{', '.join(sorted(want))} ({len(diff) - len(space)} fields differ, {len(zfs)} others in storage)"
            + (f": {', '.join(zfs[:4])}" if zfs else ""))
    if space:
        v.note(f"{side}: dump identity: {len(space)} fields of the space in use differ too, left out (ht1 copied the other "
               f"bko-holt onto the pool between the dumps): {', '.join(space[:3])}{' ...' if len(space) > 3 else ''}")
    v.check(hit == want, f"{side}: dump identity: the properties of {', '.join(sorted(want))} differ between the sides "
            f"(they do for {', '.join(sorted(hit)) or 'none'})")
    if other:
        v.note(f"{side}: dump identity: outside storage, {len(other)} fields differ: {', '.join(other[:6])}{' ...' if len(other) > 6 else ''}")


def r11_case_a(v, run, side, other, again=None):
    src = r11_probe(os.path.join(run, "logs", "probe-src.txt"))
    dst = r11_probe(os.path.join(run, "logs", "probe-dst.txt"))
    for name, p in (("probe-src", src), ("probe-dst", dst)):
        if p is None:
            (v.rig if name == "probe-src" else v.bad)(f"{side}: no logs/{name}.txt")
        elif not p["end"]:
            v.rig(f"{side}: logs/{name}.txt has no END PROBE line (cut short)")
        elif p["none"]:
            (v.rig if name == "probe-src" else v.bad)(f"{side}: logs/{name}.txt: no {R11}")
    if src is None or dst is None or not src["end"] or not dst["end"] or src["none"] or dst["none"]:
        return
    P = f"{R11}/props"
    if src["prop"].get((P, "bko:tab")) != ("local", r11_hex("a\tb c")):
        v.rig(f"{side}: the source's probe has no {P} bko:tab of a<TAB>b c: the prep didn't make what R11-A tests")
        return
    # PROP: the restored system's properties against the source's.
    want = r11_props_want(side == "base")
    bad = []
    for k in sorted(set(src["prop"]) | set(dst["prop"])):
        s, d = src["prop"].get(k), dst["prop"].get(k)
        if k in want:
            if d != want[k]:
                bad.append(f"{k[0]} {k[1]}: {d}, want {want[k]}")
        elif side == "base" and k in ((f"{R11}/sparse", "refreservation"), (f"{R11}/sparse16k", "refreservation")):
            if s is not None or d is None or d[0] != "local":
                bad.append(f"{k[0]} {k[1]}: source's {s}, restored {d}, want none and local")
        elif s != d:
            bad.append(f"{k[0]} {k[1]}: source's {s}, restored {d}")
    what = "the source's, hex for hex (kid's inherited ones too)" if side == "fix" else \
        "the source's but for BASE's cut and dropped values and its sparse zvols' refreservation"
    v.check(not bad, f"{side}: PROP: {len(dst['prop'])} restored properties under {R11}, {what}"
            + (f"; {len(bad)} differ: {'; '.join(bad[:4])}" if bad else ""))
    # ZVOL
    zb = []
    for z in ("sparse", "sparse16k"):
        ds = f"{R11}/{z}"
        s, d = src["zvol"].get((ds, "refreservation")), dst["zvol"].get((ds, "refreservation"))
        if not (s and r11_nores(s[0]) and s[1] == "default"):
            zb.append(f"{z}: source's refreservation {s}, want none, default")
        if side == "fix" and not (d and r11_nores(d[0]) and d[1] == "default"):
            zb.append(f"{z}: restored refreservation {d}, want none, default")
        if side == "base" and not (d and d[1] == "local" and d[0].isdigit() and int(d[0]) > 0):
            zb.append(f"{z}: restored refreservation {d}, want local, about volsize (BASE makes it thick)")
    s, d = src["zvol"].get((f"{R11}/thick", "refreservation")), dst["zvol"].get((f"{R11}/thick", "refreservation"))
    if not (s and s[1] == "local" and s == d):
        zb.append(f"thick: refreservation source's {s}, restored {d}, want the same local value")
    s, d = src["zvol"].get((f"{R11}/thinafter", "refreservation")), dst["zvol"].get((f"{R11}/thinafter", "refreservation"))
    if not (s and d and r11_nores(s[0]) and r11_nores(d[0]) and s[1] == d[1] == "local"):
        zb.append(f"thinafter: refreservation source's {s}, restored {d}, want none, local")
    for k in sorted(set(src["zvol"]) | set(dst["zvol"])):
        if k[1] != "refreservation" and src["zvol"].get(k) != dst["zvol"].get(k):
            zb.append(f"{k[0]} {k[1]}: source's {src['zvol'].get(k)}, restored {dst['zvol'].get(k)}")
    v.check(not zb, f"{side}: ZVOL: {len({k[0] for k in dst['zvol']})} zvols' sizes and reservations as {side.upper()} should make them"
            + (f"; {'; '.join(zb[:4])}" if zb else ""))
    # ENC and FILE
    eb = [f"{k[0]} {k[1]}: source's {src['enc'].get(k)}, restored {dst['enc'].get(k)}"
          for k in sorted(set(src["enc"]) | set(dst["enc"])) if src["enc"].get(k) != dst["enc"].get(k)]
    for ds in (f"{R11}/vault", f"{R11}/vault/data"):
        got = {p: (dst["enc"].get((ds, p)) or ("?",))[0] for p in ("encryption", "encryptionroot", "keystatus", "mounted")}
        if got != {"encryption": "aes-256-gcm", "encryptionroot": f"{R11}/vault", "keystatus": "available", "mounted": "yes"}:
            eb.append(f"{ds} restored {got}")
    v.check(not eb, f"{side}: ENC: encryption, keys and mounts the source's, the vault aes-256-gcm, keyed and mounted"
            + (f"; {'; '.join(eb[:4])}" if eb else ""))
    f = "/r11/vault/data/blob"
    s, d = src["file"].get(f), dst["file"].get(f)
    v.check(s not in (None, "missing") and s == d, f"{side}: FILE: {f}'s sha256 the source's ({s} -> {d})")
    # JSON: a second view, information only.
    js = []
    for name, p in (("source", src), ("restored", dst)):
        j = None
        try:
            j = json.loads(p["json"]) if p["json"] else None
        except ValueError:
            pass
        js.append({ds: {k: (x or {}).get("value") for k, x in ((o or {}).get("properties") or {}).items() if k.startswith("bko:")}
                   for ds, o in ((j or {}).get("datasets") or {}).items()} if isinstance(j, dict) else None)
    if js[0] is None or js[1] is None:
        v.note(f"{side}: JSON: zfs get -j {'not on both sides' if js[0] is None or js[1] is None else ''} (information only)")
    else:
        v.note(f"{side}: JSON: the bko: user properties by zfs get -j {'agree' if js[0] == js[1] else 'differ'} (information only)")
    r11_judge_diffs(v, run, side, again)
    r11_fsjudge(v, run, side)
    r11_redump(v, run, side)
    if other is not None:
        r11_sides(v, run, side, other)


def r11_sides(v, run, side, other):
    """The two sides' zfs create lines: only those of the sparse zvols (-s) and of the
    datasets whose bko: values BASE cuts or drops (props, props/kid, sparse) differ."""
    a, b = r11_creates(run), r11_creates(other)
    if not a or not b:
        v.note(f"{side}: no zfs create lines to compare with {other} ({len(a)} here, {len(b)} there)")
        return
    ca, cb = Counter(a), Counter(b)
    diff = sorted((ca - cb) + (cb - ca))
    want = {f"{R11}/sparse", f"{R11}/sparse16k", f"{R11}/props", f"{R11}/props/kid"}
    odd = [x for x in diff if r11_dataset_of(x) is not None and r11_dataset_of(x) not in want]
    unk = [x for x in diff if r11_dataset_of(x) is None]
    hit = {r11_dataset_of(x) for x in diff} & want
    if unk:
        v.note(f"{side}: {len(unk)} differing zfs create lines name no {R11} dataset (a value's newline cuts the line?): {unk[0][:120]}")
    v.check(not odd, f"{side}: the sides' zfs create lines differ only for {', '.join(sorted(want))} "
            f"({len(diff)} lines differ, {len(odd)} others)" + (f": {odd[0][:160]}" if odd else ""))
    if hit != want:
        v.note(f"{side}: the sides' zfs create lines differ for {', '.join(sorted(hit)) or 'none'} of {', '.join(sorted(want))}")


def r11_case_c(v, run, side, rcs):
    d = load_json(os.path.join(run, "dumps", "src.json"))
    if not isinstance(d, dict) or not isinstance(d.get("warnings"), list):
        v.rig(f"{side}: no dumps/src.json with a warnings list (the source's dump didn't run, or isn't one)")
        return
    # bko-holt dump keeps its warnings in the dump (Sys::warn): none goes to stderr.
    warns = [x for x in flat(d["warnings"]).values() if isinstance(x, str)]
    marks = [x for x in warns if R11_MARK in x]
    creates = r11_creates(run)
    if side == "fix":
        v.check(len(marks) == 1 and f"{R11}/out" in marks[0] and f"{R11}/vault/inroot" not in marks[0],
                f"fix: the source's dump warns once of '{R11_MARK}', naming {R11}/out, not vault/inroot "
                f"({len(marks)} of its {len(warns)} warnings{': ' + marks[0][:160] if marks else ''})")
        de = read(os.path.join(run, "logs", "rebuild-dry-partition.err"))
        if de is None or "dry-partition" not in rcs:
            v.bad("fix: the dry run has no record (logs/rebuild-dry-partition.err, its report line)")
        else:
            z2 = [x for x in de.splitlines() if "is encrypted with the key of" in x]
            v.check(rcs["dry-partition"] == 4 and len(z2) == 1 and R11_ZFS2 in z2[0],
                    f"fix: the dry run exits 4 ({rcs['dry-partition']}) with exactly one zfs-2 problem, {R11}/out's "
                    f"({len(z2)} lines{': ' + z2[0][:160] if z2 else ''})")
            v.check(f"{R11}/vault/inroot" not in de, "fix: the dry run doesn't name vault/inroot (a clone inside its root)")
            # load prints each problem as a "bko-holt load: TEXT" line, then
            # "bko-holt load: nothing was written; ...".  A key it wants
            # (KeyNeeded) is one: "ZFS encryption root NAME: give its new key
            # with --key-file NAME=FILE", or LUKS's "give its new passphrase".
            other = [x for x in de.splitlines() if x.startswith("bko-holt load: ") and R11_ZFS2 not in x
                     and not x.startswith("bko-holt load: nothing was written")]
            v.check(not other, "fix: the dry run's only problem is the zfs-2 one: it asks for no key (HT_GUEST_KEY gave it)"
                    + (f" ({len(other)} others: {other[0][:160]})" if other else ""))
        v.check(rcs.get("partition") == 4, f"fix: the partition stage exits 4 too ({rcs.get('partition')})")
        ll = read(os.path.join(run, "logs", "rebuild-load.log"))
        cmds = [x for x in (ll or "").splitlines() if x.strip() and not x.startswith("====")]
        v.check(not cmds, f"fix: no command in load's log (logs/rebuild-load.log{'' if ll is not None else ', not there'})"
                + (f": {cmds[0][:160]}" if cmds else ""))
        lines = (read(os.path.join(run, "report.txt")) or "").splitlines()
        if any(x.startswith("FAIL a refusal or the dry run wrote") for x in lines):
            v.bad("fix: a refusal or the dry run wrote to a disk (report.txt)")
        elif any(x.startswith("PASS the refusals and the dry run left") for x in lines):
            v.ok("fix: the edges check before the stages: nothing written")
        else:
            v.note("fix: report.txt has no edges check line")
        return
    v.check(not marks, f"base: the source's dump doesn't warn of '{R11_MARK}' ({len(marks)} of its {len(warns)} warnings)")
    for st in ("dry-partition", "partition", "assemble", "format"):
        v.check(rcs.get(st) == 0, f"base: load {st} exit {rcs.get(st)}, want 0 (no refusal)")
    out = [x for x in creates if r11_dataset_of(x) == f"{R11}/out"]
    v.check(bool(out) and all("encryption" not in x for x in out),
            f"base: {R11}/out made with no -o encryption ({out[0][:160] if out else 'no zfs create line names it'}): its files would go in clear")
    v.check(any(r11_dataset_of(x) == f"{R11}/vault/inroot" for x in creates), f"base: {R11}/vault/inroot made under its root")


def r11_case_s(v, run, side, rcs):
    """The pool and its datasets, the zvols too, are made in load's assemble stage."""
    big = [x for x in r11_creates(run) if r11_dataset_of(x) == f"{R11}/big"]
    v.check(rcs.get("dry-partition") == 0, f"{side}: the dry run exits {rcs.get('dry-partition')}, want 0")
    if side == "fix":
        for st in ("assemble", "format"):
            v.check(rcs.get(st) == 0, f"fix: the {st} stage exits {rcs.get(st)}, want 0")
        v.check(any(r11_vol(x) == (True, "68719476736") for x in big),
                f"fix: {R11}/big made sparse: zfs create -s -V 68719476736 ({big[0][:160] if big else 'no line names it'})")
        return
    full = f"cannot create '{R11}/big': out of space"
    said = full in (read(os.path.join(run, "logs", "rebuild-assemble.err")) or "")
    v.check(rcs.get("assemble") not in (None, 0) and said,
            f"base: the assemble stage fails (exit {rcs.get('assemble')}) with \"{full}\" ({'said' if said else 'not said'})")
    v.check("format" not in rcs, "base: no format stage after it" + (f" (it exited {rcs['format']})" if "format" in rcs else ""))
    v.check(any(r11_vol(x) == (False, "68719476736") for x in big),
            f"base: {R11}/big made thick: zfs create -V 68719476736 with no -s ({big[0][:160] if big else 'no line names it'})")


def judge_r11(run, side, case, other=None, judge=None):
    v = Verdict()
    if side not in ("base", "fix") or case not in ("a", "c", "s"):
        v.rig(f"side '{side}' (base or fix), case '{case}' (a, c or s)")
        return v.result()
    lines, res, rcs = r11_report(run)
    if res is None:
        v.rig(f"{side}: {run}/report.txt has no RESULT line (the run hasn't ended)")
        return v.result()
    v.note(f"{side}: ht1's own {res}")
    again = None
    if judge is not None:
        if case != "a":
            v.rig(f"{side}: --judge is case a's: case {case} restores no system, so there is no second dump")
            return v.result()
        again, why = r11_judge_again(run, judge)
        if again is None:
            v.rig(f"{side}: --judge {judge} gave no verdict: {why}")
            return v.result()
        v.note(f"{side}: the dumps judged again by {judge}: {again.splitlines()[-1]}")
    if case == "a":
        # ht1's FAIL lines: its judge.py's of the dumps, and any others.
        fails = [x for x in lines if x.startswith("FAIL ")]
        odd = [x for x in fails if not x.startswith("FAIL the dumps differ")]
        dumps_only = res.startswith("RESULT: FAIL") and bool(fails) and not odd
        if side == "fix" and again is not None:
            v.check(res == "RESULT: PASS" or dumps_only,
                    f"fix: ht1's RESULT is PASS, or FAIL for its own judge.py's verdict on the dumps alone, judged again here ({res})"
                    + (f": {odd[0][:160]}" if odd else ""))
        elif side == "fix":
            v.check(res == "RESULT: PASS", f"fix: ht1's RESULT is PASS ({res})")
        else:
            v.check(dumps_only,
                    f"base: ht1's only FAILs are the dumps' differences ({len(fails)} FAIL lines)" + (f": {odd[0][:160]}" if odd else ""))
        r11_case_a(v, run, side, other, again)
    elif case == "c":
        if side == "fix":
            v.note("fix: ht1's RESULT is FAIL by design (the refusal); this verdict is cmp-rig's")
        r11_case_c(v, run, side, rcs)
    else:
        r11_case_s(v, run, side, rcs)
    return v.result()


def main(argv):
    if len(argv) >= 2 and argv[0] == "raws":
        lo, rest = [], argv[2:]
        while rest:
            if rest[0] != "--leave-out" or len(rest) < 2:
                raise SystemExit("usage: cmp-rig.py raws LAYOUT.json [--leave-out VG/LV]...")
            lo.append(rest[1]); rest = rest[2:]
        print("\n".join(raws(argv[1], lo)))
        return 0
    if len(argv) == 5 and argv[0] == "marker":
        s = marker(argv[1], argv[2].encode(), int(argv[3]), int(argv[4]))
        if s is None:
            return 1
        print(s)
        return 0
    if len(argv) == 2 and argv[0] in ("loop", "blkdebug"):
        lines, rc = (judge_loop if argv[0] == "loop" else judge_blkdebug)(argv[1])
        print("\n".join(lines))
        return rc
    if len(argv) >= 6 and argv[0] == "r11":
        run, opts, rest = argv[1], {}, argv[2:]
        usage = "usage: cmp-rig.py r11 RUN_DIR --side base|fix --case a|c|s [--other RUN_DIR] [--judge JUDGE.py]"
        while rest:
            if rest[0] not in ("--side", "--case", "--other", "--judge") or len(rest) < 2 or rest[0] in opts:
                raise SystemExit(usage)
            opts[rest[0]] = rest[1]
            rest = rest[2:]
        if "--side" not in opts or "--case" not in opts:
            raise SystemExit(usage)
        lines, rc = judge_r11(run, opts["--side"], opts["--case"], opts.get("--other"), opts.get("--judge"))
        print("\n".join(lines))
        return rc
    print(__doc__.split("\n\n")[1], file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
