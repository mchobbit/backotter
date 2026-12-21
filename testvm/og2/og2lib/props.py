"""S2's host properties and og2 replay / regress for the property kinds (ottergrind2.md §4.2, §5.4;
OG2-5, OG2-11b).

Job class `prop` (jobs.BUILT).  Its targets:
  prop.P2-host     holt's base64, unbase64, crc32 and sha256 (og2-replay's `prop cases bytes`)
                   against Python's base64, zlib and hashlib.
  prop.P3-quoting  holt's shell_quote (`prop cases quote`) read back by each shell here (dash, bash,
                   /bin/sh; params "shells" names others, by absolute path): `printf %s QUOTED` must
                   print the string.
  prop.P5-glibc    holt's POSIX TZ rules (`prop cases time`) against glibc: TZ=RULE, tzset,
                   localtime's tm_gmtoff and tm_zone at each instant.
  prop.P6-tables   writetable's images (`prop cases tables`, sparse files in RAM) read by sfdisk
                   --json and checked by sgdisk -v; the in-process read_table check rides along.
  prop.P7-mkfs     random mkfs options (label, UUID, block and inode sizes) on sparse files, as the
                   job's user (no root): holt's probe (`og2-replay prop probe`) against what was
                   asked, blkid -p, dumpe2fs -h, xfs_db, btrfs inspect-internal dump-super.  P7's md
                   and LVM layers need root and a kernel of their own: OG2-7's fault guest
                   (jobs catalog: faultguest prop.P7-mdlvm), never this job (mdlvm_hook).
  bb.P8.FS, bb.P9.FS  restic-bko / rustic-bko parity on loop images: og2lib/parity.py.
The in-process halves (P1-P6) are og2-targets' prop_* fuzz targets (S1's job class, fuzz).

Each finding is an oracle finding {oracle, path, class, module} whose input is the case
(KEEP/artifacts/cases/N.case: {v, target, case, shells|tools}); at most CASES_PER_SIG cases a SIG a
job.  The job runs batches of COUNT cases (seed, seed+1, ...) until its wall time less a margin.

og2 replay (rm.replay) hands a property host SIG or a [bb] fork SIG to replay_one: the case again
(parity.replay_case for [bb]).  og2 regress (regress.regress) hands them to regress_one: the case is
committed as testvm/og2/cases/SIG.case, which replay_cases() reruns; a [bb] SIG's case expects the
failure and goes with its fork item (og2 fork-item), never to a fixer.

Runner: the one place commands run (local.Runner; tests give a fake).
"""

import base64
import hashlib
import json
import os
import random
import re
import shutil
import sys
import time
import zlib

from . import OG2_DIR, Og2Error, host_root, read_json, write_json
from . import local as LC
from . import sig as SIG

HOST_TARGETS = ("prop.P2-host", "prop.P3-quoting", "prop.P5-glibc", "prop.P6-tables", "prop.P7-mkfs")
CASE_KIND = {"prop.P2-host": "bytes", "prop.P3-quoting": "quote", "prop.P5-glibc": "time",
             "prop.P6-tables": "tables"}
COUNT = 200
CASES_PER_SIG = 3
SBIN = ("/usr/sbin", "/sbin", "/usr/bin", "/bin")
SHELLS = ("/bin/dash", "/usr/bin/dash", "/bin/bash", "/usr/bin/bash", "/bin/sh")
CASES_DIR = os.path.join(OG2_DIR, "cases")


def find_tool(name, tools=None):
    """NAME's absolute path: the job's tools map first, else the usual sbin and bin dirs; None."""
    p = (tools or {}).get(name)
    if p:
        return p if os.path.isabs(p) and os.access(p, os.X_OK) else None
    for d in SBIN:
        q = os.path.join(d, name)
        if os.access(q, os.X_OK):
            return q
    return None


def finding(oracle, path, cls, module, detail):
    return {"oracle": oracle, "path": path, "class": cls, "module": module, "detail": str(detail)[:600]}


# --- P2: holt's bytes against Python's ------------------------------------------------------------

def pad_class(b64):
    return "pad2" if b64.endswith("==") else "pad1" if b64.endswith("=") else "nopad"


