"""backshot1's DRIVE, the shell the dispatcher sends ahead of every step to
find the backup drive on the machine, or mount it: at /mnt/bs1-backup, or at
/run/bs1-backup where that can't be made.  openSUSE Aeon's /mnt is on its
read-only root, and every step stopped at "mkdir: cannot create directory
'/mnt/bs1-backup': Read-only file system" (2026-11-23).  No root, no drive:
the text runs under sh with only fakes on its PATH (findmnt, mkdir,
modprobe, mount, udevadm, sleep), which make, mount and wait for nothing."""

import os
import re
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")
LABEL = "bs1testdrive"

FAKES = {
    "findmnt": '#!/bin/sh\necho "findmnt $*" >>"$FAKE_LOG"\n[ -z "$FAKE_MOUNTED" ] || echo "$FAKE_MOUNTED"\n',
    # Makes nothing; refuses what is under one of FAKE_RO's directories.
    "mkdir": """#!/bin/sh
for a; do
    [ "$a" = -p ] && continue
    for ro in $FAKE_RO; do
        case $a in "$ro"/*) echo "mkdir: cannot create directory '$a': Read-only file system" >&2; exit 1 ;; esac
    done
    echo "mkdir $a" >>"$FAKE_LOG"
done
""",
    "modprobe": '#!/bin/sh\necho "modprobe $*" >>"$FAKE_LOG"\n',
    # FAKE_MOUNT_FAILS: that many mounts fail (32, "can't find LABEL=") first,
    # counted in FAKE_LOG.n; then FAKE_MOUNT_RC.
    "mount": """#!/bin/sh
echo "mount $*" >>"$FAKE_LOG"
if [ -n "$FAKE_MOUNT_FAILS" ]; then
    n=0
    [ ! -e "$FAKE_LOG.n" ] || read -r n <"$FAKE_LOG.n"
    echo $((n + 1)) >"$FAKE_LOG.n"
    [ "$n" -ge "$FAKE_MOUNT_FAILS" ] || { echo "mount: /mnt/bs1-backup: can't find LABEL=x." >&2; exit 32; }
fi
[ "${FAKE_MOUNT_RC:-0}" = 0 ] || echo "mount: failed $*" >&2
exit "${FAKE_MOUNT_RC:-0}"
""",
    "udevadm": '#!/bin/sh\necho "udevadm $*" >>"$FAKE_LOG"\n',
    "sleep": '#!/bin/sh\necho "sleep $*" >>"$FAKE_LOG"\n',
}


def drive_text(fstype="xfs"):
    """DRIVE's value, as backshot1 would send it for LABEL, a drive of FSTYPE."""
    m = re.search(r"^DRIVE=.*$", (BS1 / "backshot1").read_text(), re.M)
    assert m, "no DRIVE= in backshot1"
    out = subprocess.run([BASH, "-c", f'BACKUP_LABEL={LABEL} BACKUP_FSTYPE={fstype}\n{m.group(0)}\nprintf %s "$DRIVE"'],
                         capture_output=True, text=True, timeout=10)
    assert out.returncode == 0, out.stderr
    return out.stdout


