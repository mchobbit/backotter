#!/usr/bin/env python3
"""Judge gnomeos51's check (inner.sh's logs): judge.py LOGDIR.  One
PASS/FAIL/LIMIT line per need, results-guest.json beside them.  Each of the
layout's needs is a function of one restore's records, so that the same
function is run on the restore broken on purpose ("bad"), where it has to
name what was broken: a function that says nothing there is a FAIL
(kdelinux's judge, for GNOME OS's root: the btrfs top level as /, /etc's
upper with trusted.overlay.* marks, the swap file, the ESP at boot/)."""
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
VN = "51.1-70"
TREE = "up1/up2/tree"
ESP = f"{TREE}/boot"
ETC, WORKD, HOME, VAR, ROOTH, SWAP = (f"{TREE}/{x}" for x in ("etc", ".systemd-etc-workdir", "home/tester", "var", "root", "swap/default-swap"))
SWAPSIZE = 33255370752
NOCOW = 0x800000          # FS_NOCOW_FL (chattr C)
SPARSE_MAX = 64 << 20     # what a restore of the swap file may allocate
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
TIMES = {"mtime", "mtime (dirs)", "mtime (symlinks)", "atime", "atime (dirs)", "atime (symlinks)"}
def diff(where, a, b):
    if a is None or b is None: return None
    res = {}
    for k, ps in fsmeta.differences(a, b).items():
        keep = [p for p in ps if not (k == "missing" and p in sockets)]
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
    """The overlay's marks: whiteouts (character devices 0:0) and every trusted.overlay.* attribute."""
    m = {}
    for p, e in (rec or {}).items():
        if not under(p, ETC): continue
        if e["type"] == "chardev" and e.get("rdev") == [0, 0]: m[(p, "whiteout")] = (e["mode"], e["uid"], e["gid"], e["mtime"])
        for x, v in e["xattrs"].items():
            if x.startswith("trusted.overlay."): m[(p, x)] = v
    return m
