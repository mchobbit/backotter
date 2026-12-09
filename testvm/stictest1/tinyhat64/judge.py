#!/usr/bin/env python3
"""Judge tinyhat64's check (inner.sh's logs): judge.py LOGDIR.  One
PASS/FAIL/LIMIT line per need, results-guest.json beside them.  Each of the
layout's needs is a function of one restore's records, so that the same
function is run on the restore broken on purpose ("bad"), where it has to
name what was broken: a function that says nothing there is a FAIL."""
import json, os, re, sys
import fsmeta  # beside this file
L = sys.argv[1]
def rd(n, d=""):
    try: return open(os.path.join(L, n), errors="replace").read()
    except OSError: return d
def js(n):
    try: return json.loads(rd(n))
    except ValueError: return None
status = dict(l.split() for l in rd("status").splitlines() if len(l.split()) == 2)
ROOTN = (re.search(r"^upper (root-\d+)$", rd("env.txt"), re.M) or [None, "root-?"])[1]
TREE = "up1/up2/tree"
ESP, BOOT, DATA = f"{TREE}/run/tinyhat/esp", f"{TREE}/run/tinyhat/boot", f"{TREE}/persist"
UP, WK = f"{DATA}/{ROOTN}/upper", f"{DATA}/{ROOTN}/work"
SFS, GRUB = f"{BOOT}/tinyhat/root.sfs", f"{BOOT}/boot/grub/grub.cfg"
ABOVE = {".", "up1", "up1/up2"}
DIRS = ["rr", "uu", "ru", "ur"]
OVER = ["over-restic", "over-rustic"]
NAMES = {"rr": "restic->restic", "uu": "rustic->rustic", "ru": "restic->rustic", "ur": "rustic->restic",
         "over-restic": "restic over existing", "over-rustic": "rustic over existing", "bad": "broken restore"}
Y2146 = 5364662400 * 10**9      # 2140-01-01: TINYHAT's fixed time is 2146-05-04 (1.0.8), 2146-06-21 (1.0.9)
src = js("src.json") or {}
full = {d: js(d + ".json") for d in DIRS + OVER + ["bad"]}
out = []
def line(v, need, detail): out.append((v, need, detail))
def under(p, sub): return p == sub or p.startswith(sub + "/")
sockets = {p for p in src if src[p]["type"] == "socket"}
# Hard links among special files (whiteouts linked to work/work's own,
# devices, FIFOs, symlinks): judged on their own (below).
SPECIAL = {p for p, e in src.items() if e.get("links") and e["type"] != "file"}
def diff(a, b):
    if a is None or b is None: return None
    res = {}
    for k, ps in fsmeta.differences(a, b).items():
        keep = [p for p in ps if not (k == "missing" and p in sockets) and not (k == "hard links" and p in SPECIAL)]
        if keep: res[k] = keep
    return res
diffs = {d: diff(src, full[d]) for d in full}
def in_tree(ps): return [p for p in ps if under(p, TREE)]
def differs(d, paths, kinds=None):
    """What differs in restore D at and below PATHS."""
    if diffs[d] is None: return ["no record"]
    return [f"{k}: {p}" for k, ps in diffs[d].items() if kinds is None or k in kinds for p in ps if any(under(p, s) for s in paths)]

# --- The layout's needs, each a function of one restore -----------------------
PARTS = ("p1", "p2", "p3")
def n_ids(d):
    a, b = rd("src.ids").splitlines(), rd(f"{d}.ids").splitlines()
    if len(a) != 3: return [f"source ids {a}"]
    return [f"{n}: {x} -> {y}" for n, x, y in zip(PARTS, a, b + [""] * 3) if x != y]