@unittest.skipUnless(BASH, "needs bash")
class Drive(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-drive-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        # Only the fakes, head and grep: no real mkdir or mount can be reached.
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for name, text in FAKES.items():
            p = self.bin / name
            p.write_text(text)
            os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR)
        for tool in ("head", "grep"):
            os.symlink(shutil.which(tool), self.bin / tool)
        self.log = self.t / "log"
        self.log.write_text("")

    def drive(self, text=None, **env):
        """Runs DRIVE, then prints d: (exit status, stdout, stderr, the fakes' calls)."""
        text = drive_text() if text is None else text
        out = subprocess.run(["/bin/sh", "-c", text + '; echo "d=$d"'], capture_output=True, text=True, timeout=10,
                             env={"PATH": str(self.bin), "FAKE_LOG": str(self.log), **env})
        return out.returncode, out.stdout, out.stderr, self.log.read_text().splitlines()

    def test_mounts_at_mnt(self):
        rc, out, err, calls = self.drive()
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        self.assertEqual(calls[1:], ["mkdir /mnt/bs1-backup", "modprobe -q xfs", f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup"])
        self.assertEqual(calls[0], f"findmnt -nro TARGET -S LABEL={LABEL}")

    def test_an_ext4_drive(self):
        """BACKUP_FSTYPE=ext4, the rescue sticks' partition 4: its module, and
        mounted as that by name."""
        rc, out, err, calls = self.drive(drive_text("ext4"))
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        self.assertEqual(calls[1:], ["mkdir /mnt/bs1-backup", "modprobe -q ext4", f"mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"])

    def test_read_only_mnt_falls_back_to_run(self):
        """Aeon, MicroOS: /mnt can't take a directory, /run can; the first
        mkdir's complaint isn't shown."""
        rc, out, err, calls = self.drive(FAKE_RO="/mnt")
        self.assertEqual((rc, out, err), (0, "d=/run/bs1-backup\n", ""))
        self.assertEqual(calls[1:], ["mkdir /run/bs1-backup", "modprobe -q xfs", f"mount -t xfs LABEL={LABEL} /run/bs1-backup"])

    def test_neither_can_be_made(self):
        """Stops, saying why, before any mount."""
        rc, out, err, calls = self.drive(FAKE_RO="/mnt /run")
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("/run/bs1-backup", err)
        self.assertNotIn("/mnt/bs1-backup", err)
        self.assertEqual(len(calls), 1, calls)

    def test_mounted_already(self):
        """Wherever something has it (udisks, an earlier step): nothing made, nothing mounted."""
        for at in ("/run/media/user/" + LABEL, "/run/bs1-backup", "/var/mnt/bs1-backup"):
            self.log.write_text("")
            rc, out, err, calls = self.drive(FAKE_MOUNTED=at, FAKE_RO="/mnt /run")
            self.assertEqual((rc, out, err), (0, f"d={at}\n", ""))
            self.assertEqual(len(calls), 1, calls)

    KEY = ("/run/systemd/cryptsetup/keydev-luks-7e8ea3a8-a9bd-4082-a483-d59e7cfbb366", "/run/systemd/cryptsetup/keydev-home")

    def test_a_key_mount_is_not_the_drives(self):
        """systemd-cryptsetup's read-only mount of the drive, left after the
        boot (g3, CentOS, 2026-12-14): another mount is taken, in any order."""
        at = "/run/media/user/" + LABEL
        for mounts in ((self.KEY[0], at), (at, self.KEY[0]), (*self.KEY, at), ("/run/cryptsetup-keydev-home", at)):
            self.log.write_text("")
            rc, out, err, calls = self.drive(FAKE_MOUNTED="\n".join(mounts))
            self.assertEqual((rc, out, err), (0, f"d={at}\n", ""))
            self.assertEqual(len(calls), 1, calls)

    def test_only_key_mounts(self):
        """The drive's own mount is made, after one remount read-write: the
        kernel refuses a read-write mount of a file system mounted read-only."""
        for mounts in (self.KEY[:1], self.KEY):
            self.log.write_text("")
            rc, out, err, calls = self.drive(FAKE_MOUNTED="\n".join(mounts))
            self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
            self.assertEqual(calls[1:], ["mkdir /mnt/bs1-backup", f"mount -o remount,rw {self.KEY[0]}", "modprobe -q xfs",
                                         f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup"])

    def test_key_mounts_gone_meanwhile(self):
        """A remount that fails (its umount service was quicker) tries the
        next; the mount is tried all the same, and its status counts."""
        rc, out, _, calls = self.drive(FAKE_MOUNTED="\n".join(self.KEY), FAKE_MOUNT_RC="32")
        self.assertEqual((rc, out), (1, ""))
        self.assertEqual(calls[2:6], [f"mount -o remount,rw {k}" for k in self.KEY] + ["modprobe -q xfs", f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup"])
        self.assertEqual(calls[-1], f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup")

    def test_reboot_other_lets_go_of_every_mount(self):
        """A key mount listed first must not keep the drive's own mounted: by
        bs1-release, as restart (test_bs1_release.py has its mounts), and
        before the reboot."""
        src = (BS1 / "backshot1").read_text()
        arm = src[src.index("\nreboot-other)\n"):]
        arm = arm[:arm.index("\n    ;;\n")]
        self.assertRegex(arm, r"(?m)^    reboot_host '.*--reboot-other")
        self.assertNotIn("umount", arm)
        fn = src[src.index("\nreboot_host() {"):]
        fn = fn[:fn.index("\n}\n")]
        # A drive not let go stops it before the reboot: unrestarted dies
        # (after kylin_other's UNARM, if any; SteamOS passes none).
        self.assertLess(fn.index('<"$here/bs1-release" || unrestarted "${2:-}" '), fn.index('on_host "$1"'))
        un = src[src.index("\nunrestarted() {"):]
        un = un[:un.index("\n}\n")]
        self.assertEqual(un.splitlines()[2:], ['    [[ -z $1 ]] || "$1" "$2"', '    die "$2"'])

    def test_mount_fails(self):
        for ro, at in (("", "/mnt/bs1-backup"), ("/mnt", "/run/bs1-backup")):
            self.log.write_text("")
            rc, out, _, calls = self.drive(FAKE_RO=ro, FAKE_MOUNT_RC="32")
            self.assertEqual((rc, out), (1, ""))
            self.assertEqual(calls[-1], f"mount -t xfs LABEL={LABEL} {at}")

    def test_late_drive_is_waited_for(self):
        """x13, 2026-12-21: sshd answered before the USB drive came up (12.9 s
        into the boot), and hold's mount found no LABEL=.  Each failed mount
        waits for udev and 2 s, then tries again; none of those tries' words
        are shown."""
        rc, out, err, calls = self.drive(FAKE_MOUNT_FAILS="3")
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        mnt = f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup"
        self.assertEqual(calls[2:], ["modprobe -q xfs"] + [mnt, "udevadm settle -t 5", "sleep 2"] * 3 + [mnt])

    def test_late_drive_without_udevadm(self):
        """BusyBox systems (mdev): no udevadm, still waited for, nothing said."""
        os.unlink(self.bin / "udevadm")
        rc, out, err, calls = self.drive(FAKE_MOUNT_FAILS="2")
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        self.assertEqual(calls.count("sleep 2"), 2)
        self.assertNotIn("udevadm settle -t 5", calls)

    def test_drive_that_never_comes(self):
        """A minute at most (30 waits of 2 s or more), then the last mount's
        own complaint and what to look at."""
        rc, out, err, calls = self.drive(FAKE_MOUNT_RC="32")
        self.assertEqual((rc, out), (1, ""))
        self.assertEqual(calls.count(f"mount -t xfs LABEL={LABEL} /mnt/bs1-backup"), 32)
        self.assertEqual(calls.count("sleep 2"), 30)
        self.assertEqual(err.count("mount: failed"), 1, err)
        self.assertIn(f"no LABEL={LABEL} (xfs) to mount after a minute: is the drive plugged in", err)

    def test_a_late_drive_on_the_last_try(self):
        rc, out, err, calls = self.drive(FAKE_MOUNT_FAILS="31")
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        self.assertEqual(calls.count("sleep 2"), 30)

    def test_typed(self):
        """The Linux lane's drive is mounted by type, its conf's: BusyBox's
        mount (EasyOS) took the A100's hybrid-ISO drive for iso9660
        (2026-12-12)."""
        for fs in ("xfs", "ext4"):
            text = drive_text(fs)
            self.assertIn(f"modprobe -q {fs} 2>/dev/null; n=0; until mount -t {fs} LABEL={LABEL} $d 2>/dev/null;", text)
            self.assertIn(f"then mount -t {fs} LABEL={LABEL} $d && break;", text)
            self.assertNotRegex(text, r"mount LABEL=")

    def test_never_on_zimaos(self):
        """ZimaOS's services could read the drive's keys: refused before
        anything is looked for, mounted already or not; other systems go on."""
        rel = self.t / "os-release"
        text = drive_text("ext4")
        self.assertEqual(text.count("/etc/os-release"), 1)
        text = text.replace("/etc/os-release", str(rel))
        for zid in ("ID=zimaos\n", 'NAME="ZimaOS"\nID="zimaos"\nVERSION_ID=1.8.1\n'):
            rel.write_text(zid)
            for env in ({}, {"FAKE_MOUNTED": "/media/bs1-g3"}):
                rc, out, err, calls = self.drive(text, **env)
                self.assertEqual((rc, out, calls), (1, "", []))
                self.assertIn("this is ZimaOS, which must not mount the drive", err)
        for other in ("ID=debian\nID_LIKE=zimaos\n", "NAME=x\n"):
            rel.write_text(other)
            self.log.write_text("")
            rc, out, err, calls = self.drive(text)
            self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
            self.assertEqual(calls[-1], f"mount -t ext4 LABEL={LABEL} /mnt/bs1-backup")
        # The driver mounts the drive by DRIVE alone.
        src = (BS1 / "backshot1").read_text()
        self.assertEqual([l[:6] for l in src.splitlines() if "LABEL=$BACKUP_LABEL \\$d" in l], ["DRIVE="])

    def test_staged_check(self):
        """STAGED, after DRIVE before a staged script: a drive without
        backshot1/ is named, not sh's 127; stage itself goes without it."""
        src = (BS1 / "backshot1").read_text()
        m = re.search(r"^STAGED=.*$", src, re.M)
        out = subprocess.run([BASH, "-c", f'BACKUP_LABEL={LABEL}\n{m.group(0)}\nprintf %s "$STAGED"'],
                             capture_output=True, text=True, timeout=10)
        staged = out.stdout
        self.assertNotIn("'", staged)
        (self.t / "drv").mkdir()
        env = {"PATH": str(self.bin), "FAKE_LOG": str(self.log)}
        r = subprocess.run(["/bin/sh", "-c", f'd={self.t}/drv; {staged}; echo reached'], capture_output=True, text=True, timeout=10, env=env)
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"backshot1: LABEL={LABEL} is mounted at {self.t}/drv, but holds no backshot1/", r.stderr)
        (self.t / "drv/backshot1").mkdir()
        r = subprocess.run(["/bin/sh", "-c", f'd={self.t}/drv; {staged}; echo reached'], capture_output=True, text=True, timeout=10, env=env)
        self.assertEqual((r.returncode, r.stdout), (0, "reached\n"))
        for step in ('exec sh \\"\\$d/backshot1/bs1-adopt\\"', 'exec $HBASH \\"\\$d/backshot1/bs1-backup\\" --preflight',
                     'exec $HBASH \\"\\$d/backshot1/bs1-to-stick\\"', 'exec $HBASH \\"\\$d/backshot1/$script\\" $*'):
            self.assertIn("$DRIVE; $STAGED; " + step, src)
        self.assertNotIn("$STAGED; mkdir -p \\$d/backshot1", src)

    def test_inside_single_quotes(self):
        """run_on_drive sends it to the stick as sudo -n bash -c '...'."""
        text = drive_text()
        self.assertNotIn("'", text)
        rc, out, err, _ = self.drive(f"/bin/sh -c '{text}; echo \"inner=$d\"'", FAKE_RO="/mnt")
        self.assertEqual((rc, out, err), (0, "inner=/run/bs1-backup\nd=\n", ""))


# The FreeBSD lane (docs/design/freebsd-bs1.md): DRIVE for /dev/ufs/LABEL,
# fsck -p before the mount, an existing mount reused (mount -p).
BSD_FAKES = {
    "mount": """#!/bin/sh
if [ "$1" = -p ]; then [ -z "$FAKE_MOUNTED" ] || printf '%s\\t%s\\tufs\\trw\\t2\\t2\\n' "$FAKE_SRC" "$FAKE_MOUNTED"; exit 0; fi
echo "mount $*" >>"$FAKE_LOG"
exit "${FAKE_MOUNT_RC:-0}"
""",
    "fsck": '#!/bin/sh\necho "fsck $*" >>"$FAKE_LOG"\necho "** $4: FILE SYSTEM CLEAN; SKIPPING CHECKS"\nexit "${FAKE_FSCK_RC:-0}"\n',
    "mkdir": '#!/bin/sh\nfor a; do [ "$a" = -p ] || echo "mkdir $a" >>"$FAKE_LOG"; done\n',
}


def bsd_drive_text():
    """The FreeBSD lane's DRIVE, as backshot1 sends it for LABEL."""
    text = (BS1 / "backshot1").read_text()
    lane = re.search(r"^    lane=.*$", text, re.M)
    drive = re.search(r"^    DRIVE=.*$", text, re.M)
    assert lane and drive, "no FreeBSD lane= and DRIVE= in backshot1"
    out = subprocess.run([BASH, "-c", f'BACKUP_LABEL={LABEL}\n{lane.group(0)}\n{drive.group(0)}\nprintf %s "$DRIVE"'],
                         capture_output=True, text=True, timeout=10)
    assert out.returncode == 0, out.stderr
    return out.stdout


@unittest.skipUnless(BASH, "needs bash")
class BsdDrive(Drive):
    def setUp(self):
        super().setUp()
        for name, text in BSD_FAKES.items():
            p = self.bin / name
            p.write_text(text)
            os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR)

    def bsd(self, text=None, **env):
        return self.drive(bsd_drive_text() if text is None else text, **env)

    def test_mounts_at_mnt(self):
        """Checked by fsck -p first, then mounted as UFS; fsck's words on stderr."""
        rc, out, err, calls = self.bsd()
        self.assertEqual((rc, out), (0, "d=/mnt/bs1-backup\n"))
        self.assertIn("FILE SYSTEM CLEAN", err)
        self.assertEqual(calls, ["mkdir /mnt/bs1-backup", f"fsck -p -t ufs /dev/ufs/{LABEL}",
                                 f"mount -t ufs /dev/ufs/{LABEL} /mnt/bs1-backup"])

    def test_mounted_already(self):
        """GhostBSD's automount, or an earlier step: reused, no fsck, no mount."""
        rc, out, err, calls = self.bsd(FAKE_SRC=f"/dev/ufs/{LABEL}", FAKE_MOUNTED="/media/BS1BSD")
        self.assertEqual((rc, out, err), (0, "d=/media/BS1BSD\n", ""))
        self.assertEqual(calls, [])

    def test_other_mount_is_not_it(self):
        rc, out, _, calls = self.bsd(FAKE_SRC="/dev/ufs/other", FAKE_MOUNTED="/media/other")
        self.assertEqual((rc, out), (0, "d=/mnt/bs1-backup\n"))
        self.assertEqual(calls[-1], f"mount -t ufs /dev/ufs/{LABEL} /mnt/bs1-backup")

    def test_unclean_stops_before_the_mount(self):
        rc, out, err, calls = self.bsd(FAKE_FSCK_RC="8")
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("fsck_ufs -y", err)
        self.assertFalse(any(c.startswith("mount ") for c in calls), calls)

    def test_mount_fails(self):
        rc, out, _, calls = self.bsd(FAKE_MOUNT_RC="1")
        self.assertEqual((rc, out), (1, ""))

    def test_inside_single_quotes(self):
        """run_on_drive sends it to the stick as mdo sh -c '...'."""
        text = bsd_drive_text()
        self.assertNotIn("'", text)
        rc, out, _, _ = self.bsd(f"/bin/sh -c '{text}; echo \"inner=$d\"'")
        self.assertEqual((rc, out), (0, "inner=/mnt/bs1-backup\nd=\n"))

    def test_an_ext4_drive(self):
        """BACKUP_FSTYPE=ext4, the rescue sticks' partition 4: its module, and
        mounted as that by name."""
        rc, out, err, calls = self.drive(drive_text("ext4"))
        self.assertEqual((rc, out, err), (0, "d=/mnt/bs1-backup\n", ""))
        self.assertEqual(calls[1:], ["mkdir /mnt/bs1-backup", "modprobe -q ext4", f"mount -t ext4 LABEL={LABEL} /mnt/bs1-backup"])

    def test_read_only_mnt_falls_back_to_run(self):
        self.skipTest("FreeBSD has no /run fallback")

    def test_neither_can_be_made(self):
        self.skipTest("FreeBSD has no /run fallback")

    def _no_wait(self):
        self.skipTest("FreeBSD's DRIVE waits for no late drive (its fsck says so)")

    test_late_drive_is_waited_for = test_late_drive_without_udevadm = _no_wait
    test_drive_that_never_comes = test_a_late_drive_on_the_last_try = _no_wait


# bs1-lane, D3's guard and format-lane, against fake FreeBSD tools: the
# internal disk nda0, the stick da0, the lane drive da1, and whatever a test
# plugs in besides.
LANE_FAKES = {
    "uname": "#!/bin/sh\necho FreeBSD\n",
    "id": "#!/bin/sh\necho 0\n",
    "sysctl": '#!/bin/sh\necho "$FAKE_DISKS"\n',
    "diskinfo": """#!/bin/sh
for d; do :; done
d=${d#/dev/}
for x in $FAKE_NOMEDIA; do [ "$x" = "$d" ] && { echo "diskinfo: /dev/$d: ioctl(DIOCGMEDIASIZE) failed, probably not a disk." >&2; exit 1; }; done
eval "i=\\${FAKE_IDENT_$d-}"
printf '\\t512\\t# sectorsize\\n\\t1000\\t# mediasize in bytes (1.0K)\\n\\t%s\\t# Disk descr.\\n\\t%s\\t# Disk ident.\\n' "Fake $d" "$i"
""",
    "ls": '#!/bin/sh\nfor n in $FAKE_DEVS; do echo "$n"; done\n',
    "dd": """#!/bin/sh
for a; do case $a in if=/dev/*) p=${a#if=/dev/} ;; of=*) echo "dd $*" >>"$FAKE_LOG"; exit 0 ;; esac; done
for x in $FAKE_XFS; do [ "$x" = "$p" ] && { printf 'XFSB\\000\\000'; exit 0; }; done
printf 'FAKE\\000\\000'
""",
    "gpart": """#!/bin/sh
case $1 in
list) eval "u=\\${FAKE_UUID_$2-}"; for x in $u; do printf '1. Name: %sp1\\n   rawuuid: %s\\n' "$2" "$x"; done
    # The stick's slices, as gpart list has them: efimedia FAKE_EFIMEDIA_DISK for slice 1.
    eval "m=\\${FAKE_EFIMEDIA_$2-}"
    [ -z "$m" ] || printf 'Geom name: %s\\nProviders:\\n1. Name: %ss1\\n   efimedia: %s\\n2. Name: %ss2\\n   efimedia: HD(2,MBR,0x1,0x2,0x3)\\n' "$2" "$2" "$m" "$2" ;;
show) echo "=>  40  1000  $2  GPT  (1.0K)" ;;
*) echo "gpart $*" >>"$FAKE_LOG" ;;
esac
""",
    "camcontrol": """#!/bin/sh
echo "scbus0 on nvme0 bus 0:"
echo "<Samsung PM9C1a>  at scbus0 target 0 lun 1 (pass0,nda0)"
n=1
for d in $FAKE_UMASS; do echo "scbus$n on umass-sim$n bus 0:"; echo "<USB Disk 1.00>  at scbus$n target 0 lun 0 ($d,pass$n)"; n=$((n + 1)); done
""",
    "glabel": '#!/bin/sh\n[ -z "${FAKE_GLABEL:-}" ] || printf "%s\\n" "$FAKE_GLABEL"\n',
    # FreeBSD's efibootmgr -v as FAKE_EFI_V has it; -B -b N logged, or refused
    # (FAKE_EFI_B_FAILS).
    "efibootmgr": """#!/bin/sh
case "$*" in
-v) printf '%s\\n' "$FAKE_EFI_V" ;;
"-B -b "*) echo "efibootmgr $*" >>"$FAKE_LOG"; [ -z "${FAKE_EFI_B_FAILS:-}" ] || exit 1; echo "Removing boot variable 'Boot$3'" ;;
*) exit 2 ;;
esac
""",
    "mount": "#!/bin/sh\nexit 0\n",
    "swapctl": "#!/bin/sh\necho 'Device:       1024-blocks     Used:'\n",
    "zpool": "#!/bin/sh\nexit 0\n",
    "newfs": '#!/bin/sh\necho "newfs $*" >>"$FAKE_LOG"\n',
}
CONF = """LANE_OS=freebsd
SOURCE_HOST=thinkpad
INTERNAL_SERIAL=S7XMNF0Y787118
BACKUP_LABEL=BS1BSD
LANE_SERIAL=LANE0001
STICK_SERIAL=STICK001
NEVER_SERIAL=012345678921
NEVER_PARTUUIDS="11111111-2222-3333-4444-555555555555 AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE"
"""


@unittest.skipUnless(BASH, "needs bash")
class Lane(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-lane-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.bin.mkdir()
        for name, text in LANE_FAKES.items():
            p = self.bin / name
            p.write_text(text)
            os.chmod(p, os.stat(p).st_mode | stat.S_IXUSR)
        for tool in ("awk", "cat", "grep", "head", "sed", "tr", "dirname", "sleep"):
            os.symlink(shutil.which(tool), self.bin / tool)
        self.log = self.t / "log"
        self.log.write_text("")
        self.env = {"FAKE_DISKS": "nda0 da0 da1", "FAKE_UMASS": "da0 da1",
                    "FAKE_IDENT_nda0": "S7XMNF0Y787118", "FAKE_IDENT_da0": "STICK001", "FAKE_IDENT_da1": "LANE0001",
                    "FAKE_DEVS": "nda0 nda0p1 nda0p2 da0 da0s1 da0s2 da0s2a da1 da1p1 null zero"}

    def lane(self, *args, conf=CONF, **env):
        """{ conf; bs1-lane; } | sh -s -- ARGS, as backshot1's lane() sends it."""
        script = conf + (BS1 / "bs1-lane").read_text()
        out = subprocess.run(["/bin/sh", "-s", "--", *args], input=script, capture_output=True, text=True, timeout=20,
                             env={"PATH": str(self.bin), "BS1_LANE_PATH": str(self.bin), "FAKE_LOG": str(self.log),
                                  **self.env, **env})
        return out.returncode, out.stdout, out.stderr, self.log.read_text().splitlines()

    def test_the_three_disks_pass(self):
        """And an optical drive, which has no ident (QEMU's cd0)."""
        rc, out, err, _ = self.lane("guard", FAKE_DISKS="cd0 nda0 da0 da1")
        self.assertEqual(rc, 0, err)
        self.assertIn("every disk here is", out)

    def test_stand_in_mybig512_is_refused(self):
        """Its serial, an unknown ident, XFS, a GUID of mybig512's: each alone stops it."""
        cases = [
            ({"FAKE_DISKS": "nda0 da0 da1 da2", "FAKE_IDENT_da2": "012345678921"}, "mybig512's (NEVER_SERIAL)"),
            ({"FAKE_DISKS": "nda0 da0 da1 da2", "FAKE_IDENT_da2": "SOMEOTHER"}, "ident SOMEOTHER is none of"),
            ({"FAKE_DISKS": "nda0 da0 da1 da2", "FAKE_IDENT_da2": ""}, "da2: no ident"),
            ({"FAKE_XFS": "da1p1"}, "da1p1: holds XFS"),
            ({"FAKE_XFS": "da1"}, "da1: holds XFS"),
            ({"FAKE_UUID_da1": "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"}, "is mybig512's (NEVER_PARTUUIDS)"),
        ]
        for env, why in cases:
            with self.subTest(why=why):
                rc, out, err, _ = self.lane("guard", **env)
                self.assertEqual(rc, 1, out)
                self.assertIn(why, err)
                self.assertIn("unplug it (D3)", err)

    def test_empty_card_reader_slot_is_skipped(self):
        """The A100's reader: da1 the card, da2 its empty slot (same serial, no
        medium, diskinfo fails as not a disk).  Skipped, in one line; the
        dry format still finds one USB disk besides the stick."""
        env = {"FAKE_DISKS": "nda0 da0 da1 da2", "FAKE_UMASS": "da0 da1 da2", "FAKE_NOMEDIA": "da2"}
        rc, out, err, _ = self.lane("guard", **env)
        self.assertEqual(rc, 0, err)
        self.assertIn("bs1-lane: da2: no medium", out)
        self.assertEqual(sum("no medium" in l for l in out.splitlines()), 1)
        self.assertIn("every disk here is", out)
        rc, out, err, calls = self.lane("format", "LANE0001", **env)
        self.assertEqual(rc, 0, err)
        self.assertIn("the lane drive to format: /dev/da1", out)
        self.assertEqual(calls, [])

    def test_medium_present_without_ident_still_refused(self):
        """Only a missing medium is skipped: a readable disk with no ident stops it."""
        rc, out, err, _ = self.lane("guard", FAKE_DISKS="nda0 da0 da1 da2", FAKE_UMASS="da0 da1 da2",
                                    FAKE_IDENT_da2="", FAKE_NOMEDIA="")
        self.assertEqual(rc, 1, out)
        self.assertIn("da2: no ident", err)
        self.assertNotIn("no medium", out)

    def test_unset_stick_serial_refuses_the_stick(self):
        rc, _, err, _ = self.lane("guard", conf=CONF.replace("STICK_SERIAL=STICK001", "STICK_SERIAL="))
        self.assertEqual(rc, 1)
        self.assertIn("da0: ident STICK001 is none of", err)

    def test_conf_naming_mybig512_is_refused(self):
        rc, _, err, _ = self.lane("guard", conf=CONF.replace("LANE_SERIAL=LANE0001", "LANE_SERIAL=012345678921"))
        self.assertEqual(rc, 1)
        self.assertIn("names mybig512's serial", err)

    def test_format_shows_and_writes_nothing(self):
        rc, out, err, calls = self.lane("format", "LANE0001")
        self.assertEqual(rc, 0, err)
        self.assertIn("the lane drive to format: /dev/da1", out)
        self.assertIn("LANE0001", out)
        self.assertIn("nothing written", out)
        self.assertEqual(calls, [])

    def test_format_refuses(self):
        cases = [
            (("format", "OTHER"), {}, "LANE_SERIAL is LANE0001"),
            (("format", "LANE0001", "--yes"), {"FAKE_UUID_da1": "11111111-2222-3333-4444-555555555555"}, "NEVER_PARTUUIDS"),
            (("format", "LANE0001", "--yes"), {"FAKE_XFS": "da1p1"}, "holds XFS"),
            (("format", "LANE0001", "--yes"), {"FAKE_UMASS": "da0"}, "isn't a USB disk"),
        ]
        for args, env, why in cases:
            with self.subTest(why=why):
                self.log.write_text("")
                rc, _, err, calls = self.lane(*args, **env)
                self.assertEqual(rc, 1)
                self.assertIn(why, err)
                self.assertEqual(calls, [], "nothing may be written")

    # rescue-entry: the stick da0 (glabel's msdosfs/BACKOTTER is da0s2), its
    # ESP da0s1, and entries as FreeBSD's efibootmgr -v lists them.
    EFI_V = "\n".join((
        "BootCurrent: 0001",
        "BootNext : 0004",
        "BootOrder  : 0001, 0000",
        "+Boot0001* FreeBSD HD(1,GPT,6b9d1b2c-0000-4000-8000-000000000001,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)",
        "                       nda0p1:/efi/freebsd/loader.efi /boot/efi//efi/freebsd/loader.efi",
        " Boot0000* UiApp Fv(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)",
        "",
        "",
        "Unreferenced Variables:",
        # The stick's, as bs1-to-stick made it: efidp_format's 0x%08x signature.
        " Boot0003* BKO rescue HD(1,MBR,0x00c0ffee,0x3f,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        "                       da0s1:/EFI/BOOT/BOOTX64.EFI (null)",
        # A firmware's full path to it.
        " Boot0005* BKO rescue PciRoot(0x0)/Pci(0x14,0x0)/USB(1,0)/HD(1,MBR,0xC0FFEE,0x3F,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        # Another stick's (another signature), another slice, another start.
        " Boot0006* BKO rescue HD(1,MBR,0x0badcafe,0x3f,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        " Boot0007* BKO rescue HD(2,MBR,0x00c0ffee,0x3f,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        " Boot0008  BKO rescue HD(1,MBR,0x00c0ffee,0x800,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        # Not exactly the description; another's.
        " Boot0009* BKO rescue 2 HD(1,MBR,0x00c0ffee,0x3f,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
        " Boot000A* BKO restored HD(1,MBR,0x00c0ffee,0x3f,0x10000)/File(\\EFI\\BOOT\\BOOTX64.EFI)",
    ))
    STICK = {"FAKE_GLABEL": "msdosfs/BACKOTTER     N/A  da0s2", "FAKE_EFIMEDIA_da0": "HD(1,MBR,0xc0ffee,0x3f,0x10000)"}

    def test_rescue_entry(self):
        rc, out, err, calls = self.lane("rescue-entry", FAKE_EFI_V=self.EFI_V, **self.STICK)
        self.assertEqual(rc, 0, err)
        self.assertEqual(calls, ["efibootmgr -B -b 0003", "efibootmgr -B -b 0005"])
        self.assertIn("deleted Boot0003 (BKO rescue)\ndeleted Boot0005 (BKO rescue)\n", out)
        for n in ("0006", "0007", "0008"):
            self.assertIn(f"kept Boot{n} (BKO rescue): it names another partition than da0s1", out)
        self.assertNotIn("0009", out)
        self.assertIn('no "BKO rescue" entry for the stick\'s ESP (da0s1) is left in the firmware', out)

    def test_rescue_entry_of_none(self):
        rc, out, err, calls = self.lane("rescue-entry", FAKE_EFI_V="BootOrder  : 0001\n+Boot0001* FreeBSD HD(1,GPT,x,0x28,0x1)", **self.STICK)
        self.assertEqual((rc, calls), (0, []), err)
        self.assertIn("is left in the firmware", out)

    def test_rescue_entry_refuses(self):
        """Nothing deleted: no stick, another stick than STICK_SERIAL's, no
        efimedia for its ESP, efibootmgr that can't read or delete."""
        cases = [
            ({**self.STICK, "FAKE_GLABEL": ""}, "no disk here holds /dev/msdosfs/BACKOTTER", []),
            ({**self.STICK, "FAKE_IDENT_da0": "OTHER"}, "BACKOTTER is on da0, whose ident OTHER isn't the stick's, STICK001", []),
            ({**self.STICK, "FAKE_EFIMEDIA_da0": ""}, "gpart names no efimedia for da0s1", []),
            ({**self.STICK, "FAKE_EFI_B_FAILS": "1"}, "can't delete Boot0003 (BKO rescue)", ["efibootmgr -B -b 0003"]),
        ]
        for env, why, want in cases:
            with self.subTest(why=why):
                self.log.write_text("")
                rc, out, err, calls = self.lane("rescue-entry", FAKE_EFI_V=self.EFI_V, **env)
                self.assertEqual((rc, calls), (1, want), out)
                self.assertIn(why, err)

    def test_format_needs_conf_serials_apart(self):
        rc, _, err, calls = self.lane("format", "STICK001", conf=CONF.replace("LANE_SERIAL=LANE0001", "LANE_SERIAL=STICK001"))
        self.assertEqual(rc, 1)
        self.assertIn("the internal disk's or the stick's", err)
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
