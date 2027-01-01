"""bko-stick-backup leaves alone a disk whose partition 4 isn't its own
(docs/design/rescue-disk.md, R6).  mybig512 became the rescue disk on
2026-12-06: partitions 1-3 the stick image, partition 4 an XFS named
bko-backups holding the BackShot1 backups.  Booted from it, bko-stick-backup
would find "the stick" with a partition 4 already there, and must stop at
its GPT name, before it writes anything, with or without --wipe-old-backups
and --dry-run.

The script needs root, a booted stick and bash 4, and the Mac has bash 3.2.
So this runs only its "the stick's partitions" block (up to "2. The source"),
with the functions it calls and the real bko-stick-lib, against a fake
sfdisk -J of the rescue disk, a /sys under a temporary directory, and a fake
for every tool that could write to a disk.  Every fake logs its call: a
refused run may only have read the GPT and the disk's size.  Everything
before that block (stick_lock, find_stick, BACKOTTER mounted read-only,
copy_tools into a tmpfs) writes only to /run, which a reading of the script
checks, not this."""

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

if os.geteuid() == 0:
    # Fakes stand in for sgdisk, mkfs and the rest; as root, one that slipped
    # through would reach a real disk.
    raise unittest.SkipTest("bko-stick-backup's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BIN = TESTS.parent.parent.parent / "stick" / "layer" / "usr" / "local" / "bin"
SCRIPT = BIN / "bko-stick-backup"
LIB = BIN / "bko-stick-lib"
BASH = shutil.which("bash")

# Every tool the block (or a later step, had it gone on) could touch a disk
# with: each is a logging fake, and the system's own are never on PATH.
FAKED = ("sfdisk", "sgdisk", "partx", "partprobe", "blkid", "blockdev", "dd", "mount", "umount",
         "udevadm", "btrfs", "wipefs", "losetup", "mkfs", "mkfs.btrfs", "mkfs.xfs", "mkfs.vfat",
         "sync", "dumpe2fs")
# What the script could reboot or power off with, or write a disk by another
# name with: never on PATH either.
NEVER = {"systemctl", "reboot", "shutdown", "halt", "poweroff", "init", "telinit", "kexec",
         "nsenter", "diskutil", "newfs_hfs", "newfs_apfs", "fdisk", "gpt", "pdisk", "asr"}
# The only calls a refused run may make: reading the GPT and the disk's size.
READS = {"sfdisk -J /dev/sdz", "blockdev --getss /dev/sdz", "blockdev --getsize64 /dev/sdz"}

SECTORS = 1_000_215_216     # mybig512's, 512-byte sectors
P4_START = 16 << 21         # 16 GiB, where the rescue disk's partition 4 starts


def system_tools(into):
    """INTO: a link to each of the system's tools, less the faked and NEVER."""
    into.mkdir()
    for d in ("/usr/sbin", "/usr/bin", "/sbin", "/bin"):
        try:
            names = os.listdir(d)
        except OSError:
            continue
        for n in names:
            src = os.path.join(d, n)
            if (n in FAKED or n in NEVER or n.startswith(("mkfs", "mke2fs", "newfs", "xfs_", "fsck")) or
                    (into / n).exists() or not os.access(src, os.X_OK) or os.path.isdir(src)):
                continue
            os.symlink(src, into / n)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(text, name, where="bko-stick-backup"):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}() in {where}"
    return m.group(0)


def partitions_block():
    """The script's globals, the functions the block calls, and the block."""
    text = SCRIPT.read_text()
    head = re.search(r"^CFG=/mnt/bko-config .*?^GIB=\d+\n", text, re.M | re.S)
    block = re.search(r"""^step "the stick's partitions"\n.*?(?=^# ---- 2\. The source)""", text, re.M | re.S)
    assert head and block, "bko-stick-backup's globals or its partitions block moved"
    # The refusal this test is about must still be in the block.
    assert "it isn't bko-stick-backup's, so this leaves it alone" in block.group(0)
    # (part_dev moved to bko-stick-lib with bko-stick-restore, d6b9660c; taken
    # from there and defined again after the lib, so its /sys/ is the fake's)
    funcs = function(LIB.read_text(), "part_dev", "bko-stick-lib")
    funcs += "".join(function(text, n) for n in ("stick_table", "old_fs", "probe_old", "olds_text", "old_text", "old_copy", "half_check"))
    return head.group(0), funcs, block.group(0)


