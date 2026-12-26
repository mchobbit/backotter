"""ht1.sh's raw volumes (crate::qubes::raw_volumes: an LV the dump takes as its bytes, such as
Nobara's read-only nobara_reserve with no file system, docs/design/nobara.md G7): the dump's list of
them (RAWVOLS_PY), rawvol_stage's copies of vm-mount's LV mappings (on files standing for them, with
fake mount, systemd-escape and df), and their place in the source and backup phases.  HoltTest1 nob1
on Chopin failed load's restore stage for want of them: the backup of the mounted tree had no
/.bko-holt.  No VM, no root, no host."""

import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
HT1 = TESTVM / "holttest1d" / "ht1.sh"
TEXT = HT1.read_text()

VG, LV = "nobara_5d21d0c40641", "nobara_reserve"
IMAGE = f"/.bko-holt/raw/{VG}/{LV}.img"


def var(name):
    m = re.search(rf"^{name}='(.*?)'\n", TEXT, re.M | re.S)
    assert m, f"no {name} in ht1.sh"
    return m.group(0)


def function(name):
    m = re.search(rf"^{re.escape(name)}\(\) {{\n.*?^}}\n", TEXT, re.M | re.S)
    assert m, f"no function {name} in ht1.sh"
    return m.group(0)


def body(name):
    return function(name)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def dump(size=3 * 1048576, source=f"/dev/{VG}/{LV}", path=IMAGE):
    """A Nobara-like dump: root, home and swap mounted or swap, the reserve a raw volume; a GNOME OS
    style raw partition's source beside it, which isn't the raw volumes' business."""
    lvs = [{"name": n, "size_bytes": s} for n, s in (("root", 56312725504), ("home", 9688842240), (LV, size))]
    return {"storage": {
        "lvm": {"volume_groups": [{"name": VG, "logical_volumes": lvs}]},
        "backup_sources": [
            {"path": "/", "from": "/", "fstype": "ext4"},
            {"path": "/home", "from": "/home", "fstype": "ext4"},
            {"path": path, "from": None, "device": "dm-4", "fstype": "raw", "source": source},
            {"path": "/.bko-holt/rawpart/ab-cd.img", "from": None, "fstype": "raw"},
        ]}}


