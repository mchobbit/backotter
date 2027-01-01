"""bs1-restore --load-wipes (docs/design/bs1-all.md, "Interface contracts", piece c),
and the binaries' --version and sha256 in every mode.

With --load-wipes the script's own release and wipe (vgchange -an, mdadm --stop,
zpool export, the "still active" check, the wipefs loops, blockdev --rereadpt)
are skipped and bko-holt load --erase does them.  Every guard stays: the serial
right before the commit, nothing mounted, the plan's drive/stick/bystander
checks, --only-disk.  It refuses before anything is erased unless load's plan
says the partition stage runs (plan.txt has one, and load's --json plan says
will_erase for the internal disk), and fails after the commit if load reports
partition, format or restore "done already".  FreeBSD: exit 2.  A failure
after it says the disk was wiped only once load's own log shows it zeroed the
disk (after its wipefs), "may have been" once a stage of load's began, and
"not" before that.

The whole of bs1-restore runs here, unprivileged, against fakes: a copy of it
and bs1-common beside a fake bko-holt and rustic-bko, every system tool it calls
(lsblk, findmnt, blkid, wipefs, ...) a script that logs its argv, and /cdrom and
/sys under a temporary directory.  Nothing touches a disk."""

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

if os.geteuid() == 0:
    # BackShot1's scripts against fakes: as root, one slip reaches real disks.
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")
RESTORE_TEXT = (BS1 / "bs1-restore").read_text()
QEMU_TEXT = (BS1 / "bs1-qemu.py").read_text()

SERIAL = "SER1"
RUN = "testos-20261214-100000"
HOLT = "bko-holt"
RUSTIC = "rustic-bko"


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


LOGGED = '#!/bin/sh\necho "$(basename "$0") $*" >>"$T/calls"\n'

FAKES = {
    # The internal disk nvme0n1 (SER1), the drive sda, the stick sdb.
    "lsblk": LOGGED + r'''case "$*" in
  "-dnro NAME,TYPE") printf 'nvme0n1 disk\nsda disk\nsdb disk\n' ;;
  "-dno SERIAL /dev/nvme0n1") cat "$T/serial" ;;
  "-lnpo MOUNTPOINT /dev/nvme0n1")
    n=$(cat "$T/mp-count" 2>/dev/null || echo 0); n=$((n + 1)); echo $n >"$T/mp-count"
    if [ "$n" -ge 2 ] && [ -f "$T/mounts-later" ]; then cat "$T/mounts-later"; else printf '\n\n\n'; fi ;;
  "-lnpo NAME,TYPE /dev/nvme0n1") printf '/dev/nvme0n1 disk\n/dev/nvme0n1p1 part\n/dev/nvme0n1p2 part\n' ;;
  *) : ;;
esac
exit 0
''',
    "findmnt": LOGGED + r'''case "$*" in
  "-nro SOURCE /cdrom") echo /dev/sdb1 ;;
  "-nro FSTYPE /cdrom") echo iso9660 ;;
  "-R -rno TARGET,OPTIONS /mnt/bko-target") echo "/mnt/bko-target rw,relatime" ;;
  "-R -l -v -J "*) echo '{"filesystems": [{"target": "/mnt/bko-target", "source": "/dev/null", "fstype": "btrfs", "fsroot": "/@"}]}' ;;
esac
exit 0
''',
    "blkid": LOGGED + 'echo /dev/sda1\n',
    "tac": "#!/bin/sh\nawk '{ a[NR] = $0 } END { for (i = NR; i > 0; i--) print a[i] }'\n",
    # The host's own sync flushes every disk of the machine running the
    # tests: seconds each on a busy Mac, and bs1-restore syncs after each
    # log line, so the runs took 30 s and timed out under t2 self-test.
    "sync": "#!/bin/sh\nexit 0\n",
}
FAKES["unshare"] = FAKES["timeout"] = '#!/bin/sh\nshift\nexec "$@"\n'
for _n in ("wipefs", "blockdev", "vgchange", "pvs", "mdadm", "zpool", "udevadm", "mount", "umount",
           "efibootmgr", "dmesg", "journalctl"):
    FAKES[_n] = LOGGED + "exit 0\n"

