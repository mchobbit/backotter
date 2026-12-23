#!/usr/bin/env python3
"""Judge steamos3's check (inner.sh's logs): judge.py LOGDIR.  One
PASS/FAIL/LIMIT line per need, results-guest.json beside them.  LOGDIR has a
directory per label form (installer, image), each judged on its own and the
verdicts merged: a need FAILs when it does in either form.  Each of the
layout's needs is a function of one restore's records, so that the same
function is run on the restore broken on purpose ("bad"), where it has to
name what was broken: a function that says nothing there is a FAIL
(gnomeos51's judge, for SteamOS's eight file systems).  The restored top
level's ro and the compressed sizes are measured only: a LIMIT line each."""
import json, os, re, sys
import fsmeta  # beside this file

LOGS = sys.argv[1]
FORMS = [f for f in ("installer", "image") if os.path.isdir(os.path.join(LOGS, f))]
TREE = "up1/up2/tree"
OTHER = f"{TREE}/var/mnt"
UP = {"booted": f"{TREE}/var/lib/overlays/etc/upper", "other": f"{OTHER}/var/lib/overlays/etc/upper"}
PFX = f"{TREE}/home/deck/.local/share/Steam/steamapps/compatdata/220/pfx"
GAMES = f"{TREE}/home/deck/.local/share/Steam/steamapps/common"
# (the file system, where it is in the tree, what is mounted in it, what the broken restore's problems have to say)
PLACES = [
    ("the booted slot's rootfs", TREE, ["var", "efi", "esp", "home"], [r"^content: \S*/tree/usr/share/bko/text0$"]),
    ("the booted slot's var", f"{TREE}/var", ["mnt"], [r"^missing: \S*/upper/bko/sub/gone\.conf$", r"^content: \S*/lib/bko/empty$"]),
    ("the booted slot's efi", f"{TREE}/efi", [], [r"^missing: \S*/efi/bko/MixedCase\.Txt$"]),
    ("esp", f"{TREE}/esp", [], None),
    ("home", f"{TREE}/home", [], [r"^inode flags: \S*/drive_c/Empty$", r"^extra: \S*/home/bin-was$"]),
    ("the other slot's rootfs", OTHER, ["var", "efi"], [r"^content: \S*/var/mnt/usr/share/bko/random$"]),
    ("the other slot's var", f"{OTHER}/var", [], [r"^mode: \S*/var/mnt/var/lib/overlays/etc$"]),
    ("the other slot's efi", f"{OTHER}/efi", [], [r"^content: \S*/var/mnt/efi/bko/big$"]),
]
ABOVE = {".", "up1", "up1/up2"}
DIRS = ["rr", "uu", "ru", "ur"]
OVER = ["over-restic", "over-rustic"]
NAMES = {"rr": "restic->restic", "uu": "rustic->rustic", "ru": "restic->rustic", "ur": "rustic->restic",
         "over-restic": "restic over existing", "over-rustic": "rustic over existing", "bad": "broken restore"}
ORDER = ["esp", "efi-A", "efi-B", "rootfs-A", "rootfs-B", "var-A", "var-B", "home"]
LABELS = {"installer": ["esp", "efi", "efi", "rootfs", "rootfs", "var", "var", "home"],
          "image": ["esp", "efi-A", "efi-B", "rootfs", "rootfs", "var-A", "var-B", "home"]}
