#!/usr/bin/env python3
"""Judge kdelinux's check (inner.sh's logs): judge.py LOGDIR.  One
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
VA, VB, VC = "202601010254", "202601020254", "202601030254"
TREE = "up1/up2/tree"
ESP = f"{TREE}/@system/boot"
MST = f"{TREE}/etc.mstack.v"
DATA = {v: f"{MST}/etc_{v}.mstack/rw/data" for v in (VA, VB)}
ETC, ETCSNAP, HOME = f"{TREE}/@system/etc", f"{TREE}/@system/.etc.1767225600", f"{TREE}/@system/home/tester"
IMG = f"{TREE}/kde-linux_{VB}.erofs"
ABOVE = {".", "up1", "up1/up2"}
DIRS = ["rr", "uu", "ru", "ur"]
OVER = ["over-restic", "over-rustic"]
NAMES = {"rr": "restic->restic", "uu": "rustic->rustic", "ru": "restic->rustic", "ur": "rustic->restic",
         "over-restic": "restic over existing", "over-rustic": "rustic over existing", "bad": "broken restore"}
src = js("src.json") or {}
full = {d: js(d + ".json") for d in DIRS + OVER + ["bad"]}
out = []
def line(v, need, detail): out.append((v, need, detail))
def under(p, sub): return p == sub or p.startswith(sub + "/")
sockets = {p for p in src if src[p]["type"] == "socket"}
skips = [l.split("skipped: ", 1)[1] for l in rd("fixture.err").splitlines() if "skipped: " in l]
# btrfs's placeholder directories in a snapshot (inode 2, where a nested
# subvolume sits in the live tree): made in memory with the current time,
# so their times, and only those, are left out (the LIMIT below).
PHREL = sorted(l.strip() for l in rd("placeholders").splitlines() if l.strip())
PH = {f"{TREE}/{r}" for r in PHREL}
TIMES = {"mtime", "mtime (dirs)", "mtime (symlinks)", "atime", "atime (dirs)", "atime (symlinks)"}
excused = {}
def diff(where, a, b):
    if a is None or b is None: return None
    res = {}
    for k, ps in fsmeta.differences(a, b).items():
        keep = [p for p in ps if not (k in TIMES and p in PH) and not (k == "missing" and p in sockets)]
        if len([p for p in ps if k in TIMES and p in PH]): excused.setdefault(where, set()).add(k)
        if keep: res[k] = keep
    return res
diffs = {d: diff(NAMES[d], src, full[d]) for d in full}
def in_tree(ps): return [p for p in ps if under(p, TREE)]
def differs(d, paths, kinds=None):
    """What differs in restore D at and below PATHS."""
    if diffs[d] is None: return ["no record"]
    return [f"{k}: {p}" for k, ps in diffs[d].items() if kinds is None or k in kinds for p in ps if any(under(p, s) for s in paths)]
def both(d, name):  # a record of the source and of D, the same but for what is said
    return rd(f"src.{name}"), rd(f"{d}.{name}")

# --- The layout's needs, each a function of one restore -----------------------
def subvols(n): return dict(l.rsplit(" ", 1) for l in rd(n + ".subvols").splitlines() if " " in l)
def n_subvols(d):
    a, b = subvols("src"), subvols(d)
    return [f"{p} {a.get(p, 'not a subvolume in the source')} -> {b.get(p, 'not a subvolume')}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def marks(rec):
    """The overlay's marks: whiteouts (character devices 0:0) and every user.overlay.* attribute."""
    m = {}
    for p, e in (rec or {}).items():
        if e["type"] == "chardev" and e.get("rdev") == [0, 0]: m[(p, "whiteout")] = (e["mode"], e["uid"], e["gid"], e["mtime"])
        for x, v in e["xattrs"].items():
            if x.startswith("user.overlay."): m[(p, x)] = v
    return m
