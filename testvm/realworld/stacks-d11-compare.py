#!/usr/bin/env python3
"""stick-stacks D11 (vfat in `source open`: fstab's options, and the installed kernel's FAT
defaults for a line that names none): the stick's backup of a guest's vfat filesystems held
against the running guest's own backup of them, path by path, with fsmeta.

Usage: sudo stacks-d11-compare.py --rustic RUSTIC_BKO --stick DIR --running DIR --work WORK [--json OUT]

--stick DIR: a stick backup's machine folder and its password, as stick-backup-qemu.py
  --save-repos leaves them (DIR/repo, DIR/password).  The newest snapshot is used; its
  /.bko-holt/source-open.json names the vfat filesystems the opener mounted (`mounts`,
  fstype vfat, with their options).
--running DIR: stacks-d11-running.sh's --out (DIR/running-repo, DIR/running-pw,
  DIR/mounts.txt: the running system's vfat mounts and their options).
--work WORK: an empty directory (in the RAM disk) for the restores and the records.

For each vfat filesystem both backups hold, both snapshots' copies are restored (rustic-bko
restore SNAP:PATH, as root: owners kept) into WORK/stick/PATH and WORK/running/PATH and
recorded with fsmeta.py; the records must not differ but in atimes, SELinux labels (E5
below) and what a boot rewrites (VOLATILE: systemd-boot's loader/random-seed, its content and
mtime, and its `loader` dir's mtime) (fsmeta's differences: modes, owners, mtimes, names,
content, xattrs).  A vfat
filesystem the running system mounts and the stick's backup lacks is a FAIL; one only the stick's has (D9's ESP copies, which nothing
mounts) is listed.  The mount options of each side are printed beside it.  Exit 0 when
everything matches, 1 otherwise, 2 on bad usage.

SELinux labels are not compared (the user's decision E5, 2026-12-10): vfat stores no
extended attributes, so the label a running SELinux system reads on a vfat file is the one
its policy's genfscon rule gives the whole mount (leap16: dosfs_t on every ESP path), which
the kernel assigns at mount; the stick's opener loads no policy and records none.  Such
differences are counted apart ("ignored") and printed, never a FAIL.  Every other xattr
difference still counts.

How to run it (on the farm, later: nothing here runs on the Mac), for a guest G with a vfat
ESP (ubuntu26-luks, debian13-stack: two; ubuntu26-raid; leap16; not fedora44, a BIOS install
with no vfat), on one host that has G, from a copy of this checkout (~/backotter-work/stickstacks-wt), as m:
  1. The stick's backup, kept (Q35 of stick-backup-qemu.py for G alone):
       ./cmp-run.sh --reserve D M python3 stickstacks-wt/testvm/realworld/stick-backup-qemu.py \\
         IMG ~/backotter-work/vms/ubuntu26-uefi ~/backotter-work/vms/ubuntu26-luks /mnt/bko-ram/d11-G \\
         --cases Q35 --stack-guests G --holt BKO_HOLT --save-repos /mnt/bko-ram/d11-G/repos
     (WORK_DIR and --save-repos in the RAM disk; D M as stick-backup-qemu.py's docstring says.)
  2. The running guest's backup of its vfat mounts:
       ./cmp-run.sh --reserve 2 7 stickstacks-wt/testvm/realworld/stacks-d11-running.sh --guest G \\
         --rustic ~/backotter-work/bko-bin/linux/rustic-bko --out /mnt/bko-ram/d11-G/running
  3. The comparison, as root (the restores keep owners):
       sudo python3 stickstacks-wt/testvm/realworld/stacks-d11-compare.py \\
         --rustic ~/backotter-work/bko-bin/linux/rustic-bko --stick /mnt/bko-ram/d11-G/repos/G \\
         --running /mnt/bko-ram/d11-G/running --work /mnt/bko-ram/d11-G/compare --json ~/backotter-work/stickstacks/d11-G/compare.json
  (mkdir -p ~/backotter-work/stickstacks/d11-G first: janitor-rules.tsv's stickstacks rule
  keeps it.)  Then rm -rf /mnt/bko-ram/d11-G (test passwords and copies of a test guest only).
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
FSMETA = os.path.join(os.path.dirname(HERE), "compare", "fsmeta.py")


def load_fsmeta():
    spec = importlib.util.spec_from_file_location("fsmeta", FSMETA)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


class Repo:
    def __init__(self, rustic: str, repo: str, pw: str):
        self.base = [rustic, "-r", repo, "--password-file", pw, "--no-cache", "--no-progress"]

    def run(self, *args: str, binary: bool = False) -> subprocess.CompletedProcess:
        return subprocess.run(self.base + list(args), capture_output=True, text=not binary)

    def newest(self) -> dict:
        r = self.run("snapshots", "--json")
        if r.returncode != 0:
            raise SystemExit(f"stacks-d11-compare: rustic-bko snapshots failed: {r.stderr.strip()[-500:]}")
        snaps: list[dict] = []

        def walk(v):
            if isinstance(v, dict):
                if "time" in v and "tree" in v and "id" in v:
                    snaps.append(v)
                    return
                for x in v.values():
                    walk(x)
            elif isinstance(v, list):
                for x in v:
                    walk(x)
        walk(json.loads(r.stdout or "[]"))
        if not snaps:
            raise SystemExit("stacks-d11-compare: no snapshot")
        return max(snaps, key=lambda s: s["time"])

    def restore(self, sid: str, path: str, dest: str) -> bool:
        os.makedirs(dest, exist_ok=True)
        r = self.run("restore", f"{sid}:{path}", dest)
        if r.returncode != 0:
            print(f"     restore {sid[:8]}:{path} failed: {r.stderr.strip()[-300:]}")
        return r.returncode == 0


# fsmeta's kinds of difference a vfat filesystem's two copies may show and still match:
# atimes (the restores read them), and the SELinux label (E5: vfat holds no xattrs; a running
# SELinux system reads its policy's genfscon label, which the kernel assigns at mount).
VFAT_IGNORED = ("selinux",)

# Paths (relative to the vfat filesystem's root) a boot rewrites, so a running system's copy
# can never match the disk's, and the kinds of difference excused on each: systemd-boot's
# loader/random-seed on the ESP, refreshed at every boot by systemd-boot and
# systemd-boot-random-seed.service (a new file renamed over the old one, so the `loader` dir's
# mtime moves too).  arch-gptauto's D11 run (chopin, 20261210b): the running side's seed and
# `loader` had stacks-d11-running.sh's own boot's time, the stick's the disk's.  Its mode,
# owner, presence and every other path still count.
VOLATILE = {
    "loader/random-seed": ("content", "mtime"),
    "loader": ("mtime (dirs)",),
}


def vfat_differences(diff: dict[str, list[str]]) -> tuple[dict[str, list[str]], dict[str, list[str]]]:
    """fsmeta.differences' DIFF for a vfat filesystem's two copies, split into what counts
    and what is ignored (atimes; VFAT_IGNORED; VOLATILE, under "volatile" as "PATH (KIND)")."""
    counted: dict[str, list[str]] = {}
    ignored: dict[str, list[str]] = {}
    for k, v in diff.items():
        if k.startswith("atime") or k in VFAT_IGNORED:
            ignored[k] = v
            continue
        for p in v:
            if k in VOLATILE.get(p, ()):
                ignored.setdefault("volatile", []).append(f"{p} ({k})")
            else:
                counted.setdefault(k, []).append(p)
    return counted, ignored


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--rustic", required=True)
    ap.add_argument("--stick", required=True)
    ap.add_argument("--running", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--json")
    a = ap.parse_args()
    if os.geteuid() != 0:
        ap.error("run it as root: the restores keep owners")
    if os.path.exists(a.work) and os.listdir(a.work):
        ap.error(f"{a.work} isn't empty")
    stick = Repo(a.rustic, os.path.join(a.stick, "repo"), os.path.join(a.stick, "password"))
    running = Repo(a.rustic, os.path.join(a.running, "running-repo"), os.path.join(a.running, "running-pw"))
    ss, rs = stick.newest(), running.newest()
    doc = stick.run("dump", f"{ss['id']}:/.bko-holt/source-open.json")
    if doc.returncode != 0:
        raise SystemExit("stacks-d11-compare: the stick's snapshot has no /.bko-holt/source-open.json (not a stacked run?)")
    sdoc = json.loads(doc.stdout)
    s_vfat = {m["target"]: m.get("options", "") for m in sdoc.get("mounts") or [] if m.get("fstype") == "vfat"}
    r_opts = {}
    try:
        for ln in open(os.path.join(a.running, "mounts.txt")):
            f = ln.split()
            if len(f) >= 4:
                r_opts[f[1]] = f[3]
    except OSError:
        pass
    r_vfat = {p: r_opts.get(p, "?") for p in rs.get("paths") or []}
    print(f"stick snapshot {ss['id'][:8]} ({ss['time']}): vfat {sorted(s_vfat)}")
    print(f"running snapshot {rs['id'][:8]} ({rs['time']}): vfat {sorted(r_vfat)}")
    fm = load_fsmeta()
    out: dict = {"stick": ss["id"], "running": rs["id"], "paths": {}}
    ok = True
    for p in sorted(set(s_vfat) | set(r_vfat)):
        entry: dict = {"stick_options": s_vfat.get(p), "running_options": r_vfat.get(p)}
        out["paths"][p] = entry
        print(f"{p}: stick mounted it {s_vfat.get(p) or '-'}; the running system {r_vfat.get(p) or '-'}")
        if p not in r_vfat:
            entry["verdict"] = "stick only"
            print("     only in the stick's backup (the running system doesn't mount it: D9's)")
            continue
        if p not in s_vfat:
            entry["verdict"] = "FAIL: not in the stick's backup"
            print("FAIL the running system mounts it; the stick's backup has no vfat there")
            ok = False
            continue
        recs = {}
        for side, repo, snap in (("stick", stick, ss), ("running", running, rs)):
            dest = os.path.join(a.work, side + p)
            if not repo.restore(snap["id"], p, dest):
                recs = {}
                break
            recs[side] = fm.record(dest)
        if not recs:
            entry["verdict"] = "FAIL: restore"
            ok = False
            continue
        diff, ignored = vfat_differences(fm.differences(recs["running"], recs["stick"]))
        entry["paths"] = len(recs["running"])
        entry["differences"] = {k: {"count": len(v), "examples": v[:5]} for k, v in diff.items()}
        entry["ignored"] = {k: len(v) for k, v in ignored.items() if not k.startswith("atime")}
        for k, n in sorted(entry["ignored"].items()):
            if k == "volatile":
                print(f"     ignored: {', '.join(sorted(ignored[k]))} (rewritten at every boot)")
            else:
                print(f"     ignored: {k} on {n} paths (vfat holds no xattrs: the running system's policy label)")
        if diff:
            ok = False
            entry["verdict"] = "FAIL"
            print(f"FAIL {len(recs['running'])} paths; differences (running -> stick):")
            for k, v in sorted(diff.items()):
                print(f"     {k:18} {len(v):6}  e.g. {', '.join(repr(x) for x in v[:3])}")
        else:
            entry["verdict"] = "identical"
            print(f"ok   {len(recs['running'])} paths identical (atimes, SELinux labels and the boot's own rewrites aside)")
    out["ok"] = ok
    if a.json:
        with open(a.json, "w") as f:
            json.dump(out, f, indent=1)
    print("D11 comparison:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