def check_bytes(c, ctx=None):
    b = bytes.fromhex(c["hex"])
    out = []
    if base64.b64encode(b).decode() != c["b64"]:
        out.append(finding("python", "bytes.base64", pad_class(c["b64"]), "bytes",
                           f"holt {c['b64']!r}, Python {base64.b64encode(b).decode()!r}"))
    if c.get("unb64") != c["hex"]:
        out.append(finding("python", "bytes.unbase64", pad_class(c["b64"]), "bytes",
                           f"unbase64({c['b64']!r}) = {c.get('unb64')!r}, the bytes were {c['hex']!r}"))
    if zlib.crc32(b) != c["crc32"]:
        out.append(finding("python", "bytes.crc32", "len%d" % min(len(b), 64), "bytes",
                           f"holt {c['crc32']:#x}, zlib {zlib.crc32(b):#x} over {len(b)} byte(s)"))
    if hashlib.sha256(b).hexdigest() != c["sha256"]:
        out.append(finding("python", "bytes.sha256", "len%d" % min(len(b), 64), "bytes",
                           f"holt {c['sha256']}, hashlib {hashlib.sha256(b).hexdigest()} over {len(b)} byte(s)"))
    return out


# --- P3: shell_quote read back by the shells -----------------------------------------------------

def shells_of(params, ctx=None):
    got, seen = [], set()
    for s in (params or {}).get("shells") or SHELLS:
        if os.path.isabs(s) and os.access(s, os.X_OK):
            r = os.path.realpath(s)
            if r not in seen:
                seen.add(r)
                got.append(s)
    return got


def _printed(runner, sh, quoted):
    rc, out = runner.cmd([sh, "-c", "printf %s " + quoted], timeout=20)
    return rc, out


def check_quote_batch(cases, shells, runner):
    """[(case, [finding])]: one script a shell for the batch; a case is run alone only when the
    batch's answer is off (a broken quote may end the script's syntax)."""
    res = {i: [] for i in range(len(cases))}
    for sh in shells:
        script = "".join(f"printf %s {c['quoted']}; printf '\\001\\002\\003'\n" for c in cases)
        rc, out = runner.cmd([sh, "-c", script], timeout=120)
        parts = out.split("\x01\x02\x03")
        whole = rc == 0 and len(parts) == len(cases) + 1
        for i, c in enumerate(cases):
            want = bytes.fromhex(c["hex"]).decode("utf-8", "replace")
            if whole and parts[i] == want:
                continue
            rc1, got = _printed(runner, sh, c["quoted"])
            if rc1 == 0 and got == want:
                continue
            res[i].append(finding("shell", "quoting.sh", c.get("class") or "plain", "load",
                                  f"{os.path.basename(sh)} -c 'printf %s {c['quoted']}' printed {got[:120]!r} "
                                  f"(exit {rc1}), the string was {want[:120]!r}"))
    return [(cases[i], res[i]) for i in range(len(cases))]


# --- P5: holt's TZ rules against glibc ------------------------------------------------------------

GLIBC_CHILD = r"""
import json, os, sys, time
out = []
for c in json.load(sys.stdin):
    os.environ["TZ"] = c["rule"]
    time.tzset()
    out.append([[time.localtime(t).tm_gmtoff, time.localtime(t).tm_zone] for t in c["at"]])
print(json.dumps(out))
"""


def check_time_batch(cases, runner, python=None):
    todo = [c for c in cases if c.get("ours") is not None]
    res = {id(c): [] for c in cases}
    if todo:
        p = os.path.join(_scratch(), "tz-batch.json")
        with open(p, "w", encoding="utf-8") as f:
            json.dump([{"rule": c["rule"], "at": c["at"]} for c in todo], f)
        rc, out = runner.cmd(["sh", "-c", f'exec "$0" -c "$1" < "$2"', python or sys.executable, GLIBC_CHILD, p],
                             timeout=300)
        try:
            got = json.loads(out.strip().splitlines()[-1])
        except (ValueError, IndexError):
            raise Og2Error(f"the glibc child: exit {rc}: {LC.tail(out, 5)}")
        for c, g in zip(todo, got):
            for t, ours, theirs in zip(c["at"], c["ours"], g):
                if list(ours) != list(theirs):
                    cls = "glibc-refuses" if list(theirs) == [0, "UTC"] and not c["rule"].startswith("UTC") \
                        else "offset" if ours[0] != theirs[0] else "abbreviation"
                    res[id(c)].append(finding("glibc", "tz.at", cls, "tz",
                                              f"TZ={c['rule']!r} at {t}: {c.get('impl', 'holt')} {ours}, glibc {theirs}"))
                    break
    return [(c, res[id(c)]) for c in cases]