FAKE_HOLT = r'''#!/bin/sh
echo "bko-holt $*" >>"$T/calls"
case " $* " in
  *" --version "*) echo "bko-holt 0.3.0-test"; exit 0 ;;
  " report-bug "*) exit 0 ;;
  *" --help "*) printf 'Usage: bko-holt load LAYOUT.json\n  --only-disk DISK   the one disk load may use\n'; exit 0 ;;
  *" --only status --json "*) cat "$T/lacks"; exit 0 ;;
  *" --json "*)
    # load --json takes a key file only as a private file in a private
    # directory (key_file_unsafe, dir_mode): record what it was given.
    next=
    for w in "$@"; do
      case $next in
        pw) echo "password $w $(ls -ld "$(dirname "$w")" | cut -c1-10) $(ls -l "$w" | cut -c1-10) $(cat "$w")" >>"$T/json-keys" ;;
        key) f=${w#*=}; echo "key ${w%%=*} $f $(ls -ld "$(dirname "$f")" | cut -c1-10) $(ls -l "$f" | cut -c1-10) $(cat "$f")" >>"$T/json-keys" ;;
      esac
      case $w in --password-file) next=pw ;; --key-file) next=key ;; *) next= ;; esac
    done
    # The run stopped (TERM) while the --json plan runs.
    if [ -f "$T/json-kill" ]; then kill -TERM "$PPID"; exit 0; fi
    cat "$T/plan.json"; exit "$(cat "$T/json.rc")" ;;
  *" --through restore --commit "*)
    mkdir -p "$T/holt-run/log"; cat "$T/load.log.add" >>"$T/holt-run/log/load.log"
    cat "$T/commit.out"; exit "$(cat "$T/commit.rc")" ;;
  *" --through snapshots --commit "*) printf '# ---- boot ----\n# ---- snapshots ----\n'; exit "$(cat "$T/commit.rc")" ;;
  *" --only close --commit "*) printf '# ---- close ----\n'; exit 0 ;;
  *" --through close --commit "*) printf '# ---- boot ----\n# ---- close ----\n'; exit "$(cat "$T/commit.rc")" ;;
  *" --only status "*)
    [ "$(cat "$T/commit.rc")" != 7 ] || { echo "close      done"; echo "next: mount"; exit 0; }
    echo "next: nothing; every stage is done"; exit 0 ;;
  *) cat "$T/plan.txt"; exit 0 ;;
esac
'''

FAKE_RUSTIC = r'''#!/bin/sh
echo "rustic-bko $*" >>"$T/calls"
case " $* " in
  *" --version "*) echo "rustic-bko 0.11.4+backotter.5" ;;
  *" diff "*) if [ -f "$T/diff" ]; then cat "$T/diff"; else printf 'Files: 0 new, 0 removed, 0 changed\nDirs: 0 new, 0 removed, 0 changed\n'; fi ;;
  # The snapshot @old, in the backup and then on the disk.
  *" ls "*" latest:"*/" ") echo '[{"path":"old","type":"dir","mode":493}]' ;;
  *" ls "*" latest:"*/old" ") echo '[{"path":"a","type":"file","mode":420}]' ;;
  *" ls "*) for top; do :; done
    top=${top#local:}
    echo "[{\"path\":\"$top\",\"type\":\"dir\",\"mode\":493},{\"path\":\"$top/a\",\"type\":\"file\",\"mode\":$(cat "$T/late-mode")}]" ;;
esac
exit 0
'''

PLAN_TXT = """# bko-holt load plan for layout.json
#
# Disks:
#   nvme0n1 (512 GB, SER1) -> /dev/nvme0n1
#
# Notes:
#   - nvme0n1 -> /dev/nvme0n1: the partition stage runs: --erase and no record that load wrote this table
#   - bystanders left alone (--only-disk): sda, sdb

# ---- partition ----
wipefs --all /dev/nvme0n1
sfdisk /dev/nvme0n1 <<'EOF'
label: gpt
EOF

# ---- assemble ----
# (nothing to do)

# ---- format ----
mkfs.ext4 /dev/nvme0n1p2

# Nothing was written.  To run it: bko-holt load layout.json ... --through close --commit
"""

# What load's commit appends to RUN_DIR/log/load.log: each command logged
# before it runs, a stage's head before its commands.
LOAD_LOG = """==== bko-holt load 0.3.0-test ["bko-holt", "load"]
==== stage partition
# nvme0n1 -> /dev/nvme0n1: clear the old table and signatures
wipefs --all /dev/nvme0n1
/dev/nvme0n1: 8 bytes were erased at offset 0x00000200 (gpt)
# /dev/nvme0n1: its first 4 MiB zeroed, and its last 1 MiB
dd if=/dev/zero of=/dev/nvme0n1 bs=1M count=4 conv=fsync
==== stage partition done
==== stage format
mkfs.ext4 /dev/nvme0n1p2
==== stage format done
==== stage mount
==== stage mount done
==== stage restore
==== stage restore done
"""

COMMIT_OUT = """# ---- partition ----
+ wipefs --all /dev/nvme0n1
# ---- assemble: nothing to do already
# ---- format ----
# ---- mount ----
# ---- restore ----
"""


def plan_doc(will_erase=True, node="nvme0n1"):
    tgt = {"node": node, "path": f"/dev/{node}", "erase": True}
    if will_erase is not None:
        tgt["will_erase"] = will_erase
    return {"format": "bko-holt-plan", "schema": 1, "ok": True, "exit": 0,
            "disks": [{"source": {"name": "nvme0n1"}, "target": tgt}]}