def n_marks(d):
    a, b = marks(src), marks(full[d])
    return [f"{k[1]} {k[0]}: {a.get(k, 'none')} -> {b.get(k, 'none')}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
def n_view(d):
    a, b = js("src.view.json"), js(f"{d}.view.json")
    if not a or not b: return [f"no view: {rd(d + '.view.err')[:200]}"]
    return [f"{p} {'hidden' if p not in a else a[p][0]} -> {'hidden' if p not in b else b[p][0]}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def n_mstack(d): return differs(d, [MST])
def n_etc(d): return differs(d, [ETC, ETCSNAP])
def n_image(d):
    a, b = src.get(IMG), (full[d] or {}).get(IMG)
    if not a or not b: return ["no image"]
    return [f"{k} {a.get(k)} -> {b.get(k)}" for k in ("type", "size", "sha256", "mode", "uid", "gid", "mtime", "flags") if a.get(k) != b.get(k)] \
        + differs(d, [p for p in src if re.fullmatch(re.escape(TREE) + r"/kde-linux_\d+\.erofs(\.caibx)?", p)])
def n_ids(d):
    a, b = both(d, "ids")
    return [f"{a.split()} -> {b.split()}"] if a != b or not a else []
COMPRESS = 0x8 | 0x10     # COMPRESS_LZO, COMPRESS_ZSTD: the data's, not mkfs's
def like(n):
    s = js(n + ".super") or {}
    return (None if s.get("incompat") is None else s["incompat"] & ~COMPRESS, s.get("compat_ro"), s.get("csum"), s.get("nodesize"), s.get("sectorsize"))
def qgroups(n): return {l.split()[0]: int(l.split()[1]) for l in rd(n + ".qgroups").splitlines() if re.match(r"\d+/\d+\s+\d+\s", l)}
def n_quota(d):
    bad = []
    if like(d) != like("src"): bad.append(f"features {like('src')} -> {like(d)}")
    if rd(f"{d}.quota").strip() != "squota": bad.append(f"quota mode {rd(f'{d}.quota').strip()}")
    q = qgroups(d)
    # Simple quotas count an extent when it is written: the restored image is the top level's.
    if q.get("0/5", 0) < src.get(IMG, {}).get("size", 1 << 62): bad.append(f"the top level's qgroup has {q.get('0/5')} bytes, less than the image")
    if len(q) < len(subvols("src")) + 1: bad.append(f"{len(q)} qgroups, {len(subvols('src'))} subvolumes and the top level")
    return bad
def n_uki(d):
    a, b = both(d, "uki")
    a, b = set(a.splitlines()), set(b.splitlines())
    return [f"gone {x}" for x in sorted(a - b)] + [f"new {x}" for x in sorted(b - a)] + differs(d, [f"{ESP}/EFI"])
def n_esp(d): return differs(d, [ESP])
def n_fat(d):
    a, b = js("src.fat.json"), js(f"{d}.fat.json")
    if not a or not b: return [f"no FAT record {rd(d + '.fat.err')[:100]}"]
    return [f"{p} {hex(a[p]) if p in a else 'none'} -> {hex(b[p]) if p in b else 'none'}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def n_home(d): return differs(d, [HOME])
ss = subvols("src")
ro = sorted(p for p, f in ss.items() if f == "ro")
sm = marks(src)
whiteouts = [k for k in sm if k[1] == "whiteout"]
opaque = [k for k in sm if k[1] == "user.overlay.opaque"]
WANTSV = {"@system", "@system/etc", "@system/.etc.1767225600", "@system/srv", "@system/var/lib/portables", "@system/var/lib/machines", "@system/var/tmp",
          "@system/home/tester", "@system/home/tester/.snapshots", "@system/home/tester/.snapshots/1/snapshot", "@system/home/tester/.snapshots/2/snapshot",
          f"etc.mstack.v/etc_{VA}.mstack", f"etc.mstack.v/etc_{VB}.mstack"}
view = js("src.view.json") or {}
WANTVIEW = {"lower-only", "merged/lower-file", "merged/deep/seen", "opaque/upper-file", "opaque-empty", "lower-dir/f", "copied-up"}
HIDDEN = {"whited-file", "whited-dir", "whited-owned", "whited-later", "merged/deep/whited", "opaque/lower-file", "opaque-empty/lower-file"}
def s_(cond, what): return [] if cond else [what]
# (need, function, what the source has to be (problems), the summary, what the
# broken restore's problems have to say (regular expressions))
NEEDS = [
    ("every subvolume back as a subvolume with its read-only flag", n_subvols,
     s_(set(ss) == WANTSV and ro == ["@system/home/tester/.snapshots/1/snapshot", "@system/home/tester/.snapshots/2/snapshot"], f"source's subvolumes {ss}"),
     f"{len(ss)} subvolumes ({len(ro)} read-only snapshots), made before the restore as load makes them, written into by the restore, the read-only flags set after it",
     [r"^@system/etc rw -> not a subvolume", r"1/snapshot ro -> not a subvolume", rf"etc_{VB}\.mstack rw -> not"]),
    ("the overlay's marks: whiteouts (char 0:0), opaque directories, every other user.overlay.* xattr", n_marks,
     s_(len(whiteouts) >= 11 and len(opaque) >= 4 and len({k[1] for k in sm}) >= 8, f"source's marks {sorted({k[1] for k in sm})}, {len(whiteouts)} whiteouts, {len(opaque)} opaque"),
     f"{len(whiteouts)} whiteouts, {len(opaque)} opaque directories, {len(sm) - len(whiteouts) - len(opaque)} other marks ({', '.join(sorted({k[1] for k in sm if k[1] not in ('whiteout', 'user.overlay.opaque')}))})",
     [rf"^whiteout \S*etc_{VB}\S*/whited-file: .* -> none", r"^whiteout \S*/whited-later", r"^user\.overlay\.opaque \S*/opaque: 79 -> none", r"^user\.overlay\.origin \S*/copied-up"]),
    ("the composed /etc (an overlay of the restored upper over a lower layer, userxattr) shows what the source's shows", n_view,
     s_(WANTVIEW <= set(view) and not HIDDEN & set(view), f"source's view lacks {sorted(WANTVIEW - set(view))}, shows {sorted(HIDDEN & set(view))}"),
     f"{len(view)} paths; the whiteouts and opaque directories hide what they hid",
     [r"^whited-file hidden -> ", r"^whited-later hidden -> ", r"^opaque/lower-file hidden -> "]),
    ("etc.mstack.v: the two mstacks (one a snapshot of the other), layer@0, the origin file, rw/work and its index", n_mstack,
     s_(src.get(f"{MST}/etc_{VA}.mstack/layer@0", {}).get("target") == "/sysusr/usr/share/factory/etc" and src.get(f"{MST}/origin-for_{VB}.os-release")
        and src.get(f"{DATA[VB]}/bko-version", {}).get("sha256") != src.get(f"{DATA[VA]}/bko-version", {}).get("sha256")
        and f"{DATA[VA]}/whited-later" not in src and src.get(f"{DATA[VA]}/copied-up", {}).get("links"), "the source's mstacks"),
     f"{sum(1 for p in src if under(p, MST))} paths, no difference",
     [r"symlink target: \S*/layer@0", r"type: \S*/whited-file", r"user-xattr: \S*/opaque"]),
    ("@system/etc and its read-write snapshot .etc.EPOCH, each its own contents", n_etc,
     s_(src.get(f"{ETC}/bko-changed", {}).get("sha256") != src.get(f"{ETCSNAP}/bko-changed", {"sha256": None}).get("sha256")
        and f"{ETCSNAP}/bko-deleted" in src and f"{ETC}/bko-deleted" not in src and f"{ETCSNAP}/bko-in-snapshot" in src, "the source's .etc snapshot"),
     f"{sum(1 for p in src if under(p, ETC))} and {sum(1 for p in src if under(p, ETCSNAP))} paths, no difference",
     [r"missing: \S*/bko-in-snapshot"]),
    ("the image files' bytes, mode and flags (1 GiB, 0444, nocow)", n_image,
     s_(src.get(IMG, {}).get("size") == 1 << 30 and src[IMG]["mode"] == 0o444 and (src[IMG].get("flags") or 0) & 0x800000
        and (src.get(f"{TREE}/kde-linux_{VA}.erofs", {}).get("flags") or 0) & 0x400, f"the source's image {src.get(IMG)}"),
     f"sha256 {src.get(IMG, {}).get('sha256', '?')[:16]}..., 1 GiB, 0444, C; the small image's m and the .caibx",
     [r"^sha256 ", r"^mode "]),
    ("labels and UUIDs of both file systems", n_ids,
     s_("LABEL=KDELinux" in rd("src.ids") and "LABEL=BKOESP" in rd("src.ids") and "UUID=9363-AB12" in rd("src.ids"), f"the source's {rd('src.ids').split()}"),
     f"{' '.join(rd('src.ids').split())}: made by mkfs as load makes them, kept by the restores",
     [r"11111111-2222-4333-8444-555555555555.* -> (?!.*11111111)", r"BKOESP.* -> (?!.*BKOESP)"]),
    ("simple quotas: on, and the restored extents counted", n_quota,
     s_(rd("src.quota").strip() == "squota" and like("src") == like("guest") and rd("guest.quota").strip() == "squota",
        f"source {rd('src.quota').strip()} {like('src')}, guest {rd('guest.quota').strip()} {like('guest')}"),
     f"mode squota, features as the guest's, the top level's qgroup {min([qgroups(d).get('0/5', 0) for d in DIRS] or [0])} bytes or more",
     [r"^features ", r"^quota mode none", r"qgroup"]),
    ("the ESP's UKIs: counter names (+3, +2-0), bytes, addon directories", n_uki,
     s_({f"kde-linux_{VA}.efi", f"kde-linux_{VB}+3.efi", f"kde-linux_{VC}+2-0.efi", f"kde-linux_{VA}.efi.extra.d"} <= set(rd("src.uki").splitlines())
        and src.get(f"{ESP}/EFI/Linux/kde-linux_{VB}+3.efi", {}).get("size") == 252825088, f"the source's {rd('src.uki').split()}"),
     f"{', '.join(x for x in rd('src.uki').split() if x.endswith('.efi'))}",
     [rf"^gone kde-linux_{VC}\+2-0\.efi$", rf"^new kde-linux_{VC}\.efi$", rf"content: \S*kde-linux_{VB}\+3\.efi"]),
    ("the ESP (vfat, mounted at @system/boot inside the backed-up path)", n_esp,
     s_(sum(1 for p in src if under(p, ESP)) >= 30 and f"{ESP}/EFI/BOOT/BOOTX64.EFI" in src and any(re.search(r" vfat .*fmask=0177", l) for l in rd("src.mounts").splitlines()), "the source's ESP"),
     f"{sum(1 for p in src if under(p, ESP))} paths (the guest's loaders among them), no difference",
     [r"missing: \S*kde-linux_" + VC]),
    ("FAT attributes (read-only, hidden, system, archive)", n_fat,
     s_(len(js("src.fat.json") or {}) >= 30, "the source's FAT record"),
     f"{len(js('src.fat.json') or {})} paths, attributes {sorted({hex(v) for v in (js('src.fat.json') or {}).values()})}",
     [r"^attrs/hidden 0x22 -> 0x20"]),
    ("the home subvolume and snapper's read-only snapshots in it", n_home,
     s_(src.get(f"{HOME}/changed", {}).get("sha256") not in (None, src.get(f"{HOME}/.snapshots/1/snapshot/changed", {}).get("sha256")) and f"{HOME}/.snapshots/1/snapshot/deleted" in src
        and f"{HOME}/deleted" not in src, "the source's home"),
     f"{sum(1 for p in src if under(p, HOME))} paths, the snapshots' own contents",
     [r"content: \S*/1/snapshot/changed"]),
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
line("FAIL" if bad or status.get("restore-bad") != "0" else "PASS", "a restore broken on purpose is caught (plain mkfs, no subvolumes; whiteouts, marks, bytes, names, attributes changed)",
     "; ".join(bad)[:1200] if bad else (f"{n} planted faults, each named by its own need's check" if status.get("restore-bad") == "0" else f"the restore itself exited {status.get('restore-bad')}"))

# --- fsmeta's needs, over the whole tree --------------------------------------
KINDS = {
    "contents, types, sizes, symlink targets, names": ["missing", "extra", "type", "content", "symlink target"],
    "permission bits incl. setuid/setgid/sticky": ["mode"],
    "ownership incl. ids without names": ["owner"],
    "mtime and atime (ns; FAT: 2 s, date-only atimes)": sorted(TIMES),
    "device nodes (incl. rdev 0) and FIFOs": ["device number"],
    "hard links": ["hard links"],
    "file capabilities (v2 and v3)": ["capability"],
    "POSIX ACLs access + default": ["acl"],
    "user.* xattrs": ["user-xattr"],
    "trusted.* xattrs (trusted.overlay.* too)": ["trusted-xattr"],
    "other xattrs (security.bko, btrfs.compression)": ["other-xattr", "selinux"],
    "inode flags (i, a, d, A; btrfs m, C)": ["inode flags"],
    "sparse files and allocation": ["holes lost", "holes lost (sub-block)", "holes gained", "allocation lost"],
}
ns = sum(1 for p in src if under(p, TREE))
known = {k for ks in KINDS.values() for k in ks} | {"project ID"}
for need, kinds in KINDS.items():
    bad = []
    for d in DIRS:
        if diffs[d] is None: bad.append(f"{NAMES[d]}: no record"); continue
        for k in kinds:
            ps = in_tree(diffs[d].get(k, []))
            if ps: bad.append(f"{NAMES[d]}: {k} {len(ps)} e.g. {ps[:3]!r}")
    line("FAIL" if bad or ns < 300 else "PASS", need, "; ".join(bad)[:900] if bad else f"4 directions, {ns} source paths")
bad = [f"{NAMES[d]}: {k} {ps[:3]}" for d in DIRS for k, ps in ({"no record": [TREE]} if diffs[d] is None else diffs[d]).items() if k not in known]
line("FAIL" if bad else "PASS", "no other difference fsmeta.py knows", "; ".join(bad)[:600] if bad else "4 directions")
line("LIMIT", "project IDs", "btrfs and FAT take no project ID (chattr -p refused): " + ("; ".join(s for s in skips if "-p" in s) or "none set"))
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
wantst = ["backup-restic", "backup-rustic", "dry-restic", "dry-rustic"] + [f"restore-{d}" for d in DIRS] + [f"restore-{o}" for o in OVER]
bad = [f"{k}={status.get(k)}" for k in wantst if status.get(k) != "0"]
for k in wantst:
    m = [x for x in rd(k + ".log").splitlines() if re.search(r"(?i)warn|error|fail|ignor|socket", x)]
    if m: bad.append(f"{k}: {m[:2]}")
line("FAIL" if bad else "PASS", "backups and restores exit 0 without warnings", "; ".join(bad)[:900] if bad else "2 backups, 2 dry runs, 4 restores, 2 restores over existing")
bad = []
for d in DIRS:
    ks = sorted({k for k, ps in ({"no record": ["."]} if diffs[d] is None else diffs[d]).items() for p in ps if p in ABOVE})
    if ks: bad.append(f"{NAMES[d]}: {ks}")
line("FAIL" if bad else "PASS", "metadata of the directories above the backed-up path", "; ".join(bad) if bad else "up1 (0710, 1234:5678, xattr) and up1/up2 (1755, trusted xattr), times too")
bad = [f"{NAMES[o]}: {k} {in_tree(ps)[:3]}" for o in OVER for k, ps in ({"no record": [TREE]} if diffs[o] is None else diffs[o]).items() if in_tree(ps)]
line("FAIL" if bad else "PASS", "restore over existing (immutable and append-only files, a whiteout now a file, opaque moved, the image and a UKI changed, a counter name gone)",
     "; ".join(bad)[:900] if bad else "both tools put everything back")
nd, nbad, nph = rd("nodes.diff").strip(), [], 0
def nodemap(t): return {f[0]: dict(kv.partition("=")[::2] for kv in f[1:]) for f in (x.split("\t") for x in nodes[t].splitlines())}
na, nb = nodemap("restic"), nodemap("rustic")
for name in sorted(set(na) | set(nb)):
    x, y = dict(na.get(name, {"(none)": ""})), dict(nb.get(name, {"(none)": ""}))
    if name in PHREL:
        nph += any(x.get(k) != y.get(k) for k in ("mtime", "atime", "ctime"))
        for k in ("mtime", "atime", "ctime"): x.pop(k, None); y.pop(k, None)
    if x != y: nbad.append(f"{name}: " + ", ".join(f"{k} {x.get(k)} vs {y.get(k)}" for k in sorted(set(x) | set(y)) if x.get(k) != y.get(k)))
line("FAIL" if nbad or len(na) < 300 or status.get("nodes") not in ("0", "1") or (status.get("nodes") == "1" and not nph) else "PASS", "the two tools' snapshots are node-identical",
     "; ".join(nbad)[:1200] if nbad else f"{len(na)} nodes" + (f", but the times of {nph} placeholder directories" if nph else "") if status.get("nodes") == "0" or nph else f"{len(na)} nodes; {nd[:400]}")
sa = js("src-after.json")
d_ = diff("the backups (source before and after)", src, sa)
other = {k: v[:4] for k, v in ({"no record": []} if d_ is None else d_).items() if k != "atime (symlinks)"}
line("FAIL" if other else ("LIMIT" if d_ else "PASS"), "backups on the guest's own mounts (relatime) leave the source's atimes alone",
     json.dumps(other)[:600] if other else "only symlinks' atimes move: readlink(2) has no O_NOATIME (both BACKOTTER.md)" if d_ else "identical before and after both backups")
# Any line on the fixture's stderr: not every step of it says "skipped".
sk = [l for l in rd("fixture.err").splitlines() if not l.startswith("fixture: skipped: chattr -p ")]
sk += [f"fixture.sh {s} exit {status.get('fixture-' + s)}" for s in ("tree", "esp", "seal") if status.get("fixture-" + s) != "0"]
bad = bool(sk or rd("harness.err") or rd("placeholders.err"))
line("FAIL" if bad else "PASS", "fixture made in full",
     f"harness: {sk[:6]} {rd('harness.err')[:300]} {rd('placeholders.err')[:200]}" if bad else f"{ns} paths")
gf, sf = rd("guest.fat").strip(), rd("src.fatgeom").strip()
line("PASS" if gf and gf == sf else "FAIL", "scratch FAT ESP made like the guest's", f"guest {gf}, scratch {sf}")
bad = [f"{NAMES[d]}: {rd(d + '.fatgeom').strip()}" for d in DIRS if rd(d + ".fatgeom").strip() != sf]
line("FAIL" if bad else "PASS", "the targets' FAT geometry", "; ".join(bad) if bad else "as the source's")
line("LIMIT", "birth times (statx btime on btrfs and vfat)", "Linux can't set a birth time: neither tool keeps one on Linux (restic BACKOTTER.md, unix.birthtime)")
line("LIMIT", "whole-disk needs (GPT, NVRAM, the subvolumes' IDs, parents and shared extents, the boot)",
     "out of scope: whole-disk (HoltTest1 recreates them and boots both versions); here inner.sh makes the targets' subvolumes and quotas as load's plan does")
if PH:
    line("LIMIT", "times of btrfs's placeholder directories in a snapshot (where a nested subvolume sits)",
         f"{len(PH)} placeholders ({', '.join(PHREL)}), inode 2, made in memory with the current time: no archiver can keep their times; only their mtime, atime and ctime are left out; "
         "left out in " + ("; ".join(f"{w} ({', '.join(sorted(k))})" for w, k in excused.items()) or "nothing (no time differed)"))
json.dump([{"result": v, "need": n, "detail": d} for v, n, d in out], open(os.path.join(L, "results-guest.json"), "w"), indent=1)
for v, n, d in out: print(f"{v} {n}: " + d.replace("\n", "; ").encode("utf-8", "backslashreplace").decode())