def n_geom(d):
    bad = []
    for n in ("p2", "p3"):
        a, b = js(f"src.{n}.json") or {}, js(f"{d}.{n}.json") or {}
        if not a or not b: bad.append(f"{n}: no xfs_info"); continue
        bad += [f"{n} {k} {a.get(k)} -> {b.get(k)}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
    if rd(f"{d}.fatgeom") != rd("src.fatgeom"): bad.append(f"fat {rd('src.fatgeom').strip()} -> {rd(d + '.fatgeom').strip()}")
    return bad
def n_boot(d): return differs(d, [BOOT])
def df(n):
    try: b, a, s = (int(x) for x in rd(f"{n}.p2.df").split()); return b * s, a * s
    except ValueError: return None, None
def n_room(d):
    (sz, fa), (szd, fd) = df("src"), df(d)
    if not sz or not szd: return ["no df"]
    return [] if sz == szd and abs(fa - fd) <= sz // 100 else [f"free {fa} of {sz} -> {fd} of {szd}"]
def marks(rec):
    """The overlay's marks in the upper and work: whiteouts (char 0:0) and every trusted.overlay.* attribute."""
    m = {}
    for p, e in (rec or {}).items():
        if not (under(p, UP) or under(p, WK)): continue
        if e["type"] == "chardev" and e.get("rdev") == [0, 0]: m[(p, "whiteout")] = (e["mode"], e["uid"], e["gid"], e["mtime"])
        for x, v in e["xattrs"].items():
            if x.startswith("trusted.overlay."): m[(p, x)] = v
    return m
def n_marks(d):
    a, b = marks(src), marks(full[d])
    return [f"{k[1]} {k[0]}: {a.get(k, 'none')} -> {b.get(k, 'none')}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
def mode(rec, p): return oct((rec or {}).get(p, {}).get("mode", -1))[2:] if (rec or {}).get(p) else "none"
def n_roots(d):
    return [f"{n} {mode(src, p)} -> {mode(full[d], p)}" for n, p in (("upper", UP), ("work/work", f"{WK}/work"), ("work", WK))
            if mode(src, p) != mode(full[d], p)]
def n_view(d):
    a, b = js("src.view.json"), js(f"{d}.view.json")
    if not a or not b: return [f"no view: {rd(d + '.view.err')[:200]}"]
    return [f"{p} {'hidden' if p not in a else a[p][0]} -> {'hidden' if p not in b else b[p][0]}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def n_data(d): return differs(d, [p for p in {DATA}])
def n_esp(d): return differs(d, [ESP])
def n_fat(d):
    a, b = js("src.fat.json"), js(f"{d}.fat.json")
    if not a or not b: return [f"no FAT record {rd(d + '.fat.err')[:100]}"]
    return [f"{p} {hex(a[p]) if p in a else 'none'} -> {hex(b[p]) if p in b else 'none'}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]

def s_(cond, what): return [] if cond else [what]
sm = marks(src)
kinds = {k[1] for k in sm}
whiteouts = [k[0] for k in sm if k[1] == "whiteout"]
wh_linked = [p for p in whiteouts if any(under(q, f"{WK}/work") for q in src[p].get("links", []))]
gnames = set(rd("guest.ovlnames").split())
bootp = [p for p in src if under(p, BOOT)]
sz, fa = df("src")
resv = re.search(r"reserved blocks = (\d+)", rd("resblks.src"))
resv = int(resv[1]) * 4096 if resv else None
ratio = fa / sz if sz else 0
view = js("src.view.json") or {}
WANTVIEW = {"usr/share/licenses/zlib/bko-opaque", "newdir/x", "newdir/y/z", "etc/a.conf", "etc/linked-2.conf", "lower-only", "lower-dir/only-lower", "etc/sub/stay"}
HIDDEN = {"usr/share/licenses/dropbear/LICENSE", "etc/b.conf", "etc/sub/gone", "olddir", "var/lib/pacman/local/tree-2.2.1-1"}
byhand = [l.split("by hand: ", 1)[1] for l in rd("fixture.err").splitlines() if "by hand: " in l]
# (need, function, what the source has to be (problems), the summary, what the
# broken restore's problems have to say (regular expressions))
NEEDS = [
    ("labels, UUIDs and the FAT volume id of the three file systems", n_ids,
     s_(rd("src.ids").count("TINYHAT") == 1 and "THDATA" in rd("src.ids") and "VERSION=FAT16" in rd("src.ids"), f"source's ids {rd('src.ids').split()}"),
     " | ".join(l.strip() for l in rd("src.ids").splitlines()) + ": made by mkfs as load makes them, kept by the restores",
     [r"^p1: ", r"^p2: ", r"^p3: "]),
    ("each XFS's geometry and features (TINYHAT's 4 MiB log, THDATA's 16 MiB one) and the FAT16's", n_geom,
     s_((js("src.p2.json") or {}).get("log.blocks") == "1024" and (js("src.p3.json") or {}).get("log.blocks") == "4096"
        and all((js("src.p2.json") or {}).get(k) == v for k, v in (js("guest.p2.json") or {}).items() if k.startswith("meta-data.") and k != "meta-data.agsize")
        and rd("src.fatgeom") == rd("guest.fat"), f"source's p2 {js('src.p2.json')}, p3 log {(js('src.p3.json') or {}).get('log.blocks')}, FAT {rd('src.fatgeom').strip()} (guest {rd('guest.fat').strip()})"),
     f"p2 log 1024 x 4 KiB, features as the guest's TINYHAT; p3 log 4096 x 4 KiB, upstream's mkfs line; {rd('src.fatgeom').strip()}; mkfs.xfs's test variables under its minimums",
     [r"^p2 log\.blocks 1024 -> ", r"^fat "]),
    ("TINYHAT's files: one builder's owner (not root), mtime 2146, grub.cfg 0640, the squashfs's bytes", n_boot,
     # The image builder's own ids, the same on every file: 1014:984 in 1.0.8, 1001:1001 in 1.0.9.
     s_(len(bootp) >= 15 and len({(src[p]["uid"], src[p]["gid"]) for p in bootp}) == 1
        and all(src[p]["uid"] != 0 and src[p]["mtime"] > Y2146 for p in bootp)
        and src.get(GRUB, {}).get("mode") == 0o640 and src.get(SFS, {}).get("size", 0) >= 256 << 20,
        f"source's TINYHAT: {len(bootp)} paths, grub.cfg {mode(src, GRUB)}, root.sfs {src.get(SFS, {}).get('size')}, owners {sorted({(src[p]['uid'], src[p]['gid']) for p in bootp})}"),
     f"{len(bootp)} paths, root.sfs {src.get(SFS, {}).get('size', 0) >> 20} MiB sha256 {src.get(SFS, {}).get('sha256', '?')[:16]}...",
     [r"content: \S*tinyhat/root\.sfs", r"mode: \S*boot/grub/grub\.cfg", r"owner: \S*boot/vmlinuz", r"mtime: \S*boot/vmlinuz"]),
    ("TINYHAT's slack as the image's (under what a read-write mount holds back): the restore fits", n_room,
     s_(sz and 0.025 <= ratio <= 0.045 and resv and fa < resv, f"source's {fa} free of {sz} ({ratio:.2%}), reserve {resv}: {rd('sizing')}"),
     f"{(fa or 0) >> 20} MiB free of {(sz or 0) >> 20} MiB ({ratio:.2%}; the image's 25 of 716, 3.49%), under the {(resv or 0) >> 20} MiB a read-write mount holds back; "
     f"sized {rd('sizing').splitlines()[0] if rd('sizing') else '?'}; targets mounted with xfs_io resblks 0",
     [r"^free "]),
    ("the overlay's marks: whiteouts (char 0:0), opaque, redirect, origin, impure, uuid (trusted.overlay.*)", n_marks,
     s_(len(whiteouts) >= 4 and {"trusted.overlay.opaque", "trusted.overlay.redirect", "trusted.overlay.origin", "trusted.overlay.impure", "trusted.overlay.uuid"} <= kinds
        and gnames <= kinds and (UP, "trusted.overlay.uuid") in sm,
        f"source's marks {sorted(kinds)} (the guest's {sorted(gnames)}), {len(whiteouts)} whiteouts"),
     f"{len(whiteouts)} whiteouts, {len(sm) - len(whiteouts)} marks ({', '.join(sorted(kinds - {'whiteout'}))}); the guest's own {sorted(gnames)}"
     + (f"; set by hand where overlayfs made none: {byhand}" if byhand else "; all made by the guest's overlayfs"),
     [r"^whiteout \S*dropbear/LICENSE: .* -> none", r"^trusted\.overlay\.opaque \S*licenses/zlib: 79 -> none", r"^trusted\.overlay\.redirect \S*/newdir: ", r"^trusted\.overlay\.uuid \S*/upper: "]),
    ("the upper root's mode 0555 and work/work's mode 0", n_roots,
     s_(mode(src, UP) == "555" and mode(src, f"{WK}/work") == "0", f"source's upper {mode(src, UP)}, work/work {mode(src, f'{WK}/work')} (the guest's {rd('guest.modes').split()})"),
     f"upper {mode(src, UP)}, work/work {mode(src, f'{WK}/work')}, as the guest's ({' '.join(rd('guest.modes').split())})",
     [r"^upper 555 -> 755", r"^work/work 0 -> 755"]),
    ("the composed / (the restored upper over the lower, read-only) shows what the source's shows", n_view,
     s_(WANTVIEW <= set(view) and not HIDDEN & set(view), f"source's view lacks {sorted(WANTVIEW - set(view))}, shows {sorted(HIDDEN & set(view))}"),
     f"{len(view)} paths; the whiteouts, opaque directories and the redirect do what they did",
     [r"^usr/share/licenses/dropbear/LICENSE hidden -> ", r"^usr/share/licenses/zlib/\S+ hidden -> ", r"^newdir/x \S+ -> hidden"]),
    ("THDATA: the upper, work, the guest's own files and the checklist", n_data,
     s_(sum(1 for p in src if under(p, DATA)) >= 200 and any(under(p, f"{DATA}/home") for p in src), f"source's THDATA: {sum(1 for p in src if under(p, DATA))} paths"),
     f"{sum(1 for p in src if under(p, DATA))} paths (hard links of special files judged apart)",
     [r"type: \S*dropbear/LICENSE"]),
    ("the ESP (FAT16, the guest's own files)", n_esp,
     s_(f"{ESP}/EFI/BOOT/BOOTX64.EFI" in src and f"{ESP}/tinyhat/grubenv" in src, "the source's ESP"),
     f"{sum(1 for p in src if under(p, ESP))} paths, no difference",
     []),
    ("FAT attributes (read-only, hidden, system, archive)", n_fat,
     s_(len(js("src.fat.json") or {}) >= 15, "the source's FAT record"),
     f"{len(js('src.fat.json') or {})} paths, attributes {sorted({hex(v) for v in (js('src.fat.json') or {}).values()})}",
     [r"^attrs/hidden 0x22 -> 0x20"]),
]
for need, f, srcbad, good, want in NEEDS:
    bad = [f"source: {x}" for x in srcbad]
    for d in DIRS + OVER:
        bad += [f"{NAMES[d]}: {x}" for x in f(d)[:4]]
    line("FAIL" if bad else "PASS", need, "; ".join(bad)[:1200] if bad else f"{good}; 4 directions and 2 restores over existing")
# The broken restore: each function has to name what was broken.
bad, n = [], 0
for need, f, _, _, want in NEEDS:
    got = f("bad")
    for w in want:
        n += 1
        if not any(re.search(w, x) for x in got): bad.append(f"{need}: not caught: /{w}/ in {got[:3]}")
line("FAIL" if bad else "PASS", "a restore broken on purpose is caught (plain mkfs, no resblks 0; whiteouts, marks, modes, bytes, owners, attributes changed)",
     "; ".join(bad)[:1200] if bad else f"{n} planted faults, each named by its own need's check (the restore exited {status.get('restore-bad')})")

# --- Hard links of special files ----------------------------------------------
# overlayfs links each whiteout it makes to work/work's own; the checklist
# links a device, a char 0:0, a block device, a FIFO and a symlink.
def lost(d, ps):
    a = full.get(d)
    return ["no record"] if a is None else [p for p in sorted(ps) if (a.get(p) or {}).get("links") != src[p]["links"]]
for need, ps, why in (
        ("hard-linked whiteouts (overlayfs links each whiteout it makes to work/work's one)", {p for p in SPECIAL if src[p]["type"] == "chardev" and src[p].get("rdev") == [0, 0] and (under(p, UP) or under(p, WK))},
         "a whiteout is a whiteout to overlayfs whether linked or not: the composed views above are the test"),
        ("hard links of devices, FIFOs and symlinks", {p for p in SPECIAL if not (under(p, UP) or under(p, WK))}, "")):
    ls = {d: lost(d, ps) for d in DIRS + OVER}
    ls = {d: b for d, b in ls.items() if b}
    types = sorted({src[p]["type"] for p in ps})
    if not ps:
        line("FAIL", need, "harness: none in the source")
    elif not ls:
        line("PASS", need, f"{len(ps)} names ({', '.join(types)}) kept linked in every direction and over existing")
    else:
        line("LIMIT", need, "; ".join(f"{NAMES[d]}: {len(b)} of {len(ps)} restored unlinked, e.g. {b[:2]}" for d, b in ls.items())[:700]
             + f" ({len(ps)} in the source: {', '.join(types)}). Both tools make hard links of regular files only (restic's restorer, rustic_core's hardlink_key, as upstream; docs/design/vanillaos.md, open, low)"
             + (f"; {why}" if why else ""))
# The whiteout linked to work/work's own, as overlayfs made it.
line("PASS" if wh_linked else "FAIL", "the source has a whiteout linked to work/work's own (as overlayfs makes them)",
     f"{len(wh_linked)} of {len(whiteouts)} whiteouts, e.g. {wh_linked[:1]} with {src[wh_linked[0]]['links'] if wh_linked else []}" if wh_linked
     else f"harness: none ({len(whiteouts)} whiteouts; fixture.err {byhand})")

# --- fsmeta's needs, over the whole tree --------------------------------------
TIMES = ["mtime", "mtime (dirs)", "mtime (symlinks)", "atime", "atime (dirs)", "atime (symlinks)"]
KINDS = {
    "contents, types, sizes, symlink targets, names": ["missing", "extra", "type", "content", "symlink target"],
    "permission bits incl. setuid/setgid/sticky": ["mode"],
    "ownership incl. ids without names": ["owner"],
    "mtime and atime (ns, 2146 on TINYHAT; FAT: 2 s, date-only atimes)": TIMES,
    "device nodes (incl. rdev 0) and FIFOs": ["device number"],
    "hard links of regular files": ["hard links"],
    "file capabilities (v2 and v3)": ["capability"],
    "POSIX ACLs access + default": ["acl"],
    "user.* xattrs": ["user-xattr"],
    "trusted.* xattrs (trusted.overlay.* too)": ["trusted-xattr"],
    "other xattrs (security.bko)": ["other-xattr", "selinux"],
    "inode flags (i, a, d, A, S)": ["inode flags"],
    "project IDs (XFS, and P inheritance)": ["project ID"],
    "sparse files and allocation": ["holes lost", "holes lost (sub-block)", "holes gained", "allocation lost"],
}
ns = sum(1 for p in src if under(p, TREE))
known = {k for ks in KINDS.values() for k in ks}
for need, kinds_ in KINDS.items():
    bad = []
    for d in DIRS:
        if diffs[d] is None: bad.append(f"{NAMES[d]}: no record"); continue
        for k in kinds_:
            ps = in_tree(diffs[d].get(k, []))
            if ps: bad.append(f"{NAMES[d]}: {k} {len(ps)} e.g. {ps[:3]!r}")
    line("FAIL" if bad or ns < 300 else "PASS", need, "; ".join(bad)[:900] if bad else f"4 directions, {ns} source paths")
bad = [f"{NAMES[d]}: {k} {ps[:3]}" for d in DIRS for k, ps in ({"no record": [TREE]} if diffs[d] is None else diffs[d]).items() if k not in known]
line("FAIL" if bad else "PASS", "no other difference fsmeta.py knows", "; ".join(bad)[:600] if bad else "4 directions")
nodes = {t: rd(f"nodes-{t}.txt") for t in ("restic", "rustic")}
rel = {p[len(TREE) + 1:] for p in sockets}
bad = [f"socket in {t} snapshot" for t in nodes if any(x.split("\t")[0] in rel for x in nodes[t].splitlines())]
bad += [f"{NAMES[d]} made a socket" for d in DIRS if full[d] and sockets & set(full[d])]
line("FAIL" if bad or not sockets else "PASS", "sockets skipped (decision)", "; ".join(bad) if bad else f"{len(sockets)} in the source, in no snapshot and no restore")
bad = []
for t in nodes:
    names = {x.split("\t")[0]: x for x in nodes[t].splitlines()}
    for p, e in src.items():
        if under(p, TREE) and e["type"] == "file" and e.get("holes") and "unix.sparse" not in names.get(p[len(TREE) + 1:], ""): bad.append(f"{t}: {p}")
line("FAIL" if bad else "PASS", "sparse marks (unix.sparse)", "; ".join(bad)[:600] if bad else f"{sum(1 for p, e in src.items() if e.get('holes'))} sparse files marked by both tools")
wantst = ["backup-restic", "backup-rustic"] + [f"restore-{d}" for d in DIRS] + [f"restore-{o}" for o in OVER]
bad = [f"{k}={status.get(k)}" for k in wantst if status.get(k) != "0"]
for k in wantst:
    m = [x for x in rd(k + ".log").splitlines() if re.search(r"(?i)warn|error|fail|ignor|socket", x)]
    if m: bad.append(f"{k}: {m[:2]}")
line("FAIL" if bad else "PASS", "backups and restores exit 0 without warnings", "; ".join(bad)[:900] if bad else "2 backups, 4 restores, 2 restores over existing")
bad = []
for d in DIRS:
    ks = sorted({k for k, ps in ({"no record": ["."]} if diffs[d] is None else diffs[d]).items() for p in ps if p in ABOVE})
    if ks: bad.append(f"{NAMES[d]}: {ks}")
line("FAIL" if bad else "PASS", "metadata of the directories above the backed-up path", "; ".join(bad) if bad else "up1 (0710, 1234:5678, xattr) and up1/up2 (1755, trusted xattr), times too")
bad = [f"{NAMES[o]}: {k} {in_tree(ps)[:3]}" for o in OVER for k, ps in ({"no record": [TREE]} if diffs[o] is None else diffs[o]).items() if in_tree(ps)]
line("FAIL" if bad else "PASS", "restore over existing (immutable and append-only files, a whiteout now a file, marks and modes changed, the squashfs and grub.cfg changed, a link broken)",
     "; ".join(bad)[:900] if bad else "both tools put everything back")
na = {f[0]: f[1:] for f in (x.split("\t") for x in nodes["restic"].splitlines())}
nb = {f[0]: f[1:] for f in (x.split("\t") for x in nodes["rustic"].splitlines())}
nbad = [f"{n}: {na.get(n)} vs {nb.get(n)}" for n in sorted(set(na) | set(nb)) if na.get(n) != nb.get(n)]
line("FAIL" if nbad or len(na) < 300 or status.get("nodes") != "0" else "PASS", "the two tools' snapshots are node-identical",
     "; ".join(nbad)[:1200] if nbad else f"{len(na)} nodes" if status.get("nodes") == "0" else f"{len(na)} nodes; {rd('nodes.diff')[:400]}")
sa = js("src-after.json")
d_ = diff(src, sa)
line("FAIL" if d_ is None or d_ else "PASS", "the backups leave the source as it was", json.dumps({k: v[:4] for k, v in (d_ or {}).items()})[:600] if d_ else
     "identical before and after both backups" if d_ is not None else "no record after")
sk = [l for l in rd("fixture.err").splitlines() if "by hand: " not in l]
sk += [f"fixture.sh {s} exit {status.get('fixture-' + s)}" for s in ("esp", "boot", "data", "seal") if status.get("fixture-" + s) != "0"]
bad = bool(sk or rd("harness.err"))
line("FAIL" if bad else "PASS", "fixture made in full", f"harness: {sk[:6]} {rd('harness.err')[:300]}" if bad else f"{ns} paths")
line("LIMIT", "birth times (statx btime on XFS and vfat)", "Linux can't set a birth time: neither tool keeps one on Linux (restic BACKOTTER.md, unix.birthtime)")
line("LIMIT", "whole-disk needs (the MBR's id and boot code, GRUB's core image in the gap, the boot)",
     "out of scope: whole-disk (HoltTest1 1Obscure cells a-d: bko-holt's boot_areas, the boot); here inner.sh makes the targets' file systems as load's plan does")
json.dump([{"result": v, "need": n, "detail": d} for v, n, d in out], open(os.path.join(L, "results-guest.json"), "w"), indent=1)
for v, n, d in out: print(f"{v} {n}: " + d.replace("\n", "; ").encode("utf-8", "backslashreplace").decode())