@unittest.skipUnless(BASH, "needs bash")
class LoadWipes(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-lw-")).resolve()
        self.addCleanup(shutil.rmtree, self.t, True)
        t = self.t
        fake, root, here = t / "fake", t / "root", t / "bs1"
        for d in (fake, root / "cdrom/.disk", here / "bin", here / "keys", here / "runs" / RUN):
            d.mkdir(parents=True)
        for d in ("nvme0n1", "sda", "sdb"):
            (root / "sys/block" / d / "device").mkdir(parents=True)
        (root / "cdrom/.disk/backotter.json").write_text('{"platform": "linux"}\n')
        for name, text in FAKES.items():
            exe(fake / name, text)
        os.symlink(sys.executable, fake / "python3")
        exe(here / "bin" / HOLT, FAKE_HOLT)
        exe(here / "bin" / RUSTIC, FAKE_RUSTIC)
        (here / "bs1.conf").write_text(f"SOURCE_HOST=testbed\nINTERNAL_SERIAL={SERIAL}\nBACKUP_LABEL=bkodrive\nBACKUP_REPO=\n")

        restore = RESTORE_TEXT
        for old in ("/cdrom/.disk/backotter.json", "/sys/block/", "/sys/firmware/efi"):
            self.assertIn(old, restore)
            restore = restore.replace(old, f"{root}{old}")
        self.assertIn("HOLT_RUN=/run/bko-holt\n", restore)
        restore = restore.replace("HOLT_RUN=/run/bko-holt\n", f"HOLT_RUN={t}/holt-run\n", 1)
        self.assertIn("RUNDIR=/run/backotter ", restore)
        restore = restore.replace("RUNDIR=/run/backotter ", f"RUNDIR={t}/rundir ", 1)
        exe(here / "bs1-restore", restore)

        common = (BS1 / "bs1-common").read_text()
        euid = re.search(r"^\[\[ \$EUID -eq 0 \]\].*\n", common, re.M)
        self.assertTrue(euid, "bs1-common's root check moved")
        common = common.replace(euid.group(0), "")
        self.assertIn("export LC_ALL=C PATH=", common)
        common = common.replace("export LC_ALL=C PATH=", f"export LC_ALL=C PATH={fake}:", 1)
        # The disks by serial and by label, and the layout's UEFI and keys,
        # as the fakes have them.
        common += """
internal_disk() { echo nvme0n1; }
backup_disk() { echo sda; }
disk_of() { case $1 in /dev/sdb*) echo sdb ;; /dev/sda*) echo sda ;; *) echo nvme0n1 ;; esac; }
layout_is_uefi() { return 1; }
layout_keys() { [ ! -f "$T/layout-keys" ] || cat "$T/layout-keys"; }
"""
        (here / "bs1-common").write_text(common)

        run = here / "runs" / RUN
        layout = '{"generated": "2026-12-14T10:00:00Z", "disks": []}\n'
        (run / "layout.json").write_text(layout)
        (run / "PHASE1_OK").write_text(hashlib.sha256(layout.encode()).hexdigest() + "\n")
        (run / "repo-password").write_text("pw\n")
        (run / "repo").mkdir()

        (t / "serial").write_text(SERIAL + "\n")
        (t / "plan.txt").write_text(PLAN_TXT)
        self.set_plan(plan_doc())
        (t / "json.rc").write_text("0\n")
        (t / "commit.out").write_text(COMMIT_OUT)
        (t / "commit.rc").write_text("0\n")
        (t / "load.log.add").write_text(LOAD_LOG)
        (t / "calls").write_text("")
        self.here, self.run_dir = here, run

    def set_plan(self, doc):
        (self.t / "plan.json").write_text(json.dumps(doc) + "\n")

    def restore(self, *opts):
        r = subprocess.run([BASH, str(self.here / "bs1-restore"), "--erase-serial", SERIAL, *opts, RUN],
                           capture_output=True, text=True, timeout=60,
                           env={"PATH": os.environ["PATH"], "T": str(self.t), "HOME": str(self.t)})
        self.calls = (self.t / "calls").read_text().splitlines()
        attempts = sorted((self.run_dir / "restores").iterdir())
        self.assertEqual(len(attempts), 1, attempts)
        self.attempt = attempts[0]
        self.log = (self.attempt / "restore.log").read_text()
        return r

    def called(self, prog):
        return [c for c in self.calls if c.split(" ", 1)[0] == prog]

    def committed(self):
        return [c for c in self.called("bko-holt") if "--commit" in c.split()]

    def assert_script_wiped_nothing(self):
        for prog in ("wipefs", "blockdev", "vgchange", "pvs", "mdadm", "zpool"):
            self.assertEqual(self.called(prog), [], f"{prog} ran under --load-wipes")

    def assert_refused_unwiped(self, r, text):
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(text, self.log)
        self.assertIn("nothing has been erased", self.log)
        self.assertEqual(self.committed(), [], "load committed after a refusal")
        self.assertIn("the internal disk has not been wiped", self.log)
        self.assert_script_wiped_nothing()

    # --- a kept LUKS2 header, and the drive's key ---

    def kept_header(self, rc):
        layout = '{"generated": "2026-12-14T10:00:00Z", "disks": [], "storage": {"luks_headers": [{"device": "nvme0n1p3", "file": "h.img"}]}}\n'
        (self.run_dir / "layout.json").write_text(layout)
        (self.run_dir / "PHASE1_OK").write_text(hashlib.sha256(layout.encode()).hexdigest() + "\n")
        (self.run_dir / "h.img").write_text("LUKS")
        (self.here / "keys/disk-passphrase").write_text("pw")
        exe(self.t / "fake/cryptsetup", LOGGED + f"exit {rc}\n")

    def test_a_kept_header_the_drives_key_doesnt_open(self):
        for opts in ((), ("--load-wipes",)):
            with self.subTest(opts=opts):
                shutil.rmtree(self.run_dir / "restores", ignore_errors=True)
                self.kept_header(2)
                r = self.restore(*opts)
                self.assertEqual(r.returncode, 1, self.log[-3000:])
                self.assertIn("doesn't open the kept LUKS2 header h.img", self.log)
                self.assertIn("nothing has been erased", self.log)
                self.assertEqual(self.committed(), [])
                self.assert_script_wiped_nothing()
                tried = self.called("cryptsetup")
                self.assertTrue(tried and all("--test-passphrase" in c and c.endswith("/h.img") for c in tried), tried)

    def test_a_kept_header_that_opens_or_cant_be_tried(self):
        for rc, says in ((0, "the drive's key opens the kept LUKS2 header h.img"), (1, "couldn't be tried with the drive's key (cryptsetup exit 1)")):
            with self.subTest(rc=rc):
                shutil.rmtree(self.run_dir / "restores", ignore_errors=True)
                self.kept_header(rc)
                r = self.restore("--load-wipes")
                self.assertEqual(r.returncode, 0, self.log[-3000:])
                self.assertIn(says, self.log)

    # --- the restore itself ---

    def test_load_wipes_leaves_release_and_wipe_to_load(self):
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("RESULT: PASS", self.log)
        self.assert_script_wiped_nothing()
        commits = self.committed()
        self.assertTrue(any("--through restore --commit" in c and "--erase /dev/nvme0n1" in c
                            and "--only-disk nvme0n1" in c for c in commits), commits)
        self.assertTrue(any(c.endswith(" --json") for c in self.called("bko-holt")), "no --json plan")
        self.assertTrue((self.attempt / "load-wipes").read_text().strip())
        self.assertEqual(json.loads((self.attempt / "plan.json").read_text())["format"], "bko-holt-plan")
        self.assertIn("the script's release and wipe skipped: bko-holt load --erase does them", self.log)
        self.assertIn("the partition stage wipes /dev/nvme0n1", self.log)
        self.assertTrue((self.attempt / "RESTORED").exists())
        # The serial was read again at the wipe step, right before the commit.
        self.assertIn("lsblk -dno SERIAL /dev/nvme0n1", self.calls)
        serial_at = max(i for i, c in enumerate(self.calls) if c == "lsblk -dno SERIAL /dev/nvme0n1")
        commit_at = min(i for i, c in enumerate(self.calls) if "--through restore --commit" in c)
        self.assertLess(serial_at, commit_at)

    def test_missing_snapshots_fail_the_run_once_it_can_boot(self):
        """Load's exit 7: a btrfs snapshot is missing, the live system is
        there.  The boot loader is set up, what the snapshot leaves out isn't
        a difference of the live system, and the run fails with the name."""
        (self.t / "lacks").write_text(json.dumps({"snapshots_missing": [
            {"path": "/x", "at": "/.snapshots/7/snapshot", "gone": ["/.snapshots/7/info.xml"], "text": "the btrfs snapshot @/.snapshots/7/snapshot"}]}))
        (self.t / "commit.rc").write_text("7\n")
        gone = ('-    ".snapshots/7/snapshot"\n-    ".snapshots/7/snapshot/etc"\n-    ".snapshots/7/snapshot/etc/a"\n'
                '-    ".snapshots/7/info.xml"\n')
        (self.t / "diff").write_text(gone + "Files   : 9 =, 0 +, 2 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 2 -, 0 M, 0 U\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertIn("the system is restored, but not all its btrfs snapshots are: "
                      "the btrfs snapshot @/.snapshots/7/snapshot", self.log)
        self.assertIn("differences: 0 ", self.log)
        self.assertTrue(any("--through close --commit" in c for c in self.committed()), self.committed())

    def test_a_snapshot_that_the_backup_hasnt_got_fails_nothing(self):
        (self.t / "lacks").write_text(json.dumps({"snapshots_missing": [
            {"path": "@old", "state": "not-in-backup", "at": "/old", "gone": ["/info.xml"], "text": "@old: the backup hasn't got it"}]}))
        (self.t / "diff").write_text('-    "info.xml"\nFiles   : 9 =, 0 +, 1 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 0 -, 0 M, 0 U\n')
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("differences: 0 ", self.log)

    def late(self, mode):
        """A snapshot that load makes after boot; its file a is as in the backup with the mode 420."""
        late = json.dumps({"snapshots_missing": [
            {"path": "@old", "state": "not-made-yet", "at": "/old", "gone": [], "text": "@old: not made yet"}]})
        (self.t / "lacks").write_text(late)
        (self.t / "late-mode").write_text(str(mode))
        exe(self.t / "fake" / "mount", LOGGED + 'case "$*" in *subvolid=5*) for top; do :; done; mkdir -p "$top/@old" ;; esac\nexit 0\n')
        # (Load has made it by the time its status is asked for again.)
        holt = self.here / "bin" / "bko-holt"
        exe(holt, holt.read_text().replace("printf '# ---- boot ----", "echo '{}' >\"$T/lacks\"; printf '# ---- boot ----"))

    def test_snapshots_that_load_makes_after_boot_fail_nothing(self):
        self.late(420)
        (self.t / "diff").write_text('-    "old/a"\nFiles   : 9 =, 0 +, 1 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 0 -, 0 M, 0 U\n')
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("differences: 0 ", self.log)
        self.assertIn("Of 1 btrfs snapshot(s) that load makes after boot, 1 were compared", self.log)
        self.assertIn("the same as in the backup: @old (2 entries)", self.log)
        self.assertLess(self.log.index("the same as in the backup: @old"), self.log.index("# ---- close ----"))

    def test_a_late_snapshot_that_differs_fails_the_run(self):
        self.late(384)
        (self.t / "diff").write_text('-    "old/a"\nFiles   : 9 =, 0 +, 1 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 0 -, 0 M, 0 U\n')
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertIn("DIFFERS from the backup: @old: 1 of 2 entries", self.log)
        self.assertIn("its btrfs snapshots aren't as in the backup", self.log)
        self.assertIn("/old/a: mode 0o644, restored 0o600", (self.attempt / "late" / "differences.txt").read_text())

    def test_missing_snapshots_that_status_cant_name(self):
        """The boot loader is set up all the same: what the diff has may be theirs."""
        (self.t / "commit.rc").write_text("7\n")
        (self.t / "diff").write_text('-    "old/a"\nFiles   : 9 =, 0 +, 1 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 0 -, 0 M, 0 U\n')
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertTrue(any("--through close --commit" in c for c in self.committed()), self.committed())
        self.assertIn("the system is restored, but not all its btrfs snapshots are", self.log)

    def test_missing_snapshots_and_a_difference_of_the_live_system(self):
        (self.t / "lacks").write_text(json.dumps({"snapshots_missing": [{"path": "/x", "at": "/old", "gone": [], "text": "old"}]}))
        (self.t / "commit.rc").write_text("7\n")
        (self.t / "diff").write_text('-    "old/a"\n-    "older"\nFiles   : 9 =, 0 +, 2 -, 0 M, 0 U\nDirs    : 9 =, 0 +, 0 -, 0 M, 0 U\n')
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertIn("differences: 1 ", self.log)
        self.assertFalse(any("--through close --commit" in c for c in self.committed()))

    def test_json_plan_reads_private_copies_of_the_key_files(self):
        """Rehearsal 2026-12-14 (alpine324-uefi): load --json refused the
        run's repo-password, in a directory of mode 755 (key_file_unsafe).
        The --json plan reads copies, 600 in a 700 directory, gone after it;
        the text plan and the commit keep the drive's own files."""
        os.chmod(self.run_dir, 0o755)
        pp = self.here / "keys" / "disk-passphrase"
        pp.write_text("secret\n")
        (self.t / "layout-keys").write_text(f"luks-root={pp}\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        got = (self.t / "json-keys").read_text().splitlines()
        self.assertEqual(len(got), 2, got)
        pw = got[0].split()
        self.assertEqual(pw[0], "password")
        self.assertEqual(pw[2:], ["drwx------", "-rw-------", "pw"], got[0])
        self.assertNotEqual(pw[1], str(self.run_dir / "repo-password"))
        key = got[1].split()
        self.assertEqual(key[:2], ["key", "luks-root"])
        self.assertEqual(key[3:], ["drwx------", "-rw-------", "secret"], got[1])
        self.assertEqual(os.path.dirname(pw[1]), os.path.dirname(key[2]))
        self.assertFalse(os.path.exists(os.path.dirname(pw[1])), "the private copies were left behind")
        others = [c for c in self.called("bko-holt") if "--password-file" in c and " --json" not in c]
        self.assertTrue(others)
        for c in others:
            self.assertIn(f"--password-file {self.run_dir / 'repo-password'}", c)
            self.assertIn(f"--key-file luks-root={pp}", c)

    def test_json_plan_copies_go_even_when_it_fails(self):
        (self.t / "json.rc").write_text("4\n")
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "load's --json plan failed (exit 4")
        self.assertEqual([p.name for p in (self.t / "rundir").iterdir() if p.name.startswith("load-keys.")], [])

    def test_json_plan_copies_go_when_the_run_is_stopped(self):
        """TERM while the --json plan runs: finish (the EXIT trap) removes the
        private copies of the key files, which the plan's own removal after it
        never reaches."""
        (self.t / "json-kill").write_text("")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(": interrupted", self.log)
        self.assertIn("the internal disk has not been wiped", self.log)
        self.assertEqual(self.committed(), [], "load committed after an interrupt")
        got = (self.t / "json-keys").read_text().splitlines()
        self.assertTrue(got, "the --json plan read no key files")
        priv = os.path.dirname(got[0].split()[1])
        self.assertTrue(priv.startswith(str(self.t / "rundir" / "load-keys.")), priv)
        self.assertFalse(os.path.exists(priv), "the private copies were left behind")
        self.assertEqual([p.name for p in (self.t / "rundir").iterdir() if p.name.startswith("load-keys.")], [])

    def test_without_load_wipes_the_script_wipes(self):
        r = self.restore()
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        wipes = self.called("wipefs")
        self.assertIn("wipefs --all /dev/nvme0n1p1", wipes)
        self.assertIn("wipefs --all /dev/nvme0n1", wipes)
        self.assertIn("blockdev --rereadpt /dev/nvme0n1", self.called("blockdev"))
        self.assertFalse((self.attempt / "load-wipes").exists())
        self.assertFalse((self.attempt / "plan.json").exists())
        self.assertFalse(any(c.endswith(" --json") for c in self.called("bko-holt") if "--only status" not in c))

    # --- refusals before anything is erased ---

    def test_partition_stage_would_not_run(self):
        self.set_plan(plan_doc(will_erase=False))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "the partition stage would not run")

    def test_older_holt_without_will_erase(self):
        self.set_plan(plan_doc(will_erase=None))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "no will_erase")

    def test_plan_maps_nothing_to_the_internal_disk(self):
        self.set_plan(plan_doc(node="nvme1n1"))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "the plan maps no disk to /dev/nvme0n1")

    def test_json_plan_fails(self):
        (self.t / "json.rc").write_text("4\n")
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "load's --json plan failed (exit 4")

    def test_json_plan_not_a_plan(self):
        (self.t / "plan.json").write_text("garbage\n")
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "gave no plan document")

    # --- the same boot's restore redone: the --json plan refuses the remake ---

    def remake_plan(self, *extra):
        doc = plan_doc(will_erase=False)
        doc.update(ok=False, exit=4, problems=[
            {"code": "remake_after_restore", "disk": "nvme0n1", "target": "nvme0n1", "stage": s,
             "text": f"nvme0n1 -> /dev/nvme0n1: {s} would make what it makes anew there, over the copy this "
                     "session's restore began on it; to start again, run --only partition with --erase "
                     "/dev/nvme0n1, which wipes it first"} for s in ("assemble", "format")] + list(extra))
        self.set_plan(doc)
        (self.t / "json.rc").write_text("4\n")

    def test_redo_after_a_finished_load(self):
        """A restore from earlier in this boot (the disk written, a later
        step failed): the text plan passes, the --json plan has only
        remake_after_restore against it.  load --only partition is planned
        (plan-erase.txt) and run after the wipe step, then the rest."""
        self.remake_plan()
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("RESULT: PASS", self.log)
        self.assert_script_wiped_nothing()
        holt = [c for c in self.called("bko-holt") if " load " in f" {c} "]
        json_at = next(i for i, c in enumerate(holt) if c.endswith(" --json"))
        erase_at = next(i for i, c in enumerate(holt) if c.endswith(" --only partition"))
        part_at = next(i for i, c in enumerate(holt) if c.endswith(" --only partition --commit"))
        restore_at = next(i for i, c in enumerate(holt) if c.endswith(" --through restore --commit"))
        self.assertLess(json_at, erase_at)
        self.assertLess(erase_at, part_at)
        self.assertLess(part_at, restore_at)
        self.assertTrue((self.attempt / "plan-erase.txt").exists())
        self.assertIn("load won't make it anew without wiping it", self.log)
        self.assertIn("load --only partition wipes /dev/nvme0n1", self.log)
        self.assertNotIn("the partition stage wipes /dev/nvme0n1 (the plan", self.log)
        # The serial and the mounts were read again before the first commit.
        serial_at = max(i for i, c in enumerate(self.calls) if c == "lsblk -dno SERIAL /dev/nvme0n1")
        commit_at = min(i for i, c in enumerate(self.calls) if "--only partition --commit" in c)
        self.assertLess(serial_at, commit_at)
        self.assertEqual([p.name for p in (self.t / "rundir").iterdir() if p.name.startswith("load-keys.")], [])

    def test_redo_plan_only(self):
        self.remake_plan()
        r = self.restore("--plan-only", "--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-2000:])
        self.assertIn("a restore without --plan-only erases it first", self.log)
        self.assertTrue((self.attempt / "plan-erase.txt").exists())
        self.assertEqual(self.committed(), [])
        self.assert_script_wiped_nothing()

    def test_remake_and_another_problem_still_refused(self):
        for other in ({"code": "key_file_unsafe", "text": "its directory is 755", "name": "pw"},
                      {"code": "remake_after_restore", "text": "nvme0n1 -> /dev/sdb: format would ...",
                       "disk": "nvme0n1", "target": "sdb", "stage": "format"}):
            with self.subTest(code=other["code"]):
                shutil.rmtree(self.run_dir / "restores", True)
                (self.t / "calls").write_text("")
                self.remake_plan(other)
                r = self.restore("--load-wipes")
                self.assert_refused_unwiped(r, "load's --json plan failed (exit 4")
                self.assertFalse((self.attempt / "plan-erase.txt").exists())
                self.assertFalse(any(c.endswith(" --only partition") for c in self.called("bko-holt")))

    def test_remake_alone_with_another_exit_still_refused(self):
        self.remake_plan()
        (self.t / "json.rc").write_text("1\n")
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "load's --json plan failed (exit 1")
        self.assertFalse((self.attempt / "plan-erase.txt").exists())

    def test_text_plan_without_partition_commands(self):
        (self.t / "plan.txt").write_text(PLAN_TXT.replace(
            "wipefs --all /dev/nvme0n1\nsfdisk /dev/nvme0n1 <<'EOF'\nlabel: gpt\nEOF\n", "# (nothing to do)\n"))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "the plan has no partition stage to run")

    def test_serial_changed_before_commit(self):
        (self.t / "serial").write_text("OTHER\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1)
        self.assertIn("nvme0n1's serial changed", self.log)
        self.assertEqual(self.committed(), [])
        self.assert_script_wiped_nothing()

    def test_mounted_at_the_wipe_step(self):
        (self.t / "mounts-later").write_text("\n/mnt/x\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1)
        self.assertIn("something on nvme0n1 is mounted: ", self.log)
        self.assertEqual(self.committed(), [])
        self.assert_script_wiped_nothing()

    def test_mounted_at_preflight_still_refused(self):
        (self.t / "mp-count").write_text("1\n")
        (self.t / "mounts-later").write_text("/mnt/x\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1)
        self.assertIn("something on nvme0n1 is mounted", self.log)
        self.assertEqual(self.committed(), [])
        self.assertFalse(any(c.endswith(" --json") for c in self.called("bko-holt")))

    def test_plan_touching_the_drive_still_refused(self):
        (self.t / "plan.txt").write_text(PLAN_TXT.replace("mkfs.ext4 /dev/nvme0n1p2", "mkfs.ext4 /dev/sda1"))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "the plan touches /dev/sda")

    def test_plan_touching_the_stick_still_refused(self):
        (self.t / "plan.txt").write_text(PLAN_TXT.replace(
            "#   nvme0n1 (512 GB, SER1) -> /dev/nvme0n1", "#   nvme0n1 (512 GB, SER1) -> /dev/sdb"))
        r = self.restore("--load-wipes")
        self.assert_refused_unwiped(r, "the plan touches /dev/sdb")

    # --- after the commit ---

    def test_load_skipping_a_stage_fails(self):
        for marker in ("# ---- partition: done already", "# ---- format: done already",
                       "# ---- restore: done already", "# ---- partition: nothing to do already"):
            with self.subTest(marker=marker):
                shutil.rmtree(self.run_dir / "restores", True)
                (self.t / "calls").write_text("")
                stage = marker.split()[2].rstrip(":")
                (self.t / "commit.out").write_text(re.sub(rf"^# ---- {stage} ----$", marker, COMMIT_OUT, flags=re.M))
                shutil.rmtree(self.t / "holt-run", True)
                (self.t / "load.log.add").write_text(
                    re.sub(r"^==== stage partition\n.*?^==== stage partition done\n", "", LOAD_LOG, flags=re.M | re.S)
                    if stage == "partition" else LOAD_LOG)
                r = self.restore("--load-wipes")
                self.assertEqual(r.returncode, 1, self.log[-2000:])
                self.assertIn("bko-holt load skipped what it had to redo: " + marker, self.log)
                self.assertFalse((self.attempt / "RESTORED").exists())
                if stage == "partition":
                    # Load skipped its partition stage: it never zeroed the disk,
                    # but the stages after it wrote.
                    self.assertIn("the internal disk may have been wiped: bko-holt load --erase got to its "
                                  "restore stage without zeroing /dev/nvme0n1", self.log)
                else:
                    self.assertIn("the internal disk has been wiped", self.log)
                self.assertFalse(any("--through close --commit" in c for c in self.calls))

    # --- the result's "wiped", from load's own log ---

    def commit_fails(self, load_log, pre=None):
        if pre is not None:
            (self.t / "holt-run/log").mkdir(parents=True)
            (self.t / "holt-run/log/load.log").write_text(pre)
        (self.t / "load.log.add").write_text(load_log)
        (self.t / "commit.rc").write_text("1\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 1, self.log[-2000:])
        self.assertIn('RESULT: FAIL during "repartitioning, reformatting and restoring"', self.log)
        self.assertFalse((self.attempt / "RESTORED").exists())

    def test_load_fails_before_its_partition_stage(self):
        # A plan problem only the commit run finds: nothing written.
        self.commit_fails('==== bko-holt load 0.3.0-test ["bko-holt", "load"]\n')
        self.assertIn("the internal disk has not been wiped", self.log)
        self.assertNotIn("has been wiped", self.log)

    def test_load_fails_without_a_log(self):
        self.commit_fails("")
        self.assertIn("the internal disk has not been wiped", self.log)

    def test_load_fails_at_its_release_or_wipefs(self):
        # wipefs's exclusive open hit EBUSY: the installed system is likely
        # intact, but a release step may have run.
        log = LOAD_LOG.split("/dev/nvme0n1: 8 bytes")[0] + "FAILED: wipefs exited 1: Device or resource busy\n"
        self.commit_fails(log)
        self.assertIn("the internal disk may have been wiped: bko-holt load --erase got to its partition stage "
                      "without zeroing /dev/nvme0n1 (bko-holt-log/load.log)", self.log)
        self.assertNotIn("has been wiped", self.log)
        self.assertNotIn("has not been wiped", self.log)

    def test_load_fails_after_zeroing(self):
        log = LOAD_LOG.split("==== stage format\n")[0] + "==== stage format\nmkfs.ext4 /dev/nvme0n1p2\nFAILED: mkfs.ext4 exited 1\n"
        self.commit_fails(log)
        self.assertIn("the internal disk has been wiped", self.log)

    def test_an_earlier_commits_log_lines_dont_count(self):
        # The log is appended to: a previous load's zeroing isn't this one's.
        self.commit_fails('==== bko-holt load 0.3.0-test ["bko-holt", "load"]\n', pre=LOAD_LOG)
        self.assertIn("the internal disk has not been wiped", self.log)

    def test_assemble_nothing_to_do_is_fine(self):
        self.assertIn("# ---- assemble: nothing to do already", COMMIT_OUT)
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-2000:])

    def test_plan_lines_dont_count_as_skips(self):
        # The plan in the log before the commit has stage heads too; only the
        # commit's output counts.
        (self.t / "plan.txt").write_text(PLAN_TXT + "# ---- format: done already\n")
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-2000:])

    # --- plan only ---

    def test_plan_only_with_load_wipes(self):
        r = self.restore("--plan-only", "--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-2000:])
        self.assertTrue(self.attempt.name.endswith("-plan"))
        self.assertTrue((self.attempt / "load-wipes").exists())
        self.assertTrue((self.attempt / "plan.json").exists())
        self.assertIn("the partition stage wipes /dev/nvme0n1", self.log)
        self.assertEqual(self.committed(), [])
        self.assert_script_wiped_nothing()

    def test_plan_only_with_load_wipes_refuses_too(self):
        self.set_plan(plan_doc(will_erase=False))
        r = self.restore("--plan-only", "--load-wipes")
        self.assert_refused_unwiped(r, "the partition stage would not run")

    # --- the binaries, in every mode ---

    def binaries_logged(self):
        holt, rustic = self.here / "bin" / HOLT, self.here / "bin" / RUSTIC
        lines = self.log.splitlines()
        at = next(i for i, l in enumerate(lines) if l.endswith(f"$ {holt} --version"))
        rest = "\n".join(lines[at:])
        self.assertIn(f"$ {rustic} --version", rest)
        self.assertIn("rustic-bko 0.11.4+backotter.5", rest)
        self.assertIn(f"$ sha256sum {holt} {rustic}", rest)
        for p in (holt, rustic):
            self.assertIn(f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p}", rest)
        # Right after bko-holt's version, before the plan.
        self.assertLess(rest.index(f"$ sha256sum {holt} {rustic}"), rest.index("==== reading the whole backup again"))

    def test_binaries_logged_plan_only(self):
        r = self.restore("--plan-only")
        self.assertEqual(r.returncode, 0, self.log[-2000:])
        self.binaries_logged()

    def test_binaries_logged_restore(self):
        r = self.restore()
        self.assertEqual(r.returncode, 0, self.log[-2000:])
        self.binaries_logged()

    def test_binaries_logged_load_wipes(self):
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-2000:])
        self.binaries_logged()