def n_marks(d):
    a, b = marks(src), marks(full[d])
    return [f"{k[1]} {k[0]}: {a.get(k, 'none')} -> {b.get(k, 'none')}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
def n_view(d):
    a, b = js("src.view.json"), js(f"{d}.view.json")
    if not a or not b: return [f"no view: {rd(d + '.view.err')[:200]}"]
    return [f"{p} {'hidden' if p not in a else a[p][0]} -> {'hidden' if p not in b else b[p][0]}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def n_etc(d): return differs(d, [ETC])
def n_top(d):
    """The top level's own entries (mount points, symlinks, the workdir), not what is below its directories."""
    top = [p for p in src if p == TREE or (under(p, TREE) and "/" not in p[len(TREE) + 1:])] + [WORKD + "/work"]
    if diffs[d] is None: return ["no record"]
    return [f"{k}: {p}" for k, ps in diffs[d].items() for p in ps if p in top or (p.count("/") == TREE.count("/") + 1 and under(p, TREE))]
def n_swap(d):
    a, b = src.get(SWAP), (full[d] or {}).get(SWAP)
    if not a or not b: return ["no swap file"]
    bad = [f"{k} {a.get(k)} -> {b.get(k)}" for k in ("type", "size", "sha256", "mode", "uid", "gid", "mtime", "flags", "holes") if a.get(k) != b.get(k)]
    # Kept sparse: an archiver may write the header's whole chunk, never the holes.
    if b.get("blocks", 1 << 62) * 512 > SPARSE_MAX: bad.append(f"blocks {a.get('blocks')} -> {b.get('blocks')} (not sparse: over 64 MiB allocated)")
    return bad + differs(d, [f"{TREE}/swap"])
def n_ids(d):
    a, b = both(d, "ids")
    return [f"{a.split()} -> {b.split()}"] if a != b or not a else []
COMPRESS = 0x8 | 0x10     # COMPRESS_LZO, COMPRESS_ZSTD: the data's, not mkfs's
def like(n):
    s = js(n + ".super") or {}
    return (None if s.get("incompat") is None else s["incompat"] & ~COMPRESS, s.get("compat_ro"), s.get("csum"), s.get("nodesize"), s.get("sectorsize"))
def n_btrfs(d): return [f"features {like('src')} -> {like(d)}"] if like(d) != like("src") else []
def n_uki(d):
    a, b = both(d, "uki")
    a, b = set(a.splitlines()), set(b.splitlines())
    return [f"gone {x}" for x in sorted(a - b)] + [f"new {x}" for x in sorted(b - a)] + differs(d, [f"{ESP}/EFI"])
def n_esp(d): return differs(d, [ESP])
def n_fat(d):
    a, b = js("src.fat.json"), js(f"{d}.fat.json")
    if not a or not b: return [f"no FAT record {rd(d + '.fat.err')[:100]}"]
    return [f"{p} {hex(a[p]) if p in a else 'none'} -> {hex(b[p]) if p in b else 'none'}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
def n_home(d): return differs(d, [f"{TREE}/home", f"{TREE}/srv"])
def n_state(d): return differs(d, [VAR, ROOTH])
ss = subvols("src")
sm = marks(src)
whiteouts = [k for k in sm if k[1] == "whiteout"]
opaque = [k for k in sm if k[1] == "trusted.overlay.opaque"]
origins = [k for k in sm if k[1] == "trusted.overlay.origin"]
WANTSV = {"home", "srv", "var/lib/portables", "var/lib/machines", "var/tmp"}
view = js("src.view.json") or {}
WANTVIEW = {"lower-only", "merged/lower-file", "merged/deep/seen", "opaque/upper-file", "opaque-empty", "lower-dir/f", "copied-up", "ssh/lower-file", "machine-id"}
HIDDEN = {"issue.net", "whited-file", "whited-dir", "whited-owned", "merged/deep/whited", "opaque/lower-file", "opaque-empty/lower-file",
          "pam.d/lower-file", "colord/lower-file"}
sw = src.get(SWAP) or {}
mid = src.get(f"{ETC}/machine-id") or {}
gsv = subvols("guest")
def s_(cond, what): return [] if cond else [what]
# (need, function, what the source has to be (problems), the summary, what the
# broken restore's problems have to say (regular expressions))
NEEDS = [
    ("every subvolume back as a subvolume (load makes them before the restore)", n_subvols,
     s_(set(ss) == WANTSV and set(gsv) == WANTSV and all(f == "rw" for f in ss.values()), f"source's subvolumes {ss}, the guest's {gsv}"),
     f"{len(ss)} subvolumes, as the guest's ({', '.join(sorted(ss))}), made before the restore as load makes them, written into by the restore",
     [r"^home rw -> not a subvolume", r"^var/tmp rw -> not a subvolume"]),
    ("/etc's upper: the overlay's marks (whiteouts char 0:0, opaque directories, every other trusted.overlay.* xattr)", n_marks,
     s_(len(whiteouts) >= 5 and len(opaque) >= 5 and len(origins) >= 10 and len({k[1] for k in sm}) >= 7
        and (f"{ETC}/issue.net", "whiteout") in sm and (f"{ETC}/pam.d", "trusted.overlay.opaque") in sm,
        f"source's marks {sorted({k[1] for k in sm})}, {len(whiteouts)} whiteouts, {len(opaque)} opaque, {len(origins)} origins"),
     f"{len(whiteouts)} whiteouts (the guest's issue.net among them), {len(opaque)} opaque directories (pam.d, colord, gnome-remote-desktop among them), "
     f"{len(sm) - len(whiteouts) - len(opaque)} other marks ({', '.join(sorted({k[1] for k in sm if k[1] not in ('whiteout', 'trusted.overlay.opaque')}))})",
     [r"^whiteout \S*/etc/whited-file: .* -> none", r"^whiteout \S*/etc/issue\.net: .* -> none", r"^trusted\.overlay\.opaque \S*/etc/pam\.d: 79 -> none",
      r"^trusted\.overlay\.origin \S*/etc/ssh: "]),
    ("the composed /etc (an overlay of the restored upper over a lower layer, trusted.overlay.*) shows what the source's shows", n_view,
     s_(WANTVIEW <= set(view) and not HIDDEN & set(view), f"source's view lacks {sorted(WANTVIEW - set(view))}, shows {sorted(HIDDEN & set(view))}"),
     f"{len(view)} paths; the whiteouts and opaque directories hide what they hid",
     [r"^whited-file hidden -> ", r"^issue\.net hidden -> ", r"^pam\.d/lower-file hidden -> "]),
    ("/etc's upper: the guest's own files and the restore marker etc/machine-id (0444)", n_etc,
     s_(mid.get("mode") == 0o444 and mid.get("size") == 33 and sum(1 for p in src if under(p, ETC)) >= 60, f"the source's etc/machine-id {mid}"),
     f"{sum(1 for p in src if under(p, ETC))} paths, no difference",
     [r"^missing: \S*/etc/machine-id$"]),
    ("the top level as the guest's: its mount points, symlinks, mode 0555, the confext workdir's work/ (mode 0)", n_top,
     s_(src.get(TREE, {}).get("mode") == 0o555 and src.get(f"{TREE}/bin", {}).get("target") == "usr/bin"
        and src.get(f"{WORKD}/work", {}).get("mode") == 0 and all(f"{TREE}/{x}" in src for x in ("boot", "dev", "proc", "run", "sys", "tmp", "usr")),
        f"the source's top level {sorted(p for p in src if p.count('/') == TREE.count('/') + 1 and under(p, TREE))}"),
     f"{sum(1 for p in src if p.count('/') == TREE.count('/') + 1 and under(p, TREE))} entries, no difference",
     [r"^mode: \S*/\.systemd-etc-workdir/work$"]),
    (f"the swap file swap/default-swap: sparse ({SWAPSIZE} bytes, 4 KiB written), nocow, 0600, its header", n_swap,
     s_(sw.get("size") == SWAPSIZE and sw.get("mode") == 0o600 and (sw.get("flags") or 0) & NOCOW and sw.get("holes") and sw.get("blocks", 1 << 62) <= 64,
        f"the source's swap file {sw}"),
     f"sha256 {sw.get('sha256', '?')[:16]}..., C, 0600, the restores' allocation at most 64 MiB ({', '.join(rd(d + '.swap').split(' ')[1] if rd(d + '.swap') else '?' for d in DIRS)} blocks)",
     [r"^size ", r"^mode "]),
    ("labels and UUIDs of both file systems", n_ids,
     s_("LABEL=BKOROOT" in rd("src.ids") and "LABEL=BKOESP" in rd("src.ids") and "UUID=9363-AB12" in rd("src.ids"), f"the source's {rd('src.ids').split()}"),
     f"{' '.join(rd('src.ids').split())}: made by mkfs as load makes them, kept by the restores",
     [r"11111111-2222-4333-8444-555555555555.* -> (?!.*11111111)", r"BKOESP.* -> (?!.*BKOESP)"]),
    ("the btrfs made as the guest's root (features, checksum, node and sector size)", n_btrfs,
     s_(like("src") == like("guest") and like("src")[0] is not None, f"source {like('src')}, guest {like('guest')}"),
     f"features {like('src')}", [r"^features "]),
    ("the ESP's UKIs: the guest's two, a counter name (+3), bytes, the addon directory", n_uki,
     s_({"gnomeos_51.1.efi", "gnomeos_51.1-66.efi", f"gnomeos_{VN}+3.efi", f"gnomeos_{VN}+3.efi.extra.d"} <= set(rd("src.uki").splitlines())
        and (src.get(f"{ESP}/EFI/Linux/gnomeos_51.1-66.efi") or {}).get("size", 0) > 200 << 20, f"the source's {rd('src.uki').split()}"),
     f"{', '.join(x for x in rd('src.uki').split() if x.endswith('.efi'))}",
     [rf"^gone gnomeos_{re.escape(VN)}\+3\.efi$", rf"^new gnomeos_{re.escape(VN)}\.efi$", r"content: \S*gnomeos_51\.1-66\.efi"]),
    ("the ESP (vfat, mounted at boot/ inside the backed-up path): shim, systemd-boot, loader/ (keys, credentials, random-seed)", n_esp,
     s_(sum(1 for p in src if under(p, ESP)) >= 30 and all(f"{ESP}/{x}" in src for x in ("EFI/BOOT/BOOTX64.EFI", "EFI/org.gnome.os/shimx64.efi",
        "EFI/systemd/systemd-bootx64.efi", "loader/keys/auto/PK.auth", "loader/random-seed", "loader/entries.srel"))
        and any(re.search(r" vfat .*fmask=0177", l) for l in rd("src.mounts").splitlines()), "the source's ESP"),
     f"{sum(1 for p in src if under(p, ESP))} paths (the guest's loaders among them), no difference",
     [rf"missing: \S*gnomeos_{re.escape(VN)}\+3\.efi"]),
    ("FAT attributes (read-only, hidden, system, archive)", n_fat,
     s_(len(js("src.fat.json") or {}) >= 30, "the source's FAT record"),
     f"{len(js('src.fat.json') or {})} paths, attributes {sorted({hex(v) for v in (js('src.fat.json') or {}).values()})}",
     [r"^attrs/hidden 0x22 -> 0x20"]),
    ("the guest's own /var and /root (journal, NetworkManager, gdm, extensions.mutable's etc link)", n_state,
     s_(sum(1 for p in src if under(p, VAR)) >= 50 and f"{VAR}/lib/extensions.mutable/etc" in src and f"{ROOTH}/.ssh/authorized_keys" in src,
        "the source's /var and /root"),
     f"{sum(1 for p in src if under(p, VAR))} and {sum(1 for p in src if under(p, ROOTH))} paths, no difference",
     [r"^missing: \S*/root/\.ssh"]),
    ("the home and srv subvolumes' contents", n_home,
     s_(f"{HOME}/doc" in src and src[f"{HOME}/doc"].get("uid") == 1000, "the source's home"),
     f"{sum(1 for p in src if under(p, f'{TREE}/home') or under(p, f'{TREE}/srv'))} paths, no difference",
     [r"content: \S*/home/tester/changed"]),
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
line("FAIL" if bad or status.get("restore-bad") != "0" else "PASS", "a restore broken on purpose is caught (plain mkfs, no subvolumes; whiteouts, marks, the marker, the swap file, bytes, names, attributes changed)",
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
line("FAIL" if bad else "PASS", "sparse marks (unix.sparse)", "; ".join(bad)[:600] if bad else f"{sum(1 for p, e in src.items() if e.get('holes'))} sparse files marked by both tools (the swap file among them)")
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
line("FAIL" if bad else "PASS", "restore over existing (immutable and append-only files, a whiteout now a file, opaque moved, the marker and the workdir changed, a UKI changed, a counter name gone)",
     "; ".join(bad)[:900] if bad else "both tools put everything back")
nd, nbad = rd("nodes.diff").strip(), []
def nodemap(t): return {f[0]: dict(kv.partition("=")[::2] for kv in f[1:]) for f in (x.split("\t") for x in nodes[t].splitlines())}
na, nb = nodemap("restic"), nodemap("rustic")
for name in sorted(set(na) | set(nb)):
    x, y = dict(na.get(name, {"(none)": ""})), dict(nb.get(name, {"(none)": ""}))
    if x != y: nbad.append(f"{name}: " + ", ".join(f"{k} {x.get(k)} vs {y.get(k)}" for k in sorted(set(x) | set(y)) if x.get(k) != y.get(k)))
line("FAIL" if nbad or len(na) < 300 or status.get("nodes") != "0" else "PASS", "the two tools' snapshots are node-identical",
     "; ".join(nbad)[:1200] if nbad else f"{len(na)} nodes" if status.get("nodes") == "0" else f"{len(na)} nodes; {nd[:400]}")
sa = js("src-after.json")
d_ = diff("the backups (source before and after)", src, sa)
other = {k: v[:4] for k, v in ({"no record": []} if d_ is None else d_).items() if k != "atime (symlinks)"}
line("FAIL" if other else ("LIMIT" if d_ else "PASS"), "backups on the guest's own mounts (relatime) leave the source's atimes alone",
     json.dumps(other)[:600] if other else "only symlinks' atimes move: readlink(2) has no O_NOATIME (both BACKOTTER.md)" if d_ else "identical before and after both backups")
# Any line on the fixture's stderr: not every step of it says "skipped".
sk = [l for l in rd("fixture.err").splitlines() if not l.startswith("fixture: skipped: chattr -p ")]
sk += [f"fixture.sh {s} exit {status.get('fixture-' + s)}" for s in ("tree", "esp", "seal") if status.get("fixture-" + s) != "0"]
bad = bool(sk or rd("harness.err"))
line("FAIL" if bad else "PASS", "fixture made in full",
     f"harness: {sk[:6]} {rd('harness.err')[:300]}" if bad else f"{ns} paths; {rd('fixture.out').strip()}")
gf, sf = rd("guest.fat").strip(), rd("src.fatgeom").strip()
line("PASS" if gf and gf == sf else "FAIL", "scratch FAT ESP made like the guest's", f"guest {gf}, scratch {sf}")
bad = [f"{NAMES[d]}: {rd(d + '.fatgeom').strip()}" for d in DIRS if rd(d + ".fatgeom").strip() != sf]
line("FAIL" if bad else "PASS", "the targets' FAT geometry", "; ".join(bad) if bad else "as the source's")
line("LIMIT", "birth times (statx btime on btrfs and vfat)", "Linux can't set a birth time: neither tool keeps one on Linux (restic BACKOTTER.md, unix.birthtime)")
line("LIMIT", "whole-disk needs (GPT, the A/B usr and usr-verity raw partitions under /usr's dm-verity, NVRAM, the subvolumes' IDs, the boot)",
     "out of scope: whole-disk (HoltTest1 1Obscure, GN7, writes the raw slot partitions back byte for byte and boots both versions); "
     "here inner.sh makes the targets' subvolumes as load's plan does, and no restore writes under /usr")
json.dump([{"result": v, "need": n, "detail": d} for v, n, d in out], open(os.path.join(L, "results-guest.json"), "w"), indent=1)
for v, n, d in out: print(f"{v} {n}: " + d.replace("\n", "; ").encode("utf-8", "backslashreplace").decode())