class RawVols(unittest.TestCase):
    """RAWVOLS_PY: VG LV SIZE PATH a raw volume, "?" first for one load couldn't find."""

    def run_py(self, d):
        with tempfile.TemporaryDirectory() as t:
            p = Path(t) / "src.json"
            p.write_text(json.dumps(d))
            code = var("RAWVOLS_PY").split("=", 1)[1].strip()[1:-1]
            r = subprocess.run([sys.executable, "-I", "-c", code, str(p)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.splitlines()

    def test_nobara_reserve(self):
        self.assertEqual(self.run_py(dump(59139686400)), [f"{VG} {LV} 59139686400 {IMAGE}"])

    def test_none(self):
        d = dump()
        d["storage"]["backup_sources"] = d["storage"]["backup_sources"][:2]
        self.assertEqual(self.run_py(d), [])
        self.assertEqual(self.run_py({"storage": {}}), [])

    def test_not_where_load_looks(self):
        self.assertEqual(self.run_py(dump(path=f"/.bko-holt/raw/{VG}/other.img")),
                         [f"? /dev/{VG}/{LV} ? /.bko-holt/raw/{VG}/other.img"])
        self.assertEqual(self.run_py(dump(source="/dev/mapper/x")), [f"? /dev/mapper/x ? {IMAGE}"])

    def test_no_size(self):
        d = dump()
        d["storage"]["lvm"]["volume_groups"][0]["logical_volumes"].pop()
        self.assertEqual(self.run_py(d), [f"{VG} {LV} ? {IMAGE}"])


@unittest.skipUnless(sys.platform.startswith("linux"), "ht1.sh runs on Linux hosts (GNU cp, stat, df)")
class Stage(unittest.TestCase):
    """rawvol_stage and rawvol_unstage, on a file standing for vm-mount's mapping of the LV."""

    SIZE = 3 * 1048576

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.r = self.t / "run"
        (self.r / "dumps").mkdir(parents=True)
        (self.r / "logs").mkdir()
        (self.r / "dumps/src.json").write_text(json.dumps(dump(self.SIZE)))
        self.mp = self.t / "mnt" / "ht1-src"
        (self.mp / ".bko-holt/raw").mkdir(parents=True)
        os.chmod(self.mp / ".bko-holt/raw", 0o750)
        os.utime(self.mp / ".bko-holt/raw", ns=(1_700_000_000_000_000_000, 1_600_000_000_000_000_000))
        self.xattr = True
        try:
            os.setxattr(self.mp / ".bko-holt/raw", "user.bko-test", b"label")
        except OSError:
            self.xattr = False
        self.mapper = self.t / "mapper"
        self.mapper.mkdir()
        # The LV: a MiB of data, a hole, a MiB of data.
        self.dev = self.mapper / "vmm-nbd0-nobara_5d21d0c40641-nobara_reserve"
        with open(self.dev, "wb") as f:
            f.write(os.urandom(1048576))
            f.seek(2 * 1048576)
            f.write(os.urandom(1048576))
        self.state = self.t / "vm-mount"
        self.state.mkdir()
        self.write_state(f"lv {VG} {LV} {self.dev.name}")
        self.bin = self.t / "bin"
        self.bin.mkdir()
        self.mounts = self.t / "mount.log"
        exe(self.bin / "mount", f'#!/bin/sh\necho "$*" >>"{self.mounts}"\n')
        exe(self.bin / "umount", f'#!/bin/sh\necho "umount $*" >>"{self.mounts}"\n')
        exe(self.bin / "mountpoint", "#!/bin/sh\nexit 1\n")
        exe(self.bin / "systemd-escape", '#!/bin/sh\necho state\n')
        exe(self.bin / "blockdev", "#!/bin/sh\nexit 1\n")

    def write_state(self, *lines):
        (self.state / "state").write_text("/dev/nbd0\nnbd /dev/nbd0\n" + "".join(f"{x}\n" for x in lines))

    def run_stage(self, call="rawvol_stage \"$SRC_MP\""):
        fns = "".join(function(n) for n in ("rawvol_source", "rawvol_stage", "rawvol_unstage"))
        fns = fns.replace("/run/vm-mount/", f"{self.state}/")
        pre = (f"R={self.r}\nSRC_MP={self.mp}\nfails=0\n"
               'say() { echo "$*" | tee -a "$R/report.txt"; }\nok() { say "PASS $*"; }\n'
               'bad() { say "FAIL $*"; fails=$((fails + 1)); }\n'
               f'sshk() {{ echo "sshk $*" >>"{self.mounts}"; }}\ngkey=k\n'
               f"{var('RAWVOLS_PY')}{var('RAWVOL_META_PY')}"
               f"RAWVOLSTAGE=$R/rawvol-stage RAWVOL_MAPPER={self.mapper}\n")
        script = f"set -uo pipefail\n{pre}\n{fns}\n{call}; echo \"rc=$?\"\n"
        env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"}
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_staged_and_bound(self):
        out = self.run_stage()
        self.assertIn("rc=0", out)
        self.assertIn(f"PASS rawvol: 1 raw volumes staged from the source's LVs ({VG}/{LV};", out)
        stage = self.r / "rawvol-stage"
        img = stage / VG / f"{LV}.img"
        self.assertEqual(img.read_bytes(), self.dev.read_bytes())
        # Sparse: the hole stays one (load's raw-write writes only what differs).
        self.assertLess(os.stat(img).st_blocks * 512, self.SIZE)
        want = hashlib.sha256(self.dev.read_bytes()).hexdigest()
        self.assertEqual((stage / VG / f"{LV}.img.sha256").read_text(), f"{want}  {LV}.img\n")
        self.assertEqual((self.r / "logs/rawvol-stage.txt").read_text(), f"{VG}/{LV} {self.SIZE} {want} {self.dev}\n")
        self.assertEqual(self.mounts.read_text().splitlines(), [
            f"--bind {stage} {self.mp}/.bko-holt/raw", f"-o remount,bind,ro,noatime {self.mp}/.bko-holt/raw"])
        # The stage's root stands for the source's own directory in the backup.
        src, dst = os.stat(self.mp / ".bko-holt/raw"), os.stat(stage)
        self.assertEqual(stat.S_IMODE(dst.st_mode), 0o750)
        self.assertEqual((dst.st_uid, dst.st_gid, dst.st_mtime_ns), (src.st_uid, src.st_gid, src.st_mtime_ns))
        if self.xattr:
            self.assertEqual(os.getxattr(stage, "user.bko-test"), b"label")
        # Unstaged: gone (the bind isn't there: mountpoint says so).
        self.run_stage("rawvol_unstage")
        self.assertFalse(stage.exists())

    def test_lvm_activated_group(self):
        """A group LVM activated itself (thin, cache, raid): /dev/VG/LV, which isn't here."""
        self.write_state(f"vg {VG} /dev/nbd0p3")
        out = self.run_stage()
        self.assertIn(f"FAIL rawvol: {VG}/{LV}: no /dev/{VG}/{LV} (not active?)", out)
        self.assertIn("rc=1", out)
        self.assertFalse((self.r / "rawvol-stage").exists())

    def test_refusals(self):
        self.write_state("lv othervg x vmm-nbd0-othervg-x")
        self.assertIn(f"FAIL rawvol: {VG}/{LV}: vm-mount set up no volume group {VG}", self.run_stage())
        self.write_state(f"lv {VG} {LV} {self.dev.name}")
        # The LV isn't the dump's size.
        with open(self.dev, "ab") as f:
            f.write(b"x")
        out = self.run_stage()
        self.assertIn(f"holds {self.SIZE + 1} bytes, the dump's LV {self.SIZE}", out)
        self.assertNotIn("PASS", out)
        os.truncate(self.dev, self.SIZE)
        # No room for the LV at its full size.
        exe(self.bin / "df", "#!/bin/sh\necho Avail; echo 1048576\n")
        out = self.run_stage()
        self.assertIn("3 MiB wouldn't surely fit", out)
        self.assertIn("(1 MiB free; run on /bkoscratch: HT_RAM=0)", out)
        (self.bin / "df").unlink()
        # No mount point in the source's tree.
        os.rmdir(self.mp / ".bko-holt/raw")
        self.assertIn("has no .bko-holt/raw to bind the images at (rawvol_source makes it)", self.run_stage())
        self.assertFalse(self.mounts.exists())

    def test_none_listed(self):
        (self.r / "dumps/src.json").write_text(json.dumps({"storage": {"backup_sources": []}}))
        self.assertEqual(self.run_stage().strip(), "rc=0")
        self.assertEqual(self.run_stage("rawvol_source").strip(), "rc=0")
        self.assertFalse(self.mounts.exists())

    def test_source_makes_the_mount_point(self):
        out = self.run_stage("rawvol_source")
        self.assertIn("PASS rawvol: the dump lists 1 raw volumes; /.bko-holt/raw made", out)
        self.assertEqual(self.mounts.read_text(), "sshk k mkdir -p /.bko-holt/raw\n")


class Wiring(unittest.TestCase):
    """The mount point made in the live source after its dump; the images staged with the source
    mounted, before the backup, and gone before fsmeta's record of the source; let go on a cut."""

    def test_backup(self):
        b = body("phase_backup")
        self.assertLess(b.index('rawpart_stage "$SRC_MP"'), b.index('rawvol_stage "$SRC_MP"'))
        self.assertLess(b.index('rawvol_stage "$SRC_MP"'), b.index('backup --set-atime yes "$SRC_MP"'))
        self.assertLess(b.index('backup --set-atime yes "$SRC_MP"'), b.index("    rawvol_unstage\n"))
        self.assertLess(b.index("    rawvol_unstage\n"), b.index('fsmeta.py" record "$SRC_MP"'))

    def test_source(self):
        s = body("phase_source")
        self.assertLess(s.index('/root/bko-holt dump "${dflags[@]}" > "$R/dumps/src.json"'),
                        s.index('rawvol_source || { vm_down "$gkey"; return; }'))
        self.assertLess(s.index('rawvol_source || { vm_down "$gkey"; return; }'), s.rindex('    vm_down "$gkey"\n'))

    def test_release_and_bulk(self):
        rel = re.search(r"^ht_release\(\) \{.*\}$", TEXT, re.M).group(0)
        self.assertIn("rawvol_unstage;", rel)
        self.assertLess(rel.index("rawvol_unstage;"), rel.index('"$T/vm-umount" "$HT_MOUNTED"'))
        self.assertIn("HT_BULK+=(rawvol-stage)", TEXT)


if __name__ == "__main__":
    unittest.main()