@unittest.skipUnless(BASH, "needs bash")
class Static(unittest.TestCase):

    def test_freebsd_refuses_load_wipes(self):
        m = re.search(r"^if \[\[ \$LOAD_WIPES == yes && -n \$FREEBSD \]\]; then\n.*?^fi\n", RESTORE_TEXT, re.M | re.S)
        self.assertTrue(m, "no FreeBSD refusal of --load-wipes")
        for freebsd, want in (("1", 2), ("", 0)):
            r = subprocess.run([BASH, "-c", f"LOAD_WIPES=yes FREEBSD={freebsd}\n{m.group(0)}exit 0"],
                               capture_output=True, text=True, timeout=10)
            self.assertEqual(r.returncode, want, r.stderr)
        # Before anything is written: ahead of the attempt directory.
        self.assertLess(m.start(), RESTORE_TEXT.index('ATTEMPT=$RUN/restores/'))

    def test_option_parsed_and_passed_to_detach(self):
        self.assertIn('--load-wipes) LOAD_WIPES=yes; ARGS+=("$1"); shift ;;', RESTORE_TEXT)
        self.assertIn("[--load-wipes] RUN", RESTORE_TEXT)

    def test_freebsd_logs_binaries_with_sha256_r(self):
        self.assertIn('run sha256 -r "$BIN/bko-holt" "$BIN/rustic-bko"', RESTORE_TEXT)

    def test_bs1_qemu_passes_it_through(self):
        self.assertIn('ap.add_argument("--load-wipes", action="store_true"', QEMU_TEXT)
        self.assertRegex(QEMU_TEXT, r'restore_opts = .*\(" --load-wipes" if a\.load_wipes else ""\)')


if __name__ == "__main__":
    unittest.main()