FSTYPES = ["vfat"] * 3 + ["btrfs"] * 2 + ["ext4"] * 3
KINDS = {
    "contents, types, sizes, symlink targets, names": ["missing", "extra", "type", "content", "symlink target"],
    "permission bits incl. setuid/setgid/sticky": ["mode"],
    "ownership incl. ids without names": ["owner"],
    "mtime and atime (ns; FAT: 2 s, date-only atimes)": ["mtime", "mtime (dirs)", "mtime (symlinks)", "atime", "atime (dirs)", "atime (symlinks)"],
    "device nodes (incl. rdev 0) and FIFOs": ["device number"],
    "hard links (but whiteouts', judged below)": ["hard links"],
    "file capabilities (v2 and v3)": ["capability"],
    "POSIX ACLs access + default": ["acl"],
    "user.* xattrs": ["user-xattr"],
    "trusted.* xattrs (trusted.overlay.* too)": ["trusted-xattr"],
    "other xattrs (security.bko, btrfs.compression)": ["other-xattr", "selinux"],
    "inode flags (i, a, d, A; btrfs c, m; ext4 F, D, T, j, S)": ["inode flags"],
    "sparse files and allocation": ["holes lost", "holes lost (sub-block)", "holes gained", "allocation lost"],
}


def under(p, sub): return p == sub or p.startswith(sub + "/")


