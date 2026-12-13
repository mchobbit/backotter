"""BackShot1's raw volumes (crate::qubes::raw_volumes: an LV bko-holt dump takes as its bytes, such as
Nobara's read-only nobara_reserve with no file system, docs/design/nobara.md G7): bs1-common's
rawvol_list, rawvol_preflight, rawvol_mountpoint, rawvol_stream, rawvol_merge, rawvol_unstage and
rawvol_same (on files standing for the LVs, with fake mount, findmnt, lvchange and udevadm, and a fake
rustic-bko keeping its snapshots in a JSON file), bs1-backup's wiring and unhinted_check,
bs1-restore's diff, and bs1-manifest's view of the mount point.  Before this, unhinted_check stopped
a Nobara's preflight at /.bko-holt/raw/VG/nobara_reserve.img, a source nothing mounts; and until
2026-12-13 phase 1 staged a copy of each LV on the drive before it backed it up, which the A100's
100 GiB nobara_reserve didn't have room for.  No root, no VM, no host."""

import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
BS1 = TESTVM / "realworld" / "backshot1"
COMMON = (BS1 / "bs1-common").read_text()

VG, LV = "nobara_5d21d0c40641", "nobara_reserve"
IMAGE = f"/.bko-holt/raw/{VG}/{LV}.img"
SIZE = 3 * 1048576