_SCRATCH = []


def _scratch():
    if not _SCRATCH:
        _SCRATCH.append(os.environ.get("OG2_RAM") or os.path.join(LC.local_dir(), "props"))
    os.makedirs(_SCRATCH[0], exist_ok=True)
    return _SCRATCH[0]


# --- P6: writetable's images read by sfdisk and sgdisk -------------------------------------------

def _parts_of(disk):
    rows = []
    for p in disk.get("partitions") or ():
        s = int(p.get("start_lba") or 0)
        n = int(p["sectors"]) if "sectors" in p else int(p.get("end_lba") or s) - s + 1
        rows.append((s, n))
    return sorted(rows)


def check_tables(c, ctx):
    runner, tools = ctx["runner"], ctx.get("tools")
    out, img = [], c.get("img")
    kind = "gpt" if c.get("gpt") else "dos"
    if not (img and os.path.isfile(img)):
        return out                                  # plan refused the disk: nothing was written
    if c.get("inproc"):
        out.append(finding("round-trip", f"tables.{kind}", "read_table", "load::writetable", c["inproc"]))
    sg = find_tool("sgdisk", tools)
    if kind == "gpt" and sg:
        rc, o = runner.cmd([sg, "-v", img], timeout=60)
        if "No problems found" not in o:
            out.append(finding("sgdisk", "tables.gpt", "verify", "load::writetable",
                               f"sgdisk -v (exit {rc}): {LC.tail(o, 6)}"))
    sf = find_tool("sfdisk", tools)
    if sf:
        argv = [sf, "--json"] + (["--sector-size", str(c["ss"])] if int(c.get("ss") or 512) != 512 else []) + [img]
        rc, o = runner.cmd(argv, timeout=60)
        try:
            pt = json.loads(o[o.index("{"):])["partitiontable"]
        except (ValueError, KeyError):
            out.append(finding("sfdisk", f"tables.{kind}", "unreadable", "load::writetable",
                               f"sfdisk --json (exit {rc}): {LC.tail(o, 6)}"))
            return out
        got = sorted((int(p["start"]), int(p["size"])) for p in pt.get("partitions") or ())
        want = _parts_of(c["disk"])
        if pt.get("label") != kind or got != want:
            out.append(finding("sfdisk", f"tables.{kind}", "partitions", "load::writetable",
                               f"sfdisk: label {pt.get('label')}, (start, size) {got}; asked {kind} {want}"))
    return out


# --- P7: mkfs on sparse files against holt's probe ------------------------------------------------

MiB = 1 << 20
LABEL_CHARS = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_."
# fs: (mkfs tool, label max, size MiB, holt's probe module, the family name in a finding's path)
MKFS = {"ext4": ("mkfs.ext4", 16, 64, "probe::ext", "ext"), "ext2": ("mkfs.ext2", 16, 32, "probe::ext", "ext"),
        "xfs": ("mkfs.xfs", 12, 320, "probe::xfs", "xfs"), "btrfs": ("mkfs.btrfs", 32, 160, "probe::btrfs", "btrfs"),
        "vfat": ("mkfs.vfat", 11, 64, "probe::fat", "fat"), "crypto_LUKS": ("cryptsetup", 32, 32, "probe::luks", "luks")}
# fs: (tool, argv tail, {holt detail key: regex over the tool's output})
DETAILS = {"ext": ("dumpe2fs", ["-h"], {"block_size": r"^Block size:\s+(\d+)", "inode_size": r"^Inode size:\s+(\d+)",
                                         "blocks": r"^Block count:\s+(\d+)"}),
           "xfs": ("xfs_db", ["-r", "-c", "sb 0", "-c", "p"], {"block_size": r"^blocksize = (\d+)",
                                                               "ag_count": r"^agcount = (\d+)",
                                                               "blocks": r"^dblocks = (\d+)"}),
           "btrfs": ("btrfs", ["inspect-internal", "dump-super"], {"sector_size": r"^sectorsize\s+(\d+)",
                                                                  "node_size": r"^nodesize\s+(\d+)",
                                                                  "total_bytes": r"^total_bytes\s+(\d+)"})}