def judge(form):
    """[(verdict, need, detail)] of one label form's logs; the needs are the same in both."""
    L, out = os.path.join(LOGS, form), []

    def read(p):
        try:
            with open(p, errors="replace") as f: return f.read()
        except OSError: return ""
    def rd(n): return read(os.path.join(L, n))
    def top(n): return read(os.path.join(LOGS, n))          # (what both forms share: the guest's facts)
    def js(n, r=rd):
        try: return json.loads(r(n))
        except ValueError: return None
    def jl(n, r=rd):                                        # one JSON value a line
        try: return [json.loads(l) for l in r(n).splitlines()]
        except ValueError: return []
    def line(v, need, detail): out.append((v, need, detail))
    def s_(cond, what): return [] if cond else [what]

    status = dict(l.split() for l in rd("status").splitlines() if len(l.split()) == 2)
    src = js("src.json") or {}
    full = {d: js(d + ".json") for d in DIRS + OVER + ["bad"]}
    sockets = {p for p in src if src[p]["type"] == "socket"}
    def is_wh(e): return e["type"] == "chardev" and e.get("rdev") == [0, 0]
    # overlayfs links every whiteout it makes to one in its workdir.
    whl = {p for p in src if is_wh(src[p]) and src[p].get("links")}
    lost = {}
    def diff(d, a, b):
        if not a or not b: return None
        res = {}
        for k, ps in fsmeta.differences(a, b).items():
            keep = [p for p in ps if not (k == "missing" and p in sockets)]
            if k == "hard links":
                wh = [p for p in keep if p in whl]
                if wh and d != "bad": lost[d] = wh
                keep = [p for p in keep if p not in whl]
            if keep: res[k] = keep
        return res
    diffs = {d: diff(d, src, full[d]) for d in full}
    def in_tree(ps): return [p for p in ps if under(p, TREE)]

    # --- The layout's needs, each a function of one restore -------------------
    def n_ids(d):
        a, b = rd("src.ids").splitlines(), rd(d + ".ids").splitlines()
        return [f"{x} -> {y}" for x, y in zip(a, b) if x != y] if len(a) == len(b) == 8 else [f"no labels: {b}"]
    def n_fold(d):
        a, b = js("src.casefold.json") or {}, js(d + ".casefold.json")
        if b is None: return [f"no record {rd(d + '.casefold.err')[-200:]}"]
        bad = [f"{p}: {'+F' if a.get(p, [0])[0] else 'no +F' if p in a else 'absent'} -> {'+F' if b.get(p, [0])[0] else 'no +F' if p in b else 'absent'}"
               for p in sorted(set(a) | set(b)) if (a.get(p) or [None])[0] != (b.get(p) or [None])[0]]
        return bad + [f"{p}: {n!r} in the other case {'found' if f else 'not found'} -> {'found' if b[p][1].get(n) else 'not found'}"
                      for p in sorted(set(a) & set(b)) for n, f in sorted(a[p][1].items()) if n in b[p][1] and b[p][1][n] != f]
    def marks(rec, slot):
        """The overlay's marks: whiteouts (character devices 0:0) and every trusted.overlay.* attribute."""
        m = {}
        for p, e in (rec or {}).items():
            if not under(p, UP[slot]): continue
            q = p[len(UP[slot]) + 1:] or "."
            if is_wh(e): m[(slot, q, "whiteout")] = (oct(e["mode"]), e["uid"], e["gid"], e["mtime"])
            for x, v in e["xattrs"].items():
                if x.startswith("trusted.overlay."): m[(slot, q, x)] = v
        return m
    def allmarks(rec): return {**marks(rec, "booted"), **marks(rec, "other")}
    def n_marks(d):
        a, b = allmarks(src), allmarks(full[d])
        return [f"{k[2]} {k[0]}:{k[1]}: {a.get(k, 'none')} -> {b.get(k, 'none')}" for k in sorted(set(a) | set(b)) if a.get(k) != b.get(k)]
    def n_view(d):
        res = []
        for v, slot in (("self", "booted"), ("other", "other")):
            a, b = js(f"src.view-{v}.json"), js(f"{d}.view-{v}.json")
            if not a or not b: res.append(f"{slot}: no view: {rd(f'{d}.view-{v}.err')[:200]}"); continue
            res += [f"{slot}: {p} {'hidden' if p not in a else a[p]} -> {'hidden' if p not in b else b[p]}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
        return res
    FAT = {"esp": "esp", "efi": "efi", "var-mnt-efi": "the other efi"}
    def n_fat(d):
        res = []
        for f, name in FAT.items():
            a, b = js(f"src.fat-{f}.json"), js(f"{d}.fat-{f}.json")
            if not a or not b: res.append(f"{name}: no FAT record"); continue
            res += [f"{name}: {p} {hex(a[p]) if p in a else 'none'} -> {hex(b[p]) if p in b else 'none'}" for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
        return res
    def made(s):
        # (COMPRESS_LZO, COMPRESS_ZSTD: the data's, not mkfs's.)
        return None if not s or s.get("incompat") is None else (hex(s["incompat"] & ~0x18), s["compat_ro"], s["csum"], s["nodesize"], s["sectorsize"])
    def ext(e): return {k: v for k, v in (e or {}).items() if k != "features"}
    def n_made(d):
        bad = [f"{k}: {made(x)} -> {made(y)}" for k, x, y in zip(("rootfs-A", "rootfs-B"), jl("src.super"), jl(d + ".super")) if made(x) != made(y)]
        bad += [f"{k}: {x} -> {y}" for k, x, y in zip(("var-A", "var-B", "home"), jl("src.ext"), jl(d + ".ext")) if x != y]
        if len(jl(d + ".super")) != 2 or len(jl(d + ".ext")) != 3: bad.append("no record")
        return bad + s_(rd(d + ".fatgeom") == rd("src.fatgeom"), f"FAT geometry {rd('src.fatgeom').split()} -> {rd(d + '.fatgeom').split()}")
    def belongs(p, at, inner): return under(p, at) and not any(under(p, f"{at}/{m}") for m in inner)
    def n_fs(at, inner):
        def f(d):
            if diffs[d] is None: return ["no record"]
            return [f"{k}: {p}" for k, ps in diffs[d].items() for p in ps if belongs(p, at, inner)]
        return f

    sm, bo, ot = allmarks(src), marks(src, "booted"), marks(src, "other")
    def has(m, slot, p, x): return (slot, p, x) in m
    opq, red, org, meta = (f"trusted.overlay.{x}" for x in ("opaque", "redirect", "origin", "metacopy"))
    fold = js("src.casefold.json") or {}
    ci = [p for p in fold if fold[p][0]]
    deck = "deck/.local/share/Steam/steamapps"
    plain = [f"{deck}/compatdata/220/pfx/drive_c/Plain", "deck/case"]
    found = sum(1 for p in ci for f in fold[p][1].values() if f)
    vs, vo = js("src.view-self.json") or {}, js("src.view-other.json") or {}
    gsup, gvar, ghome = js("guest.super", top), js("guest.ext-var", top), js("guest.ext-home", top)
    ss, se = jl("src.super"), jl("src.ext")
    ids = [l.split() for l in rd("src.ids").splitlines()]
    nm = {x: sum(1 for k in sm if k[2] == x) for x in sorted({k[2] for k in sm})}
    nfat = {f: len(js(f"src.fat-{f}.json") or {}) for f in FAT}
    # (need, function, what the source has to be (problems), the summary, what
    # the broken restore's problems have to say (regular expressions))
    needs = [
        ("labels and UUIDs (volume IDs) of the eight file systems, in both label forms", n_ids,
         s_([x[:3] for x in ids] == [list(x) for x in zip(ORDER, FSTYPES, LABELS[form])] and len({x[3] for x in ids if len(x) > 3}) == 8, f"the source's {ids}"),
         f"{form}: {' '.join(LABELS[form])}, eight different IDs, made by mkfs as load makes them, kept by the restores",
         [r"^esp vfat esp BC0A-0001 -> ", r"^var-B ext4 \S+ 22222222\S+ -> ", r"^rootfs-A btrfs rootfs 11111111\S+ -> ", r"^home ext4 home 33333333\S+ -> "]),
        ("the file systems made like the guest's (btrfs features, node and sector size; ext4 casefold encoding, block and inode size; FAT geometry)", n_made,
         s_(len(ss) == 2 and made(gsup) and all(made(x) == made(gsup) for x in ss), f"btrfs {[made(x) for x in ss]}, the guest's {made(gsup)}")
         + s_(len(se) == 3 and gvar and ext(se[0]) == ext(se[1]) == ext(gvar), f"var {[ext(x) for x in se[:2]]}, the guest's {ext(gvar)}")
         + s_(len(se) == 3 and ghome and ext(se[2]) == ext(ghome) and "casefold" in se[2]["features"], f"home {se[2:]}, the guest's {ghome}")
         + s_(rd("src.fatgeom") == top("guest.fat") != "", f"FAT {rd('src.fatgeom').split()}, the guest's {top('guest.fat').split()}"),
         f"btrfs {made(gsup)}, home's encoding {(ghome or {}).get('Character encoding')}"
         + "".join(f"; {n}'s features differ from the guest's (not judged): {' '.join(sorted(set(a['features']) ^ set(b['features'])))}"
                   for n, a, b in (("var", gvar, se and se[0]), ("home", ghome, se and se[-1])) if a and b and a["features"] != b["features"]),
         [r"^rootfs-A: ", r"^rootfs-B: "]),
        ("home's +F (casefold) directories: the flag on the same directories, names found in the other case where they were", n_fold,
         s_({f"{deck}/common", f"{deck}/common/Half-Life 2/bin", f"{deck}/compatdata/220/pfx/drive_c/Empty", f"{deck}/compatdata/220/pfx/drive_c/windows/System32"} <= set(ci)
            and all(p in fold and not fold[p][0] for p in plain) and found >= 15 and not any(f for p in fold if not fold[p][0] for f in fold[p][1].values()),
            f"the source's +F directories {ci[:20]}, {found} names found in the other case"),
         f"{len(ci)} directories with +F (one empty, one with other flags and an ACL), {len(fold) - len(ci)} without (one below a +F one, one with readme, README and ReadMe); {found} names found in the other case",
         [r"drive_c/Empty: \+F -> no \+F$", r"Half-Life 2/bin: \+F -> no \+F$", r"^deck/\.steam-new: absent -> \+F$", r"Half-Life 2/bin: 'Engine\.DLL' in the other case found -> not found$"]),
        ("both /etc uppers: the overlay's marks (whiteouts char 0:0, opaque directories, every other trusted.overlay.* xattr)", n_marks,
         s_(all(has(m, s, p, x) for m, s in ((bo, "booted"), (ot, "other"))
                for p, x in (("bko/deleted.conf", "whiteout"), ("bko/olddir", "whiteout"), ("bko/replaced.d", opq), ("bko/newdir", red), ("bko/modified.conf", org), ("bko/chmod.conf", meta)))
            and has(bo, "booted", "bko/sub/gone.conf", "whiteout") and has(bo, "booted", "bko/whited-owned", "whiteout") and has(ot, "other", ".", org),
            f"the source's marks {nm}; on the other upper's root: {sorted(k[2] for k in ot if k[1] == '.')}"),
         ", ".join(f"{k} x{v}" for k, v in nm.items()) + "; the other slot's upper root marked by the index (3.8's overlay). Kept as they were: pointing the origins at the restored /etc is load's (bko-holt ovl-origin, S9)",
         [r"^whiteout booted:bko/deleted\.conf: .* -> none", r"^whiteout booted:bko/sub/gone\.conf: .* -> none", r"^trusted\.overlay\.opaque booted:bko/replaced\.d: \S+ -> none",
          r"^trusted\.overlay\.redirect booted:bko/newdir: ", r"^trusted\.overlay\.origin other:\.: \S+ -> none"]),
        ("each slot's composed /etc (its upper over its rootfs' /etc, mounted read-only) shows what the source's shows", n_view,
         s_({"keep.conf", "added.conf", "newdir/x.conf", "newdir/y/z.conf", "replaced.d/new.conf", "merged.d/lower.conf", "merged.d/upper.conf", "sub/stay.conf"} <= set(vs)
            and not {"deleted.conf", "olddir", "replaced.d/a.conf", "sub/gone.conf", "whited-owned"} & set(vs)
            and {"keep.conf", "newdir/y/z.conf", "replaced.d/o-new.conf"} <= set(vo) and not {"deleted.conf", "olddir", "replaced.d/a.conf"} & set(vo)
            and vs.get("chmod.conf", [""])[0] == "0o100600" and vo.get("chmod.conf", [""])[0] == "0o100640",
            f"the source's views: {sorted(vs)[:30]}, {sorted(vo)[:30]} {rd('src.view-self.err')[:200]} {rd('src.view-other.err')[:200]}"),
         f"{len(vs)} and {len(vo)} paths in etc/bko: whiteouts and opaque directories hide, the redirect and the metacopy files lead to the rootfs",
         [r"^booted: deleted\.conf hidden -> ", r"^booted: sub/gone\.conf hidden -> ", r"^booted: replaced\.d/a\.conf hidden -> ", r"^booted: newdir/x\.conf .* -> hidden"]),
        ("FAT attributes (read-only, hidden, system, archive) on esp and both efi", n_fat,
         s_(min(nfat.values()) >= 15 and (js("src.fat-esp.json") or {}).get("bko/attrs/hidden") == 0x22, f"the source's FAT records {nfat}"),
         f"{sum(nfat.values())} paths", [r"^esp: bko/attrs/hidden 0x22 -> 0x20$"]),
    ]
    LEAST = {"home": 100, "esp": 20, "the booted slot's efi": 20, "the other slot's efi": 20}
    for name, at, inner, want in PLACES:
        n = sum(1 for p in src if belongs(p, at, inner))
        needs.append((f"the files of {name}", n_fs(at, inner), s_(n >= LEAST.get(name, 200), f"only {n} paths in the source"), f"{n} paths, no difference", want or []))
    for need, f, srcbad, good, _ in needs:
        bad = [f"source: {x}" for x in srcbad]
        for d in DIRS + OVER: bad += [f"{NAMES[d]}: {x}" for x in f(d)[:4]]
        line("FAIL" if bad else "PASS", need, "; ".join(bad)[:1200] if bad else f"{good}; 4 directions and 2 restores over existing")
    bad, n = [], 0
    for need, f, _, _, want in needs:
        got = f("bad")
        for w in want:
            n += 1
            if not any(re.search(w, x) for x in got): bad.append(f"{need}: not caught: /{w}/ in {got[:3]}")
    st = status.get("restore-bad")
    line("FAIL" if bad or st != "0" else "PASS", "a restore broken on purpose is caught (plain mkfs; +F, whiteouts, marks, bytes, names, modes, FAT attributes changed)",
         "; ".join(bad)[:1200] if bad else f"{n} planted faults, each named by its own need's check" if st == "0" else f"the restore itself exited {st}")

    bad = []
    for d in DIRS:
        a, b = vs, js(d + ".viewrw.json")
        if not a or not b: bad.append(f"{NAMES[d]}: no view: {rd(d + '.viewrw.err')[:200]}"); continue
        x = [p for p in sorted(set(a) | set(b)) if a.get(p) != b.get(p)]
        if x: bad.append(f"{NAMES[d]}: {x[:4]}")
        if rd(d + ".viewrw.write").strip() != "ok": bad.append(f"{NAMES[d]}: writing through it: {rd(d + '.viewrw.err')[:200]}")
    line("FAIL" if bad else "PASS", "the booted slot's restored /etc mounted read-write as its initrd mounts it (index=off)",
         "; ".join(bad)[:900] if bad else f"4 directions (rr and uu after the restores over existing): {len(vs)} paths as in the source's view, a new file and a delete (a whiteout) written through it")

    # --- fsmeta's needs, over the whole tree ----------------------------------
    ns = len(in_tree(src))
    known = {k for ks in KINDS.values() for k in ks} | {"project ID"}
    def got(d): return {"no record": [TREE]} if diffs[d] is None else diffs[d]
    for need, kinds in KINDS.items():
        bad = []
        for d in DIRS:
            for k in kinds + ["no record"]:
                ps = in_tree(got(d).get(k, []))
                if ps: bad.append(f"{NAMES[d]}: {k} {len(ps)} e.g. {ps[:3]!r}")
        line("FAIL" if bad or ns < 1000 else "PASS", need, "; ".join(bad)[:900] if bad else f"4 directions, {ns} source paths")
    bad = [f"{NAMES[d]}: {k} {ps[:3]}" for d in DIRS for k, ps in got(d).items() if k not in known]
    line("FAIL" if bad else "PASS", "no other difference fsmeta.py knows", "; ".join(bad)[:600] if bad else "4 directions")
    line("PASS" if whl and not lost else "LIMIT" if whl else "FAIL", "hard-linked whiteouts (overlayfs links each whiteout it makes to its workdir's one)",
         "no hard-linked whiteout in the source" if not whl else f"{len(whl)} in the source, linked in every restore" if not lost else
         f"{len(whl)} in the source, each a char 0:0 node of its own in {', '.join(NAMES[d] for d in lost)}: both tools link regular files only, as upstream; to overlayfs a whiteout is one either way (the composed /etc above)")
    nodes = {t: rd(f"nodes-{t}.txt") for t in ("restic", "rustic")}
    rel = {p[len(TREE) + 1:] for p in sockets}
    bad = [f"socket in {t} snapshot" for t in nodes if any(x.split("\t")[0] in rel for x in nodes[t].splitlines())]
    bad += [f"{NAMES[d]} made a socket" for d in DIRS if full[d] and sockets & set(full[d])]
    line("FAIL" if bad or len(sockets) < 5 else "PASS", "sockets skipped (decision)", "; ".join(bad) if bad else f"{len(sockets)} in the source, in no snapshot and no restore")
    bad = []
    for t in nodes:
        names = {x.split("\t")[0]: x for x in nodes[t].splitlines()}
        for p, e in src.items():
            if under(p, TREE) and e["type"] == "file" and e.get("holes") and "unix.sparse" not in names.get(p[len(TREE) + 1:], ""): bad.append(f"{t}: {p}")
    line("FAIL" if bad else "PASS", "sparse marks (unix.sparse)", f"{len(bad)}: " + "; ".join(bad[:6])[:600] if bad else f"{sum(1 for e in src.values() if e.get('holes'))} sparse files marked by both tools")
    wantst = ["backup-restic", "backup-rustic", "dry-restic", "dry-rustic"] + [f"restore-{d}" for d in DIRS] + [f"restore-{o}" for o in OVER]
    bad = [f"{k}={status.get(k)}" for k in wantst if status.get(k) != "0"]
    for k in wantst:
        m = [x for x in rd(k + ".log").splitlines() if re.search(r"(?i)warn|error|fail|ignor|socket|not restored", x)]
        if m: bad.append(f"{k}: {m[:2]}")
    line("FAIL" if bad else "PASS", "backups and restores exit 0 without warnings", "; ".join(bad)[:900] if bad else "2 backups, 2 dry runs, 4 restores, 2 restores over existing")
    bad = []
    for d in DIRS:
        ks = sorted({k for k, ps in got(d).items() for p in ps if p in ABOVE or k == "no record"})
        if ks: bad.append(f"{NAMES[d]}: {ks}")
    line("FAIL" if bad else "PASS", "metadata of the directories above the backed-up path", "; ".join(bad) if bad else "up1 (0710, 1234:5678, xattr) and up1/up2 (1755, trusted xattr), times too")
    bad = [f"{NAMES[o]}: {k} {in_tree(ps)[:3]}" for o in OVER for k, ps in got(o).items() if in_tree(ps)]
    bad += [f"{NAMES[o]}: not changed before it: {x}" for o in OVER for x in ("upper", "casefold tree", "the rest") if f"{x} changed" not in rd(o + ".before")]
    line("FAIL" if bad else "PASS", "restore over existing (immutable and append-only files, a whiteout now a file, the opaque mark moved, files under +F directories and on FAT changed or gone)",
         "; ".join(bad)[:900] if bad else "both tools put everything back")
    nbad = []
    def nodemap(t): return {f[0]: dict(kv.partition("=")[::2] for kv in f[1:]) for f in (x.split("\t") for x in nodes[t].splitlines())}
    na, nb = nodemap("restic"), nodemap("rustic")
    for name in sorted(set(na) | set(nb)):
        x, y = dict(na.get(name, {"(none)": ""})), dict(nb.get(name, {"(none)": ""}))
        if x != y: nbad.append(f"{name}: " + ", ".join(f"{k} {x.get(k)} vs {y.get(k)}" for k in sorted(set(x) | set(y)) if x.get(k) != y.get(k)))
    line("FAIL" if nbad or len(na) < 1000 or status.get("nodes") != "0" else "PASS", "the two tools' snapshots are node-identical",
         "; ".join(nbad)[:1200] if nbad else f"{len(na)} nodes" if status.get("nodes") == "0" else f"{len(na)} nodes; {rd('nodes.diff').strip()[:400]}")
    d_ = diff("after", src, js("src-after.json"))
    other = {k: v[:4] for k, v in ({"no record": []} if d_ is None else d_).items() if k != "atime (symlinks)"}
    line("FAIL" if other else "LIMIT" if d_ else "PASS", "backups on the guest's own mounts (relatime) leave the source's atimes alone",
         json.dumps(other)[:600] if other else "only symlinks' atimes move: readlink(2) has no O_NOATIME (both BACKOTTER.md)" if d_ else "identical before and after both backups")
    sk = rd("fixture.err").splitlines()
    if status.get("fixture") != "0": sk.append(f"fixture.sh exit {status.get('fixture')}")
    bad = bool(sk or rd("harness.err") or top("harness.err"))
    line("FAIL" if bad else "PASS", "fixture made in full", f"harness: {sk[:6]} {rd('harness.err')[:300]} {top('harness.err')[:300]}" if bad else f"{ns} paths")
    def gpt(n): return [(x[3], x[4], x[5], x[2] if x[5] != "home" else "") for x in (l.split() for l in top(n).splitlines()[1:])]
    g, s = gpt("guest.gpt"), gpt("scratch.gpt")[:8]
    ok = g == s and [x[2] for x in g] == ORDER
    line("PASS" if ok else "FAIL", "the scratch disk's eight partitions made like the guest's (GPT names, types, sizes but home's)",
         ", ".join(f"{x[2]} {x[0][:8]}" for x in s) if ok else f"guest {g}, scratch {s}")

    # --- Measured, not judged, and what is out of scope ------------------------
    ros = {d: " ".join(x.partition("ro=")[2] or x for x in rd(d + ".ro").splitlines()) for d in ["src"] + DIRS + OVER}
    if ros["src"] != "true true": line("FAIL", "the source's rootfs' top levels are read-only (ro true)", ros["src"])
    else: line("PASS", "the source's rootfs' top levels are read-only (ro true)", f"both; the guest's own /: {' '.join(top('guest.ro').split())}")
    line("LIMIT", "the restored rootfs' top levels' ro property (measured only)",
         "ro is the subvolume's, not a file's, so no archiver keeps it and load sets it last (S3): booted and other slot: source " + "; ".join(f"{NAMES.get(d, '')} {v}".strip() for d, v in ros.items()))
    def used(d):
        u = jl(d + ".used")
        return " + ".join(f"{(x.get('data') or 0) / 2**20:.0f}" for x in u) + " MiB" if len(u) == 2 else "not measured"
    u = jl("src.used")
    line("LIMIT", "the rootfs' compressed sizes (measured only)",
         "mounted with compress-force=zstd; the rest is load's and the guest's own disk's (S4). Data on disk, booted + other slot: source " + used("src")
         + (f" (of {' + '.join(str(x['apparent'] >> 20) for x in u)} MiB)" if len(u) == 2 else "") + "".join(f"; {NAMES[d]} {used(d)}" for d in DIRS + OVER))
    line("LIMIT", "project IDs", "btrfs and FAT have none, and neither var nor home has the ext4 project feature: none is made")
    line("LIMIT", "birth times (statx btime on btrfs, ext4 and vfat)", "Linux can't set a birth time: neither tool keeps one on Linux (restic BACKOTTER.md, unix.birthtime)")
    line("LIMIT", "whole-disk needs (GPT, the two slots' chainloader configuration, NVRAM, the boot)",
         "out of scope: whole-disk (HoltTest1 1Obscure, S7, recreates the disk and boots both slots); here inner.sh makes the partitions and file systems as load's plan does")
    return out


RANK = {"PASS": 0, "LIMIT": 1, "FAIL": 2}
merged = {}
for form in FORMS:
    for v, n, d in judge(form): merged.setdefault(n, []).append((form, v, d))
out = [("FAIL", "harness: no label form ran", LOGS)] if not FORMS else []
for n, rs in merged.items():
    v = max((r[1] for r in rs), key=RANK.get)
    missing = [f for f in FORMS if f not in [r[0] for r in rs]]
    if missing: v, rs = "FAIL", rs + [(f, "FAIL", "this need was not judged") for f in missing]
    rs = [r for r in rs if r[1] == v]           # (only what makes the verdict)
    out.append((v, n, rs[0][2] if len(rs) == len(FORMS) and len({r[2] for r in rs}) == 1 else " || ".join(f"[{r[0]}] {r[2]}" for r in rs)))
ran = {}
try:
    with open(os.path.join(LOGS, "status")) as f: ran = dict(l.split() for l in f if len(l.split()) == 2)
except OSError: pass
out.append(("PASS" if ran.get("nonroot") == "0" else "FAIL", "the non-root run ended", f"nonroot-inner.sh exit {ran.get('nonroot')} (its lines: verdict.py's, beside these)"))
with open(os.path.join(LOGS, "results-guest.json"), "w") as f: json.dump([{"result": v, "need": n, "detail": d} for v, n, d in out], f, indent=1)
for v, n, d in out: print(f"{v} {n}: " + d.replace("\n", "; ").encode("utf-8", "backslashreplace").decode())