def bash_functions(path, *names):
    text = Path(path).read_text()
    out = []
    for n in names:
        m = re.search(rf"^{re.escape(n)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
        assert m, f"no function {n} in {path}"
        out.append(m.group(0))
    return "\n".join(out)


def var(text, name):
    m = re.search(rf"^{name}='(.*?)'\n", text, re.M | re.S)
    assert m, f"no {name}"
    return m.group(0)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def dump(size=SIZE, source=f"/dev/{VG}/{LV}", path=IMAGE, raw=True):
    lvs = [{"name": n, "size_bytes": s} for n, s in (("root", 56312725504), ("home", 9688842240), (LV, size))]
    srcs = [{"path": "/", "from": "/", "fstype": "ext4"}, {"path": "/home", "from": "/home", "fstype": "ext4"}]
    if raw:
        srcs.append({"path": path, "from": None, "device": "dm-4", "fstype": "raw", "source": source})
    return {"storage": {"lvm": {"volume_groups": [{"name": VG, "logical_volumes": lvs}]}, "backup_sources": srcs}}


def content(size=SIZE):
    # Some bytes, then zeros (a hole in the sparse copy), then some more.
    head = hashlib.sha256(b"reserve").digest() * 2048
    tail = b"\x5a" * 4096
    return head + b"\0" * (size - len(head) - len(tail)) + tail


FUNCS = ("rawvol_list", "rawvol_bytes", "rawvol_size", "rawvol_preflight", "rawvol_mountpoint",
         "rawvol_stream", "rawvol_merge", "rawvol_unstage", "rawvol_same")
VARS = ("RAWVOLS_PY", "RAWVOL_META_PY", "RAWVOL_TEE_PY", "RAWVOL_SNAPS_PY", "RAWVOL_LS_PY")
SNAP = "/mnt/bs1-src"

# rustic-bko as far as phase 1's raw volumes use it, its repository a directory with state.json:
# init; backup - --stdin-filename PATH (stdin's bytes kept under data/); backup --as-path P DIR (each
# file's size); snapshots --json, grouped by paths; merge --delete IDS; ls --json --long --recursive
# latest:DIR; dump latest:PATH.  Each call's words in FAKE_RUSTIC_LOG.  FAKE_RUSTIC_FAIL=backup-stdin
# fails a backup from stdin at once, reading nothing.
FAKE_RUSTIC = r"""#!/usr/bin/env python3
import hashlib, json, os, sys
args = sys.argv[1:]
with open(os.environ["FAKE_RUSTIC_LOG"], "a") as f:
    f.write(" ".join(args) + "\n")
words, repo, i = [], None, 0
while i < len(args):
    a = args[i]
    if a in ("-r", "--repository", "--password-file", "-P"):
        if a in ("-r", "--repository"):
            repo = args[i + 1]
        i += 2
        continue
    if a not in ("--no-progress", "--no-cache"):
        words.append(a)
    i += 1
if repo.startswith("rest:"):
    repo = os.environ["FAKE_RUSTIC_REST_DIR"]
st = os.path.join(repo, "state.json")
def load():
    return json.load(open(st))
def save(s):
    json.dump(s, open(st, "w"))
def new_id(s):
    s["n"] += 1
    return hashlib.sha256(str(s["n"]).encode()).hexdigest()
cmd = words[0]
if cmd == "init":
    os.makedirs(os.path.join(repo, "data"))
    save({"n": 0, "snaps": []})
    sys.exit(0)
s = load()
if cmd == "backup" and words[1] == "-":
    if os.environ.get("FAKE_RUSTIC_FAIL") == "backup-stdin":
        sys.exit(1)
    path = words[words.index("--stdin-filename") + 1]
    data = sys.stdin.buffer.read()
    h = hashlib.sha256(data).hexdigest()
    open(os.path.join(repo, "data", h), "wb").write(data)
    s["snaps"].append({"id": new_id(s), "paths": [path], "files": {path: [len(data), h]}})
elif cmd == "backup":
    at, src = words[words.index("--as-path") + 1], words[-1]
    files = {}
    for d, _, fs in os.walk(src):
        for n in fs:
            p = os.path.join(d, n)
            files[at + p[len(src):]] = [os.path.getsize(p), None]
    s["snaps"].append({"id": new_id(s), "paths": [at], "files": files})
elif cmd == "snapshots":
    groups = {}
    for sn in s["snaps"]:
        groups.setdefault(tuple(sn["paths"]), []).append({"id": sn["id"], "paths": sn["paths"]})
    print(json.dumps([{"group_key": {"paths": list(k)}, "snapshots": v} for k, v in groups.items()]))
elif cmd == "merge":
    ids = [w for w in words[1:] if not w.startswith("--")]
    sel = [sn for sn in s["snaps"] if sn["id"] in ids]
    if len(sel) != len(ids):
        sys.exit("no such snapshot")
    files, paths = {}, set()
    for sn in sel:
        files.update(sn["files"])
        paths.update(sn["paths"])
    s["snaps"] = [sn for sn in s["snaps"] if sn["id"] not in ids] + [{"id": new_id(s), "paths": sorted(paths), "files": files}]
elif cmd == "ls":
    d = words[-1].split(":", 1)[1].rstrip("/") + "/"
    sn = s["snaps"][-1]
    print(json.dumps([{"path": p[len(d):], "type": "file", "size": v[0]} for p, v in sorted(sn["files"].items()) if p.startswith(d)]))
elif cmd == "dump":
    p = words[-1].split(":", 1)[1]
    sys.stdout.buffer.write(open(os.path.join(repo, "data", s["snaps"][-1]["files"][p][1]), "rb").read())
else:
    sys.exit(f"fake rustic: {cmd}?")
save(s)
"""


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.log = self.t / "calls.log"
        self.log.write_text("")
        self.root = self.t / "root"     # the running root, and the tree's bind of it
        self.root.mkdir()
        self.devdir = self.t / "dev"
        (self.devdir / VG).mkdir(parents=True)
        self.dev = self.devdir / VG / LV
        self.dev.write_bytes(content())
        self.layout = self.t / "layout.json"
        self.layout.write_text(json.dumps(dump()))
        self.run_dir = self.t / "run"
        (self.run_dir / "baseline").mkdir(parents=True)
        for c in ("mount", "umount", "udevadm"):
            exe(self.bin / c, f'#!/bin/sh\necho "{c} $*" >>"{self.log}"\n')
        # Mounted while the log says so.
        exe(self.bin / "findmnt", f'#!/bin/sh\ngrep -q "^mount --bind" "{self.log}" && ! grep -q "^umount" "{self.log}"\n')
        exe(self.bin / "lvchange", f'#!/bin/sh\necho "lvchange $*" >>"{self.log}"\n')
        exe(self.bin / "rustic-bko", FAKE_RUSTIC)
        self.rlog = self.t / "rustic.log"
        self.rlog.write_text("")
        self.repo = self.run_dir / "repo"
        self.repo_arg = str(self.repo)
        self.env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}", "FAKE_RUSTIC_LOG": str(self.rlog)}

    def sh(self, body):
        pre = (f"set -uo pipefail\nTREE={self.root}\nLOG=/dev/null\nsay() {{ echo \"SAY: $*\"; }}\n"
               + "".join(var(COMMON, n) for n in VARS)
               + f"RAWVOL=.bko-holt/raw\nRAWVOL_ROOT={self.root} RAWVOL_DEVDIR={self.devdir} SNAP={SNAP}\n"
               "RAWVOL_STAGE='' RAWVOL_MADE='' RAWVOL_ACTIVATED='' RAWVOL_SAY=''\n"
               f"RUSTIC=(rustic-bko -r {self.repo_arg} --password-file {self.run_dir}/repo-password --no-progress --no-cache)\n")
        script = pre + bash_functions(BS1 / "bs1-common", *FUNCS) + "\n" + body + "\n"
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=self.env)

    def stage_body(self):
        stage, rec = self.run_dir / "rawvol-stage", self.run_dir / "baseline" / "rawvol.txt"
        return (f'[[ -e {self.repo} ]] || "${{RUSTIC[@]}}" init\n'
                f'rawvol_mountpoint || {{ echo "NO: $RAWVOL_SAY"; exit 1; }}\necho "MP: $RAWVOL_SAY"\n'
                f'if rawvol_stream {self.layout} {stage} {rec}; then echo "OK: $RAWVOL_SAY"; else echo "NO: $RAWVOL_SAY"; fi\n'
                'echo "STAGE=$RAWVOL_STAGE MADE=$RAWVOL_MADE ACT=$RAWVOL_ACTIVATED"\n')

    def snaps(self):
        return json.loads((self.repo / "state.json").read_text())["snaps"]

    def image(self, snap):
        """The bytes the fake repository holds for the image in SNAP."""
        size, h = snap["files"][SNAP + IMAGE]
        return (self.repo / "data" / h).read_bytes()