def label_class(label, mx):
    return "empty" if not label else "max-length" if len(label) == mx else \
        "punct" if any(c in "-_." for c in label) else "plain"


def gen_mkfs(rng, fs, path, key):
    """(argv, asked {label, uuid, block_size, inode_size}) for FS on PATH."""
    tool, mx, size, _, _ = MKFS[fs]
    n = rng.choice((0, 1, rng.randrange(1, mx + 1), mx))
    label = "".join(rng.choice(LABEL_CHARS) for _ in range(n))
    u = "%08x-%04x-4%03x-8%03x-%012x" % (rng.getrandbits(32), rng.getrandbits(16), rng.getrandbits(12),
                                         rng.getrandbits(12), rng.getrandbits(48))
    asked = {"label": label, "uuid": u, "size": size * MiB}
    if fs.startswith("ext"):
        bs, isz = rng.choice((1024, 2048, 4096)), rng.choice((128, 256, 512))
        asked.update(block_size=bs, inode_size=isz)
        argv = ["-F", "-q", "-b", str(bs), "-I", str(isz), "-U", u] + (["-L", label] if label else []) + [path]
    elif fs == "xfs":
        bs = rng.choice((1024, 2048, 4096))
        asked.update(block_size=bs)
        argv = ["-f", "-q", "-b", f"size={bs}", "-m", f"uuid={u}"] + (["-L", label] if label else []) + [path]
    elif fs == "btrfs":
        asked.update(node_size=rng.choice((16384, 32768, 65536)))
        argv = ["-f", "-q", "-n", str(asked["node_size"]), "-U", u] + (["-L", label] if label else []) + [path]
    elif fs == "vfat":
        label = label.upper().replace(".", "_")
        vid = "%08x" % rng.getrandbits(32)
        asked.update(label=label, uuid=f"{vid[:4]}-{vid[4:]}".upper())
        argv = ["-i", vid] + (["-n", label] if label else []) + [path]
    else:
        luks = rng.choice(("luks1", "luks2"))
        if luks == "luks1":
            asked["label"] = label = ""
        asked.update(version="1" if luks == "luks1" else "2")
        argv = ["luksFormat", "--batch-mode", "--disable-locks", "--type", luks, "--pbkdf", "pbkdf2",
                "--pbkdf-force-iterations", "1000", "--key-file", key, "--uuid", u] + \
            (["--label", label] if label else []) + [path]
    return [tool] + argv, asked


def blkid_export(text):
    return dict(line.split("=", 1) for line in text.splitlines() if "=" in line)


def check_mkfs(fs, asked, probe, blkid, details):
    """[finding] for one image: holt's probe (PROBE, its first entry) against ASKED and blkid -p
    (BLKID, export pairs), and DETAILS ({holt key: the tool's value})."""
    _, mx, _, module, fam = MKFS[fs]
    lc = label_class(asked.get("label") or "", mx)
    if not probe:
        return [finding("mkfs", f"{fam}.type", "unprobed", module, f"holt's probe found nothing; blkid {blkid}")]
    p, out = probe[0], []
    if p.get("type") != blkid.get("TYPE", fs):
        out.append(finding("blkid", f"{fam}.type", fs, module, f"holt {p.get('type')}, blkid {blkid.get('TYPE')}"))
        return out
    lab = p.get("label") or ""
    if "LABEL" in blkid or lab:
        if lab != blkid.get("LABEL", ""):
            out.append(finding("blkid", f"{fam}.label", lc, module, f"holt {lab!r}, blkid {blkid.get('LABEL')!r}"))
        elif lab != (asked.get("label") or ""):
            out.append(finding("mkfs", f"{fam}.label", lc, module, f"holt and blkid {lab!r}, mkfs asked "
                               f"{asked.get('label')!r}"))
    uu = (p.get("uuid") or "").lower()
    if uu != blkid.get("UUID", "").lower():
        out.append(finding("blkid", f"{fam}.uuid", "uuid", module, f"holt {uu!r}, blkid {blkid.get('UUID')!r}"))
    elif asked.get("uuid") and uu != asked["uuid"].lower():
        out.append(finding("mkfs", f"{fam}.uuid", "uuid", module, f"holt and blkid {uu!r}, mkfs asked {asked['uuid']!r}"))
    if "version" in asked and str(p.get("version") or "") != asked["version"]:
        out.append(finding("mkfs", f"{fam}.version", "luks" + asked["version"], module,
                           f"holt {p.get('version')!r}, cryptsetup made LUKS{asked['version']}"))
    for k, v in sorted(details.items()):
        if str(p.get(k)) != str(v):
            out.append(finding(DETAILS[fam][0], f"{fam}.{k}", "detail", module, f"holt {p.get(k)!r}, the tool {v!r}"))
    for k in ("block_size", "inode_size", "node_size"):
        if k in asked and k in p and str(p[k]) != str(asked[k]):
            out.append(finding("mkfs", f"{fam}.{k}", "detail", module, f"holt {p[k]!r}, mkfs asked {asked[k]!r}"))
    return out