@unittest.skipUnless(BASH, "needs bash")
class Partition4NotOurs(unittest.TestCase):

    def setUp(self):
        self.t = t = Path(tempfile.mkdtemp(prefix="bko-stick-backup-p4-"))
        self.addCleanup(shutil.rmtree, t, True)
        b = self.bin = t / "bin"
        b.mkdir()
        self.sys_bin = t / "sysbin"
        system_tools(self.sys_bin)
        os.symlink(sys.executable, b / "python3")
        for n in FAKED:
            exe(b / n, f'#!/bin/sh\necho "{n} $*" >>{t}/calls\nexit 1\n')
        exe(b / "sfdisk", f"""#!/bin/sh
echo "sfdisk $*" >>{t}/calls
[ "$*" = "-J /dev/sdz" ] || exit 1
cat {t}/table.json
""")
        exe(b / "blockdev", f"""#!/bin/sh
echo "blockdev $*" >>{t}/calls
case "$*" in
"--getss /dev/sdz") echo 512 ;;
"--getsize64 /dev/sdz") echo {SECTORS * 512} ;;
*) exit 1 ;;
esac
""")
        # What partition 4 holds, for a run that gets past its name.
        exe(b / "blkid", f"""#!/bin/sh
echo "blkid $*" >>{t}/calls
case "$*" in
"-p -s TYPE -o value /dev/sdz4") echo xfs ;;
"-p -s LABEL -o value /dev/sdz4") echo mybig512 ;;
*) exit 2 ;;
esac
""")
        exe(b / "sync", f'#!/bin/sh\necho "sync $*" >>{t}/calls\n')
        for n in range(1, 5):
            (t / f"sys/class/block/sdz/sdz{n}").mkdir(parents=True)
            (t / f"sys/class/block/sdz/sdz{n}/partition").write_text(f"{n}\n")
        (t / "work").mkdir()
        (t / "run").mkdir()

    def table(self, p4_name):
        """The rescue disk's GPT, as sfdisk -J gives it (R4)."""
        parts = [
            (1, 64, 1955776, "ISO9660", "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"),
            (2, 1955840, 8192, "Appended2", "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"),
            (3, 1964032, 524288, "Appended3", "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7"),
            (4, P4_START, SECTORS - P4_START - 34, p4_name, "0FC63DAF-8483-4772-8E79-3D69D8477DE4"),
        ]
        (self.t / "table.json").write_text(json.dumps({"partitiontable": {
            "label": "gpt", "device": "/dev/sdz", "unit": "sectors", "sectorsize": 512,
            "partitions": [{"node": f"/dev/sdz{n}", "start": s, "size": z, "type": ty,
                            "uuid": f"0000000{n}-0000-4000-8000-00000000000{n}", "name": nm}
                           for n, s, z, nm, ty in parts]}}))

    def run_block(self, wipe=False, dry=False):
        head, funcs, block = partitions_block()
        t = self.t
        text = f"""set -uo pipefail
. {LIB}
{head}RUN={t}/run WORK={t}/work BK={t}/bk CFG={t}/cfg SRC={t}/src
LOG=$WORK/run.log LOGDIR=$WORK STEP=starting REASON=
STICK=sdz cfg_no=3 WIPE={'yes' if wipe else 'no'} DRY={'yes' if dry else 'no'}
{funcs}{block}echo "PAST THE PARTITION CHECKS"
""".replace("/sys/", f"{t}/sys/")
        exe(t / "block.sh", text)
        env = {"PATH": f"{self.bin}:{self.sys_bin}", "LC_ALL": "C", "TMPDIR": str(t)}
        return subprocess.run([BASH, str(t / "block.sh")], capture_output=True, text=True, timeout=30, env=env)

    def calls(self):
        p = self.t / "calls"
        return p.read_text().splitlines() if p.exists() else []

    def test_rescue_disk_is_refused_before_any_write(self):
        self.table("bko-backups")
        for wipe in (False, True):
            for dry in (False, True):
                with self.subTest(wipe_old_backups=wipe, dry_run=dry):
                    (self.t / "calls").unlink(missing_ok=True)
                    r = self.run_block(wipe=wipe, dry=dry)
                    out = r.stdout + r.stderr
                    self.assertEqual(r.returncode, 1, out)
                    self.assertIn("STOPPED: the stick's partition 4 is named 'bko-backups', not BKOBACKUP: "
                                  "it isn't bko-stick-backup's, so this leaves it alone", r.stdout)
                    self.assertNotIn("PAST THE PARTITION CHECKS", out)
                    # Nothing but the GPT and the size read: no partx, no
                    # blkid of partition 4, no mount, sgdisk or mkfs.
                    calls = self.calls()
                    self.assertTrue(calls, "the block read nothing: did it run?")
                    self.assertEqual([c for c in calls if c not in READS and c != "sync "], [], out)

    def test_its_own_partition_4_gets_past_the_name(self):
        # The control: named BKOBACKUP, the same disk goes on to look at what
        # partition 4 holds (and stops there, at the XFS), so the refusal
        # above is the name's.
        self.table("BKOBACKUP")
        r = self.run_block()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertNotIn("is named", r.stdout)
        self.assertIn("/dev/sdz4 holds xfs labelled 'mybig512', not a btrfs labelled BKOBACKUP: "
                      "this leaves it alone", r.stdout)
        self.assertIn("blkid -p -s TYPE -o value /dev/sdz4", self.calls())
        self.assertEqual([c for c in self.calls() if not c.startswith(("sfdisk -J", "blockdev --get", "blkid -p", "sync"))],
                         [])


if __name__ == "__main__":
    unittest.main()