class Common(Base):
    def test_same_list_as_ht1(self):
        # One reading of the dump for HoltTest1 and BackShot1.
        ht1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()
        self.assertEqual(var(COMMON, "RAWVOLS_PY"), var(ht1, "RAWVOLS_PY"))
        self.assertEqual(var(COMMON, "RAWVOL_META_PY"), var(ht1, "RAWVOL_META_PY"))

    def test_list(self):
        r = self.sh(f'rawvol_list {self.layout}; echo "rc $?"; rawvol_bytes {self.layout}')
        self.assertEqual(r.stdout.splitlines(), [f"{VG} {LV} {SIZE} {IMAGE}", "rc 0", str(SIZE)])
        self.layout.write_text(json.dumps(dump(raw=False)))
        r = self.sh(f'rawvol_list {self.layout}; echo "rc $?"; rawvol_bytes {self.layout}')
        self.assertEqual(r.stdout.splitlines(), ["rc 0", "0"])
        self.layout.write_text(json.dumps(dump(source="/dev/mapper/x")))
        r = self.sh(f'rawvol_list {self.layout}; echo "rc $?"')
        self.assertIn("isn't /dev/VG/LV", r.stdout)
        self.assertIn("rc 1", r.stdout)
        self.layout.write_text(json.dumps(dump(size=None)))
        r = self.sh(f'rawvol_list {self.layout}; echo "rc $?"')
        self.assertIn(f"no size of the raw volume {VG}/{LV}", r.stdout)
        self.assertIn("rc 1", r.stdout)

    def test_preflight(self):
        r = self.sh(f'rawvol_preflight {self.layout}; echo "rc $?"')
        self.assertIn(f"phase 1 streams 1 raw volumes (3 MiB at their full size: {VG}/{LV}) from the LV straight into the repository", r.stdout)
        self.assertIn("nothing of it staged on the drive", r.stdout)
        self.assertNotIn("not active", r.stdout)
        self.assertIn("rc 0", r.stdout)
        self.dev.unlink()
        r = self.sh(f'rawvol_preflight {self.layout}; echo "rc $?"')
        self.assertIn(f"not active, so phase 1 activates them for the stream (lvchange -ay -K) and deactivates them after: {VG}/{LV}", r.stdout)
        self.dev.write_bytes(content(SIZE - 4096 * 2))
        r = self.sh(f'rawvol_preflight {self.layout}; echo "rc $?"')
        self.assertIn(f"holds {SIZE - 8192} bytes, the dump's LV {SIZE}", r.stdout)
        self.assertIn("rc 1", r.stdout)
        self.assertEqual(self.log.read_text(), "")   # changes nothing
        self.assertEqual(self.rlog.read_text(), "")
        self.layout.write_text(json.dumps(dump(raw=False)))
        r = self.sh(f'rawvol_preflight {self.layout}; echo "rc $?"')
        self.assertEqual(r.stdout, "rc 0\n")

    def test_stream_and_unstage(self):
        r = self.sh(self.stage_body() + 'rawvol_unstage\necho "AFTER STAGE=$RAWVOL_STAGE MADE=$RAWVOL_MADE"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("MP: /.bko-holt/raw, the raw volumes' mount point", r.stdout)
        self.assertIn("OK: 1 raw volumes streamed from the LV into the repository", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"{VG}/{LV} ({SIZE} bytes)", r.stdout)
        stage = self.run_dir / "rawvol-stage"
        tree_mp = self.root / ".bko-holt/raw"
        self.assertEqual(self.log.read_text().splitlines(), [
            f"mount --bind {stage} {tree_mp}", f"mount --make-private {tree_mp}",
            f"mount -o remount,bind,ro {tree_mp}", f"umount {tree_mp}"])
        # The LV went into the repository, its own snapshot at SNAP/.bko-holt/raw/VG/LV.img, by a
        # backup from stdin: the whole LV, byte for byte, and nothing of it on the drive.
        snaps = self.snaps()
        self.assertEqual([s["paths"] for s in snaps], [[SNAP + IMAGE]])
        self.assertEqual(self.image(snaps[0]), content())
        self.assertIn(f"backup - --stdin-filename {SNAP}{IMAGE}", self.rlog.read_text())
        # The record: the stream's SHA-256, which bs1-restore holds the restored LV to.
        want = hashlib.sha256(content()).hexdigest()
        self.assertEqual((self.run_dir / "baseline/rawvol.txt").read_text(), f"{VG}/{LV} {SIZE} {want} {self.dev}\n")
        # Unstaged: the stage, its checksum file and the mount point it made are gone.
        self.assertFalse(stage.exists())
        self.assertFalse(Path(f"{stage}.sum").exists())
        self.assertFalse((self.root / ".bko-holt").exists())
        self.assertIn("AFTER STAGE= MADE=\n", r.stdout)

    def test_stage_holds_checksums_only(self):
        r = self.sh(self.stage_body())
        self.assertIn("OK: 1 raw volumes streamed", r.stdout, r.stdout + r.stderr)
        stage = self.run_dir / "rawvol-stage"
        want = hashlib.sha256(content()).hexdigest()
        self.assertEqual(sorted(str(p.relative_to(stage)) for p in stage.rglob("*")), [VG, f"{VG}/{LV}.img.sha256"])
        self.assertEqual((stage / VG / f"{LV}.img.sha256").read_text(), f"{want}  {LV}.img\n")
        self.assertFalse(Path(f"{stage}.sum").exists())
        # The stage's root is the backup's node of /.bko-holt/raw: the mount point's mode and times.
        mp = os.stat(self.root / ".bko-holt/raw")
        st = os.stat(stage)
        self.assertEqual(stat.S_IMODE(st.st_mode), stat.S_IMODE(mp.st_mode))
        self.assertEqual(stat.S_IMODE(mp.st_mode), 0o700)
        self.assertEqual(st.st_mtime_ns, mp.st_mtime_ns)
        self.assertIn(f"MADE={self.root}/.bko-holt/raw {self.root}/.bko-holt ", r.stdout)

    def test_existing_mount_point_stays(self):
        (self.root / ".bko-holt/raw").mkdir(parents=True)
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn("OK:", r.stdout)
        self.assertTrue((self.root / ".bko-holt/raw").is_dir())
        self.assertFalse((self.run_dir / "rawvol-stage").exists())

    def test_inactive_lv_is_activated_and_deactivated(self):
        src = self.t / "lv-bytes"
        src.write_bytes(content())
        self.dev.unlink()
        exe(self.bin / "lvchange", f'#!/bin/sh\necho "lvchange $*" >>"{self.log}"\n'
                                   f'[ "$1" = -ay ] && cp "{src}" "{self.dev}"\nexit 0\n')
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn("OK:", r.stdout, r.stdout + r.stderr)
        self.assertIn(f"ACT= {VG}/{LV}", r.stdout)
        calls = self.log.read_text().splitlines()
        self.assertIn(f"lvchange -ay -K {VG}/{LV}", calls)
        self.assertEqual(calls[-1], f"lvchange -an {VG}/{LV}")

    def assert_left_nothing(self):
        self.assertFalse((self.run_dir / "rawvol-stage").exists())
        self.assertFalse((self.run_dir / "rawvol-stage.sum").exists())
        self.assertFalse((self.root / ".bko-holt").exists())

    def test_refusals_leave_nothing(self):
        # The repository is on the drive, and it hasn't room for the LV's full size.
        exe(self.bin / "df", "#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted'\necho 'x 100 98 2 98% /'\n")
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn("wouldn't surely fit in the repository on the drive (0 MiB free)", r.stdout)
        self.assertNotIn("OK:", r.stdout)
        self.assertNotIn("backup -", self.rlog.read_text())
        self.assert_left_nothing()
        (self.bin / "df").unlink()
        # A size that isn't the dump's.
        self.layout.write_text(json.dumps(dump(size=SIZE + 4096)))
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn(f"holds {SIZE} bytes, the dump's LV {SIZE + 4096}", r.stdout)
        self.assert_left_nothing()
        self.layout.write_text(json.dumps(dump()))
        # rustic-bko's backup of the stream fails (reading nothing: the reader sees a broken pipe).
        env = self.env
        self.env = {**env, "FAKE_RUSTIC_FAIL": "backup-stdin"}
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.env = env
        self.assertRegex(r.stdout, rf"NO: {VG}/{LV}: (rustic-bko's backup of its stream failed|reading .* failed)")
        self.assertNotIn(f"{VG}/{LV} ", (self.run_dir / "baseline/rawvol.txt").read_text())
        self.assert_left_nothing()
        # A stream that isn't the LV's size (the device said one size and read another).
        exe(self.bin / "blockdev", f"#!/bin/sh\necho {SIZE}\n")
        self.dev.write_bytes(content()[:SIZE - 4096])
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn(f"NO: {VG}/{LV}: the stream held {SIZE - 4096} bytes, not the LV's {SIZE}", r.stdout)
        self.assert_left_nothing()
        # No repository to stream into.
        r = self.sh("RUSTIC=()\n" + self.stage_body().split("\n", 1)[1] + "rawvol_unstage")
        self.assertIn("NO: no repository to stream the raw volumes into", r.stdout)

    def test_network_repository_has_no_room_check(self):
        # The repository on the REST server: the drive's free space isn't the repository's.
        exe(self.bin / "df", "#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted'\necho 'x 100 98 2 98% /'\n")
        rest = self.t / "rest-repo"
        self.repo, self.repo_arg = rest, "rest:http://bs1@192.0.2.1:8432/bs1/run"
        self.env = {**self.env, "FAKE_RUSTIC_REST_DIR": str(rest)}
        r = self.sh(self.stage_body() + "rawvol_unstage")
        self.assertIn("OK: 1 raw volumes streamed", r.stdout, r.stdout + r.stderr)
        self.assertEqual(self.image(self.snaps()[0]), content())
        self.assertIn("-r rest:http://bs1@192.0.2.1:8432/bs1/run", self.rlog.read_text())

    def tree_backup(self, with_sums=True):
        """The tree's backup, as bs1-backup's: the stage (the checksums) at .bko-holt/raw."""
        tree = self.t / "tree"
        cp = f"mkdir -p {tree}/.bko-holt && cp -a {self.run_dir}/rawvol-stage {tree}/.bko-holt/raw\n" if with_sums else ""
        return (f"rm -rf {tree}; mkdir -p {tree}/etc && echo nobara >{tree}/etc/hostname\n" + cp +
                f'"${{RUSTIC[@]}}" backup --set-atime yes --as-path {SNAP} {tree} || echo TREE-FAILED\n')

    def test_merge(self):
        body = self.stage_body() + self.tree_backup() + 'rawvol_unstage\nif rawvol_merge ' + str(self.layout) + '; then echo "MERGED: $RAWVOL_SAY"; else echo "NO MERGE: $RAWVOL_SAY"; fi\n'
        r = self.sh(body)
        self.assertIn("MERGED: the tree's snapshot and the raw volumes' 1 merged into one", r.stdout, r.stdout + r.stderr)
        snaps = self.snaps()
        self.assertEqual(len(snaps), 1)
        self.assertEqual(snaps[0]["paths"], [SNAP, SNAP + IMAGE])
        # The one snapshot load restores holds the tree, the image and its checksum.
        self.assertEqual(self.image(snaps[0]), content())
        self.assertIn(f"{SNAP}/etc/hostname", snaps[0]["files"])
        self.assertIn(f"{SNAP}{IMAGE}.sha256", snaps[0]["files"])
        calls = self.rlog.read_text().splitlines()
        merge = [c for c in calls if " merge " in f" {c} "]
        self.assertEqual(len(merge), 1)
        self.assertIn("merge --delete ", merge[0])
        self.assertEqual(len(merge[0].split("--delete ")[1].split()), 2)
        self.assertTrue(any(c.endswith(f"ls --json --long --recursive latest:{SNAP}/.bko-holt") for c in calls))

    def test_merge_refusals(self):
        # Without the checksum in the tree's snapshot: load would find the image unchecked.
        r = self.sh(self.stage_body() + self.tree_backup(with_sums=False) + 'rawvol_unstage\nrawvol_merge ' + str(self.layout) + ' || echo "NO MERGE: $RAWVOL_SAY"\n')
        self.assertIn(f"NO MERGE: the merged snapshot's {SNAP}/.bko-holt/raw isn't what load will look for: no {VG}/{LV}.img.sha256", r.stdout, r.stdout + r.stderr)
        # A snapshot of anything else in the run's repository: no merge at all.
        shutil.rmtree(self.repo)
        self.rlog.write_text("")
        body = (self.stage_body() + self.tree_backup() + f'"${{RUSTIC[@]}}" backup --as-path /else {self.t}/tree/etc\n'
                'rawvol_unstage\nrawvol_merge ' + str(self.layout) + ' || echo "NO MERGE: $RAWVOL_SAY"\n')
        r = self.sh(body)
        self.assertIn("NO MERGE: the repository should hold one snapshot of the tree and one of each raw volume, and holds a snapshot of ['/else']", r.stdout, r.stdout + r.stderr)
        self.assertNotIn(" merge ", self.rlog.read_text())
        # No tree snapshot.
        shutil.rmtree(self.repo)
        r = self.sh(self.stage_body() + 'rawvol_unstage\nrawvol_merge ' + str(self.layout) + ' || echo "NO MERGE: $RAWVOL_SAY"\n')
        self.assertIn(f"0 snapshots of {SNAP}", r.stdout)

    def test_no_raw_volumes_no_change(self):
        self.layout.write_text(json.dumps(dump(raw=False)))
        r = self.sh(f'rawvol_stream {self.layout} {self.run_dir}/rawvol-stage {self.run_dir}/rec; echo "rc $? [$RAWVOL_SAY]"; '
                    f'rawvol_merge {self.layout}; echo "rc $? [$RAWVOL_SAY]"; rawvol_unstage; echo "rc $?"')
        self.assertEqual(r.stdout, "rc 0 []\nrc 0 []\nrc 0\n")
        self.assertFalse((self.run_dir / "rawvol-stage").exists())
        self.assertEqual(self.log.read_text(), "")
        self.assertEqual(self.rlog.read_text(), "")

    def test_same(self):
        rec = self.run_dir / "baseline/rawvol.txt"
        want = hashlib.sha256(content()).hexdigest()
        rec.write_text(f"{VG}/{LV} {SIZE} {want} /dev/{VG}/{LV}\n")
        r = self.sh(f'rawvol_same {self.layout} {rec}; echo "rc $?"')
        self.assertEqual(r.stdout.splitlines(), [f"{VG}/{LV} {SIZE} {want} same", "rc 0"])
        # One byte off: by its checksum, not skipped.
        b = bytearray(content())
        b[SIZE // 2] = 1
        self.dev.write_bytes(bytes(b))
        r = self.sh(f'rawvol_same {self.layout} {rec}; echo "rc $?"')
        self.assertRegex(r.stdout, rf"DIFFERS {VG}/{LV}: .*SHA-256 is [0-9a-f]{{64}}, the source's {want}")
        self.assertIn("rc 1", r.stdout)
        # Gone, and lvchange can't bring it.
        self.dev.unlink()
        r = self.sh(f'rawvol_same {self.layout} {rec}; echo "rc $?"')
        self.assertIn(f"DIFFERS {VG}/{LV}: no {self.dev}", r.stdout)
        self.assertIn(f"lvchange -ay -K {VG}/{LV}", self.log.read_text())
        # No record.
        rec.unlink()
        r = self.sh(f'rawvol_same {self.layout} {rec}; echo "rc $?"')
        self.assertIn("DIFFERS no record", r.stdout)


class Restore(Base):
    def block(self):
        t = (BS1 / "bs1-restore").read_text()
        i = t.index("# Raw volumes (Nobara's nobara_reserve: bs1-backup's rawvol_stream")
        j = t.index("# A reformatted btrfs's snapshots", i)
        self.assertLess(t.index('changes=$(awk'), i)
        self.assertLess(t.index("if grep -qE '^-    \"\\.bko-holt[/\"]'"), i)
        return t[i:j]

    def run_block(self, diff, changes):
        att = self.t / "attempt"
        att.mkdir(exist_ok=True)
        (att / "diff.txt").write_text(diff)
        body = (f"FREEBSD=\nRUN={self.run_dir}\nATTEMPT={att}\nchanges={changes}\n"
                'die() { echo "DIE: $*"; exit 1; }\n' + self.block() +
                'echo "changes=$changes"\n')
        (self.run_dir / "layout.json").write_text(self.layout.read_text())
        return self.sh(body)

    def test_restore_diff(self):
        want = hashlib.sha256(content()).hexdigest()
        (self.run_dir / "baseline/rawvol.txt").write_text(f"{VG}/{LV} {SIZE} {want} /dev/{VG}/{LV}\n")
        diff = (f'-    ".bko-holt/raw/{VG}/"\n-    ".bko-holt/raw/{VG}/{LV}.img"\n-    ".bko-holt/raw/{VG}/{LV}.img.sha256"\n'
                '-    ".bko-holt/raw/other.img"\nM    "etc/issue.net"\n')
        r = self.run_block(diff, 5)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("changes=2", r.stdout)   # other.img and etc/issue.net stay differences
        self.assertIn("3 of the diff's removals are the raw volumes' images", r.stdout)
        self.assertIn(f"{VG}/{LV} {SIZE} {want} same", (self.t / "attempt/rawvol.txt").read_text())
        # The restored LV isn't the source's bytes: stopped, whatever the diff says.
        self.dev.write_bytes(b"\1" * SIZE)
        r = self.run_block(diff, 5)
        self.assertIn("DIE: a restored raw volume isn't the source's bytes", r.stdout)
        self.assertNotIn("changes=", r.stdout)

    def test_no_raw_volumes(self):
        self.layout.write_text(json.dumps(dump(raw=False)))
        r = self.run_block('M    "etc/issue.net"\n', 1)
        self.assertEqual(r.stdout, "changes=1\n")
        self.assertEqual(self.log.read_text(), "")


class Backup(unittest.TestCase):
    T = (BS1 / "bs1-backup").read_text()

    def test_wiring(self):
        t = self.T
        self.assertIn("trap 'rawvol_unstage; rawpart_unstage; drop_tree' EXIT", t)
        # The mount point before the manifest (the restore brings it back); the repository's init
        # after it, then the stream into it, before the tree's backup; unstaged after that, then
        # the snapshots merged, before the read-back.
        mp = t.index("    rawvol_mountpoint || die")
        self.assertLess(t.index("make_tree \"$disk\" \"$RUN/layout.json\""), mp)
        man = t.index('bs1-manifest" "$TREE" "$B/manifest.tsv"')
        self.assertLess(mp, man)
        init = t.index('must "${RUSTIC[@]}" init')
        st = t.index('rawvol_stream "$RUN/layout.json" "$RUN/rawvol-stage" "$B/rawvol.txt"')
        tree = t.index('must "${RUSTIC[@]}" backup --set-atime yes --as-path "$SNAP" "$TREE"')
        un = t.index("    rawvol_unstage\n")
        merge = t.index('    rawvol_merge "$RUN/layout.json" || die "$RAWVOL_SAY"')
        check = t.index('must "${RUSTIC[@]}" check --read-data')
        self.assertLess(man, init)
        self.assertLess(init, st)
        self.assertLess(st, tree)
        self.assertLess(tree, un)
        self.assertLess(un, merge)
        self.assertLess(merge, check)
        self.assertNotIn("rawvol_stage", t)
        # The room: room_need's (no stage for the raw volumes, and nothing checked again by one).
        self.assertIn('room=$(room_need "$disk" "$RUN/layout.json") || die "$room"', t)
        self.assertNotIn("held", t)
        # The preflight says what it would stream, and phase 1 checks the same before the tree.
        self.assertEqual(t.count('rawvol_preflight "$tmp"'), 1)
        self.assertLess(t.index('rawvol_preflight "$RUN/layout.json"'), t.index('step "the tree to back up"'))

    def test_unhinted_check(self):
        lib = bash_functions(BS1 / "bs1-backup", "unhinted_check")
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "layout.json"
            script = f"is_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\nis_ostree() {{ return 1; }}\nOSTYPE=linux\n{lib}\nunhinted_check {p}"
            p.write_text(json.dumps(dump()))
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            d2 = dump()
            d2["storage"]["backup_sources"].append({"path": "/other", "from": None, "fstype": "btrfs"})
            # Only fstype raw at /.bko-holt/raw/ passes: a file system there doesn't.
            d2["storage"]["backup_sources"].append({"path": "/.bko-holt/raw/vg/x.img", "from": None, "fstype": "ext4"})
            p.write_text(json.dumps(d2))
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
            self.assertEqual(r.returncode, 1)
            self.assertIn("/other /.bko-holt/raw/vg/x.img", r.stdout)
            self.assertNotIn(IMAGE, r.stdout)


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


class Manifest(unittest.TestCase):
    """The baseline's manifest is written with /.bko-holt/raw made (empty), and the restore brings that
    directory back without what was under it: the two agree, and a restore without it doesn't."""

    M = load("bs1_manifest_rawvol_under_test", BS1 / "bs1-manifest")

    def manifest(self, root, out):
        if hasattr(os, "listxattr"):
            self.M.write(str(root), str(out))
        else:
            from unittest import mock
            with mock.patch.object(self.M, "xattrs", lambda p: "-"):
                self.M.write(str(root), str(out))
        return out

    def compare(self, a, b):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = self.M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def test_mount_point(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d) / "root"
            (root / "etc").mkdir(parents=True)
            (root / "etc/hostname").write_text("nobara\n")
            (root / ".bko-holt/raw").mkdir(parents=True)
            os.chmod(root / ".bko-holt", 0o700)
            os.chmod(root / ".bko-holt/raw", 0o700)
            a = self.manifest(root, Path(d) / "a.tsv")
            self.assertIn(".bko-holt/raw", a.read_text())
            rc, out = self.compare(a, self.manifest(root, Path(d) / "b.tsv"))
            self.assertEqual(rc, 0, out)
            os.chmod(root / ".bko-holt/raw", 0o755)
            rc, out = self.compare(a, self.manifest(root, Path(d) / "c.tsv"))
            self.assertEqual(rc, 1, out)
            shutil.rmtree(root / ".bko-holt")
            rc, out = self.compare(a, self.manifest(root, Path(d) / "e.tsv"))
            self.assertEqual(rc, 1, out)


if __name__ == "__main__":
    unittest.main()