def mdlvm_hook(job):
    """P7's md and LVM half: root, loop devices and a kernel of its own, so OG2-7's fault guest runs it
    (jobs catalog: faultguest prop.P7-mdlvm, with check_mkfs's comparison over mdadm --examine and
    pvs/lvs).  A prop job never does."""
    raise Og2Error(f"{job.get('target')}: P7's md and LVM layers run in OG2-7's fault guest (faultguest "
                   "prop.P7-mdlvm), not in a host prop job")


def mkfs_one(seed, fs, work, ctx):
    """One image of FS from SEED (its options: random.Random("SEED:FS"), so a case replays from its
    seed): (case, [finding]); case None when the mkfs refused its options (not ours)."""
    rng = random.Random(f"{seed}:{fs}")
    runner, tools = ctx["runner"], ctx.get("tools")
    tool = find_tool(MKFS[fs][0], tools)
    img = os.path.join(work, f"p7-{fs}.img")
    key = os.path.join(work, "p7.key")
    if not os.path.isfile(key):
        with open(key, "wb") as f:
            f.write(b"og2-p7-not-a-secret")
    argv, asked = gen_mkfs(rng, fs, img, key)
    with open(img, "wb") as f:
        f.truncate(asked["size"])
    try:
        rc, o = runner.cmd([tool] + argv[1:], timeout=300)
        case = {"fs": fs, "seed": seed, "argv": [MKFS[fs][0]] + argv[1:], "asked": asked}
        if rc:
            return None, []
        rc, pj = runner.cmd([ctx["binp"], "prop", "probe", img], timeout=60)
        try:
            probe = json.loads(pj.strip().splitlines()[-1])
        except (ValueError, IndexError):
            return case, [finding("probe", f"{MKFS[fs][4]}.probe", "error", MKFS[fs][3],
                                  f"og2-replay prop probe (exit {rc}): {LC.tail(pj, 6)}")]
        bk = find_tool("blkid", tools)
        blkid = blkid_export(runner.cmd([bk, "-p", "-o", "export", img], timeout=60)[1]) if bk else {"TYPE": fs}
        details = {}
        fam = MKFS[fs][4]
        if fam in DETAILS and find_tool(DETAILS[fam][0], tools):
            dt, tail_, rx = DETAILS[fam]
            _, d = runner.cmd([find_tool(dt, tools)] + tail_ + [img], timeout=120)
            for k, r in rx.items():
                m = re.search(r, d, re.M)
                if m:
                    details[k] = m.group(1)
        case.update(probe=probe, blkid=blkid, details=details)
        return case, check_mkfs(fs, asked, probe, blkid, details)
    finally:
        try:
            os.remove(img)
        except OSError:
            pass


# --- the job --------------------------------------------------------------------------------------

def gen_cases(binp, kind, seed, count, runner, work):
    argv = [binp, "prop", "cases", kind, str(seed), str(count)] + ([work] if kind == "tables" else [])
    rc, out = runner.cmd(argv, timeout=600)
    if rc:
        raise Og2Error(f"og2-replay prop cases {kind} {seed} {count}: exit {rc}: {LC.tail(out, 6)}")
    return [json.loads(line) for line in out.split("\n") if line.startswith("{")]   # not splitlines: U+2028 is a char


def check_batch(target, cases, ctx):
    """[(case, [finding])] for TARGET's CASES."""
    if target == "prop.P2-host":
        return [(c, check_bytes(c)) for c in cases]
    if target == "prop.P3-quoting":
        return check_quote_batch([c for c in cases if "\x00" not in c["s"]], ctx["shells"], ctx["runner"])
    if target == "prop.P5-glibc":
        return check_time_batch(cases, ctx["runner"])
    if target == "prop.P6-tables":
        out = []
        for c in cases:
            out.append((c, check_tables(c, ctx)))
            if c.get("img") and os.path.isfile(c["img"]):
                os.remove(c["img"])
        return out
    raise Og2Error(f"no host property {target}")


class Job:
    """One prop job's findings: KEEP/findings.jsonl and its cases."""

    def __init__(self, job, keep):
        self.job, self.keep = job, keep
        self.cases = os.path.join(keep, "artifacts", "cases")
        os.makedirs(self.cases, exist_ok=True)
        self.n = len([x for x in os.listdir(self.cases) if x.endswith(".case")])
        self.per_sig = {}
        self.found = 0

    def add(self, case, fs, extra=None):
        rows = []
        for f in fs:
            fields = {k: f[k] for k in ("oracle", "path", "class", "module")}
            s = SIG.make("oracle", fields)
            self.per_sig[s] = self.per_sig.get(s, 0) + 1
            if self.per_sig[s] > CASES_PER_SIG:
                continue
            self.n += 1
            rel = f"artifacts/cases/{self.n}.case"
            write_json(os.path.join(self.keep, rel), dict({"v": 1, "target": self.job.get("target"), "case": case},
                                                          **(extra or {})))
            rows.append({"kind": "oracle", "fields": fields, "summary": f"{f['path']}: {f['detail']}"[:300],
                         "excerpt": f"OG2-FINDING oracle={f['oracle']} path={f['path']} class={f['class']} "
                                    f"module={f['module']}: {f['detail']}", "input": rel,
                         "replay": replay_command(rel), "target": self.job.get("target")})
        if rows:
            with open(os.path.join(self.keep, "findings.jsonl"), "a", encoding="utf-8") as fh:
                fh.write("".join(json.dumps(r, sort_keys=True) + "\n" for r in rows))
        self.found += len(rows)


def replay_command(rel):
    return f"python3 {os.path.join(OG2_DIR, 'og2lib', 'props.py')} replay {os.path.basename(rel)}"


def host_job(job, keep, ram, tree, runner=None, binp=None, clock=time.time):
    """The prop job's body: its exit (0 ran, findings or not; 2 HARNESS)."""
    target = job.get("target") or ""
    if target.startswith("bb."):
        from . import parity
        return parity.host_job(job, keep, ram, clock=clock)
    if target == "prop.P7-mdlvm":
        mdlvm_hook(job)
    if target not in HOST_TARGETS:
        raise Og2Error(f"prop job: no target {target!r} (host targets {', '.join(HOST_TARGETS)}; bb.P8/P9.FS)")
    runner = runner or LC.Runner()
    p = dict(job.get("params") or {})
    seed = int(p.get("seed", job.get("seed") or 0))
    count = int(p.get("count", COUNT))
    batches = p.get("batches")
    wall = float(os.environ.get("OG2_WALL_S") or job.get("wall_s") or 3600)
    start = clock()
    stop_at = start + wall - float(p.get("margin_s", min(300.0, wall / 6)))
    work = os.path.join(ram, "props")
    os.makedirs(work, exist_ok=True)
    _SCRATCH[:] = [work]
    if binp is None:
        binp = os.environ.get("OG2_REPLAY_BIN") or \
            LC.replay_bin(tree, runner, os.path.join(host_root(), "warm", "replay-stable"))[0]
    ctx = {"runner": runner, "tools": job.get("tools") or {}, "binp": binp}
    if target == "prop.P3-quoting":
        ctx["shells"] = shells_of(p)
        if not ctx["shells"]:
            raise Og2Error("P3: no shell here (dash, bash, /bin/sh)")
    fss = []
    if target == "prop.P7-mkfs":
        fss = [fs for fs in (p.get("fs") or MKFS) if fs in MKFS and find_tool(MKFS[fs][0], ctx["tools"])]
        if not fss:
            raise Og2Error("P7: no mkfs tool here")
    elif target == "prop.P6-tables" and not (find_tool("sfdisk", ctx["tools"]) or find_tool("sgdisk", ctx["tools"])):
        raise Og2Error("P6: neither sfdisk nor sgdisk here")
    J = Job(job, keep)
    extra = {"shells": ctx.get("shells")} if target == "prop.P3-quoting" else {}
    ran = 0
    try:
        for k in range(10 ** 9):
            if batches is not None and k >= int(batches):
                break
            if k and clock() > stop_at:
                break
            if target == "prop.P7-mkfs":
                for fs in fss:
                    case, fs_ = mkfs_one(seed + k, fs, work, ctx)
                    if case is not None:
                        ran += 1
                        J.add(case, fs_)
                continue
            cases = gen_cases(binp, CASE_KIND[target], seed + k, count, runner, work)
            for c, fs_ in check_batch(target, cases, ctx):
                ran += 1
                J.add(c, fs_, extra)
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"prop {target}: {ran} case(s) from seed {seed}, {J.found} finding(s) kept "
          f"({len(J.per_sig)} SIG(s))", flush=True)
    return 0


def handler_main():
    """og2-host's handler for the prop class (hostrun's environment: OG2_JOB, OG2_KEEP, OG2_RAM,
    OG2_TREE)."""
    job = read_json(os.environ["OG2_JOB"]) or {}
    try:
        return host_job(job, os.environ["OG2_KEEP"], os.environ["OG2_RAM"], os.environ.get("OG2_TREE") or "")
    except Og2Error as e:
        print(f"HARNESS: {e}", file=sys.stderr, flush=True)
        return 2


# --- og2 replay and og2 regress for the property kinds (OG2-11b) ----------------------------------

def kind_of(rec):
    """"host" (a host property's oracle SIG), "bb" (a [bb] parity fork SIG) or None."""
    targets = [t or "" for t in rec.get("targets") or ()] + [rec.get("target") or ""]
    if rec.get("kind") == "guest" and rec.get("fork") and \
            ((rec.get("fields") or {}).get("os") == "linux-host" or any(t.startswith("bb.") for t in targets)):
        return "bb"
    if rec.get("kind") == "oracle" and not rec.get("fork") and any(t in HOST_TARGETS for t in targets):
        return "host"
    return None


def case_file(sig, tree=None, root=None):
    """SIG's case: testvm/og2/cases/SIG.case in TREE (og2 regress wrote it), else the finding's input."""
    p = os.path.join(tree or os.path.dirname(os.path.dirname(OG2_DIR)), "testvm", "og2", "cases", f"{sig}.case")
    if os.path.isfile(p):
        return p
    from .regress import input_of
    return input_of(sig, root)


def replay_host_case(doc, runner=None, binp=None, tools=None):
    """A host property case again: {"result", "findings", "tail"}; "skip" when this machine lacks the
    check's tools."""
    runner = runner or LC.Runner()
    target, c = doc.get("target"), doc.get("case") or {}
    ctx = {"runner": runner, "tools": tools or {}, "binp": binp}
    if target == "prop.P2-host":
        fs = check_bytes(c)
    elif target == "prop.P3-quoting":
        shells = shells_of({"shells": doc.get("shells")}) or shells_of({})
        if not shells:
            return {"result": "skip", "why": "no shell of the case's here"}
        fs = check_quote_batch([c], shells, runner)[0][1]
    elif target == "prop.P5-glibc":
        if not sys.platform.startswith("linux"):
            return {"result": "skip", "why": "glibc's TZ: Linux only"}
        fs = check_time_batch([c], runner)[0][1]
    elif target == "prop.P6-tables":
        if not (c.get("img") and os.path.isfile(c["img"])):
            return {"result": "skip", "why": "the case's image is gone (a RAM file): rerun the seed in a job"}
        fs = check_tables(c, ctx)
    elif target == "prop.P7-mkfs":
        if not binp or not find_tool(MKFS[c["fs"]][0], tools):
            return {"result": "skip", "why": f"no {MKFS[c['fs']][0]} or og2-replay here"}
        _, fs = mkfs_one(c.get("seed", 0), c["fs"], _scratch(), ctx)
    else:
        return {"result": "error", "why": f"not a host property case (target {target!r})"}
    return {"result": "fail" if fs else "pass", "findings": fs,
            "tail": "\n".join(f"{f['path']}: {f['detail']}" for f in fs)[-2000:]}


def replay_one(rec, tree, runner=None, root=None, binp=None, tools=None, layer=None):
    """{result, ...} of a property host SIG or a [bb] fork SIG replayed (rm.replay), or None (not one
    of these kinds).  "fail" only when the SIG itself shows again."""
    k = kind_of(rec)
    if not k:
        return None
    p = case_file(rec["sig"], tree, root)
    if not (p and os.path.isfile(p)):
        return {"result": "error", "why": f"no case for {rec['sig']} (og2 regress writes testvm/og2/cases/SIG.case)"}
    doc = read_json(p)
    if k == "bb":
        from . import parity
        tools = tools or json.loads(os.environ.get("OG2_TOOLS") or "{}")
        if not (tools.get("restic") and tools.get("rustic")):
            return {"result": "skip", "why": "a [bb] case needs restic-bko and rustic-bko by absolute path "
                                             "(OG2_TOOLS) and sudo -n: a grind host's replay"}
        r = parity.replay_case(doc, tools, os.path.join(_scratch(), "bb-replay"), layer=layer)
        sigs = r.get("sigs") or []
        res = "fail" if rec["sig"] in sigs else r["result"] if r["result"] in ("error", "skip") else "pass"
        return {"result": res, "tail": r.get("tail", ""), "why": r.get("why")} if r.get("why") else \
            {"result": res, "tail": r.get("tail", "")}
    if doc.get("target") == "prop.P7-mkfs" and binp is None and tree:
        try:
            binp = LC.replay_bin(tree, runner or LC.Runner())[0]
        except Og2Error:
            binp = None
    r = replay_host_case(doc, runner, binp, tools)
    if r["result"] == "fail":
        mine = [f for f in r["findings"] if SIG.make("oracle", {k: f[k] for k in ("oracle", "path", "class", "module")})
                == rec["sig"]]
        r["result"] = "fail" if mine else "pass"
    r.pop("findings", None)
    return r


def regress_one(sig, rec, tree, root=None):
    """og2 regress for a property host or [bb] SIG: the case committed as testvm/og2/cases/SIG.case in
    TREE (og2 replay reruns it).  The record (regress.json's shape), or None (not one of these kinds)."""
    k = kind_of(rec)
    if not k:
        return None
    from .regress import input_of
    inp = input_of(sig, root)
    if not inp:
        raise Og2Error(f"{sig}: no case in findings/{sig}/input")
    dest = os.path.join(tree, "testvm", "og2", "cases", f"{sig}.case")
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    doc = read_json(inp)
    if not isinstance(doc, dict):
        raise Og2Error(f"{sig}: {inp} is not a case (JSON)")
    doc = dict(doc, sig=sig, expect="fail" if k == "bb" else "pass-when-fixed")
    write_json(dest, doc)
    return {"sig": sig, "crate": None, "target": (rec.get("targets") or [None])[0], "arm": None,
            "fixture": os.path.relpath(dest, tree), "input": inp, "test": None, "tree": tree, "checked": False,
            "case": k, "note": ("a fork finding: its case goes with the fork item (og2 fork-item), never to a "
                                "fixer" if k == "bb" else "og2 replay reruns the case")}


def replay_cases(tree, runner=None):
    """[(sig, result)] for every testvm/og2/cases/*.case in TREE (a sweep's property half)."""
    d = os.path.join(tree, "testvm", "og2", "cases")
    out = []
    for f in sorted(os.listdir(d)) if os.path.isdir(d) else ():
        if f.endswith(".case"):
            doc = read_json(os.path.join(d, f)) or {}
            if str(doc.get("target") or "").startswith("prop."):
                out.append((f[:-5], replay_host_case(doc, runner)["result"]))
    return out


def main(argv):
    if len(argv) >= 2 and argv[0] == "replay":
        doc = read_json(argv[1])
        if not isinstance(doc, dict):
            print(f"{argv[1]}: not a case", file=sys.stderr)
            return 2
        if doc.get("tree") is not None:
            print("a [bb] case: python3 og2lib/parity.py replay CASE --restic ABS --rustic ABS", file=sys.stderr)
            return 2
        binp = os.environ.get("OG2_REPLAY_BIN")
        r = replay_host_case(doc, binp=binp)
        print(f"{r['result']}" + (f": {r.get('why')}" if r.get("why") else "") + ("\n" + r["tail"] if r.get("tail") else ""))
        return {"pass": 0, "fail": 1, "skip": 0}.get(r["result"], 2)
    print("usage: props.py replay CASE  (OG2_REPLAY_BIN for a P7 case)", file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    from og2lib import props as _p
    sys.exit(_p.main(sys.argv[1:]))
