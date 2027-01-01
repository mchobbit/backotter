"""BackShot1's drive handling for runs from RAM (docs/design/rescue-ram.md, L6):

- bs1-restore's bystanders skip made-up block devices (no
  /sys/block/NAME/device, as bko-stick-lib's real_disk): the stick's zram0
  was logged as a bystander on 2026-12-07;
- bs1-release (`backshot1 release-drive`) unmounts every mount of the
  drive's label, lazily only as the last resort, waits until the kernel has
  let go, and says when the drive is safe to pull: on 2026-12-07 it was
  pulled while phase 1 still had it mounted, and XFS shut down.  It unmounts
  what a desktop mounted of the disk's other partitions too (deepin on x13,
  2026-12-14), and never /cdrom or the like;
- `backshot1 to-stick --no-drive` sends the scripts over SSH, since the
  drive's can't run with the drive unplugged.

No root, no disks: everything runs against fakes (findmnt, blkid, lsblk,
umount, fuser, sleep; ssh and scp for the driver), /sys under a temporary
directory."""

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
SH = shutil.which("dash") or shutil.which("sh")
RESTORE_TEXT = (BS1 / "bs1-restore").read_text()


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def function(path, name):
    m = re.search(rf"^{re.escape(name)}\(\) {{.*?(?:\n^}}\n|}}\n)", Path(path).read_text(), re.M | re.S)
    assert m, f"no function {name} in {path}"
    return m.group(0)


@unittest.skipUnless(BASH, "needs bash")
class Bystanders(unittest.TestCase):
    """bs1-restore's other_disks: the disks besides the internal disk, the drive and the
    stick, less any made-up block device."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-bys-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        exe(self.t / "bin/lsblk", "#!/bin/sh\ncat \"$T/lsblk\"\n")
        (self.t / "lsblk").write_text("nvme0n1 disk\nsda disk\nsdb disk\nsdc disk\nzram0 disk\nnbd0 disk\nloop0 loop\nsda1 part\n")
        for d in ("nvme0n1", "sda", "sdb", "sdc"):
            (self.t / "sys/block" / d / "device").mkdir(parents=True)
        for d in ("zram0", "nbd0"):
            (self.t / "sys/block" / d).mkdir(parents=True)

    def others(self, stick="sdb"):
        fns = (function(BS1 / "bs1-restore", "real_disk") + function(BS1 / "bs1-restore", "other_disks")).replace("/sys/", f"{self.t}/sys/")
        r = subprocess.run([BASH, "-c", f'set -uo pipefail\ndisk=nvme0n1 drive=sda stick="$1"\n{fns}\nother_disks; echo "rc=$?"', "-", stick],
                           capture_output=True, text=True, timeout=10,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t)})
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.split()

    def test_zram_is_no_bystander(self):
        self.assertEqual(self.others(), ["sdc", "rc=0"])

    def test_no_stick_run_from_ram(self):
        self.assertEqual(self.others(stick=""), ["sdb", "sdc", "rc=0"])

    def test_only_made_up_ones(self):
        (self.t / "lsblk").write_text("nvme0n1 disk\nsda disk\nsdb disk\nzram0 disk\n")
        self.assertEqual(self.others(), ["rc=0"])

    def test_both_guards_use_it(self):
        """The --only-disk bystanders and the older bko-holt's "unexpected disks" alike."""
        self.assertEqual(RESTORE_TEXT.count("$(other_disks)"), 2)
        self.assertNotIn("lsblk -dnro NAME,TYPE,TRAN | awk", RESTORE_TEXT)
        self.assertIn("real_disk() { [[ -e /sys/block/$1/device ]]; }", RESTORE_TEXT)


# The fakes for bs1-release.  $T/mounts: one "DEVICE TARGET" line a mount
# (TARGET as findmnt -r writes it), the last the uppermost; $T/parts: the
# disk's partitions (sdz4); $T/swap: one of them in use as swap; $T/busy/NAME
# (NAME the target's last component, spaces as _): umount fails while it
# exists; $T/lazy-held: a lazy unmount leaves /sys/fs/xfs/sdz4 behind, which
# the fake sleep removes after that many sleeps.
RELEASE_FAKES = {
    "findmnt": r"""#!/bin/sh
src=
while [ $# -gt 0 ]; do case $1 in -S) src=$2; shift 2 ;; *) shift ;; esac; done
case $src in LABEL=*) src=$FAKE_DEV ;; esac
[ -s "$T/mounts" ] || exit 1
awk -v s="$src" '$1 == s { print $2; f = 1 } END { exit !f }' "$T/mounts"
""",
    "blkid": '#!/bin/sh\n[ -z "$FAKE_DEV" ] || [ -e "$T/no-dev" ] || echo "$FAKE_DEV"\n',
    "umount": r"""#!/bin/sh
lazy=
[ "$1" != -l ] || { lazy=1; shift; }
printf '%s\n' "umount${lazy:+ -l} $1" >>"$T/log"
k=$(printf '%s' "${1##*/}" | tr ' ' _)
if [ -z "$lazy" ] && [ -e "$T/busy/$k" ]; then echo "umount: $1: target is busy." >&2; exit 32; fi
python3 -B - "$1" "$T/mounts" <<'EOF' || { echo "umount: $1: not mounted." >&2; exit 32; }
import os, sys
e = "".join(chr(b) if 0x21 <= b <= 0x7e and b != 0x5c else "\\x%02x" % b for b in os.fsencode(sys.argv[1]))
ls = open(sys.argv[2]).read().splitlines()
at = [i for i, l in enumerate(ls) if l.split()[1] == e]
if not at:
    sys.exit(1)
del ls[at[-1]]
open(sys.argv[2], "w").write("".join(l + "\n" for l in ls))
EOF
if [ -n "$lazy" ] && [ -e "$T/lazy-held" ]; then mkdir -p "$T/sys/fs/xfs/sdz4"; fi
exit 0
""",
    "fuser": '#!/bin/sh\necho "                     USER        PID ACCESS COMMAND"\necho "$2:              root       4242 ..c.. bash"\n',
    "sleep": r"""#!/bin/sh
n=$(cat "$T/sleeps" 2>/dev/null || echo 0); n=$((n + 1)); echo $n >"$T/sleeps"
if [ -e "$T/lazy-held" ] && [ "$n" -ge "$(cat "$T/lazy-held")" ]; then rm -rf "$T/sys/fs/xfs/sdz4"; fi
exit 0
""",
    "lsblk": r"""#!/bin/sh
case "$*" in
*-nrso*) echo "sdz4 part"; echo "sdz disk" ;;
*"-nrpo NAME "*) echo /dev/sdz; sed 's,^,/dev/,' "$T/parts" ;;
*"-nrpo NAME,MOUNTPOINT "*)
    # One mount point a partition, as lsblk has it.
    echo "/dev/sdz "
    while read -r p; do
        m=$(awk -v d="/dev/$p" '$1 == d { m = $2 } END { print m }' "$T/mounts")
        [ "$(cat "$T/swap" 2>/dev/null)" != "$p" ] || m='[SWAP]'
        printf '%s %s\n' "/dev/$p" "$m"     # (macOS's sh: echo reads \x20)
    done <"$T/parts" ;;
*MODEL*) echo "mybig512 bridge" ;;
*SERIAL*) echo "012345678921" ;;
esac
""",
    "sync": "#!/bin/sh\nexit 0\n",
}


@unittest.skipUnless(SH, "needs sh")
class Release(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-rel-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        b = self.t / "bin"
        b.mkdir()
        for n, text in RELEASE_FAKES.items():
            exe(b / n, text)
        (self.t / "busy").mkdir()
        (self.t / "sys/block/sdz/sdz4/holders").mkdir(parents=True)
        (self.t / "parts").write_text("sdz1\nsdz3\nsdz4\n")
        (self.t / "mounts").write_text("/dev/sdz4 /mnt/bs1-backup\n/dev/sdz4 /run/media/m/mybig\\x20512\n")
        self.script = self.t / "bs1-release"
        text = (BS1 / "bs1-release").read_text()
        self.assertEqual(text.count("SYS=/sys\n"), 1)
        # PATH: the fakes first, whatever the script puts ahead of them.
        text = text.replace("SYS=/sys\n", f"SYS={self.t}/sys\n").replace("\nexport PATH\n", f'\nPATH="{b}:$PATH"; export PATH\n')
        self.script.write_text(text)

    def go(self, *args, dev="/dev/sdz4"):
        with open(self.script) as f:
            r = subprocess.run([SH, "-s", "--", *args], stdin=f, capture_output=True, text=True, timeout=30,
                               env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "FAKE_DEV": dev})
        log = (self.t / "log").read_text().splitlines() if (self.t / "log").exists() else []
        return r, log

    def test_unmounts_every_mount_deepest_first(self):
        (self.t / "mounts").write_text("/dev/sdz4 /mnt/bs1-backup\n/dev/sdz4 /mnt/bs1-backup/inner\n/dev/sdz4 /run/media/m/my\\x20big\n")
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /run/media/m/my big", "umount /mnt/bs1-backup/inner", "umount /mnt/bs1-backup"])
        self.assertIn("SAFE TO PULL: nothing has the drive labelled mybig512 mounted or open (/dev/sdz, mybig512 bridge, serial 012345678921)",
                      r.stdout)
        self.assertEqual((self.t / "mounts").read_text(), "")

    def test_no_drive_is_safe(self):
        (self.t / "mounts").write_text("")
        r, log = self.go("mybig512", dev="")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SAFE TO PULL: the drive labelled mybig512 isn't here", r.stdout)
        self.assertEqual(log, [])

    def test_mounted_nowhere_is_safe(self):
        (self.t / "mounts").write_text("")
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("SAFE TO PULL", r.stdout)
        self.assertEqual(log, [])

    def test_busy_then_lazy_then_let_go(self):
        (self.t / "busy/bs1-backup").touch()
        (self.t / "lazy-held").write_text("4\n")
        r, log = self.go("mybig512", "60")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /run/media/m/mybig 512", "umount /mnt/bs1-backup", "umount /mnt/bs1-backup",
                               "umount /mnt/bs1-backup", "umount -l /mnt/bs1-backup"])
        self.assertEqual(r.stdout.count("is busy (umount, try"), 3)
        self.assertIn("4242", r.stdout)                       # who holds it
        self.assertIn("the last resort: umount -l /mnt/bs1-backup", r.stdout)
        self.assertIn("waiting up to 60 s", r.stdout)
        self.assertIn("SAFE TO PULL", r.stdout)

    def test_lazy_still_held_is_not_safe(self):
        (self.t / "busy/bs1-backup").touch()
        (self.t / "lazy-held").write_text("1000\n")
        r, _ = self.go("mybig512", "6")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("NOT SAFE TO PULL: after 6 s the kernel still has the file system labelled mybig512 "
                      "(unmounted lazily: /mnt/bs1-backup; something still holds it open)", r.stdout)
        self.assertNotIn("SAFE TO PULL: nothing", r.stdout)

    def test_another_partition_of_the_disk_mounted(self):
        """mybig512 is a rescue disk: booted from it, not from RAM, /cdrom is on it."""
        (self.t / "mounts").write_text("/dev/sdz1 /cdrom\n/dev/sdz4 /mnt/bs1-backup\n")
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /mnt/bs1-backup"])
        self.assertIn("/dev/sdz1 at /cdrom", r.stdout)
        self.assertIn("NOT SAFE TO PULL /dev/sdz", r.stdout)

    def test_a_key_partitions_mounts_go(self):
        """What an unlock left of the stick's key partition (backshot1 key-part)."""
        (self.t / "parts").write_text("sdz1\nsdz3\nsdz4\nsdz5\n")
        for at in ("/run/systemd/cryptsetup/keydev-luks-1", "/run/cryptsetup-keydev-home", "/run/backshot1-keydev"):
            with self.subTest(at=at):
                (self.t / "log").unlink(missing_ok=True)
                (self.t / "mounts").write_text(f"/dev/sdz4 /mnt/bs1-backup\n/dev/sdz5 {at}\n")
                r, log = self.go("mybig512")
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertEqual(log, ["umount /mnt/bs1-backup", f"umount {at}"])

    def test_a_desktop_mounted_every_partition(self):
        """deepin on x13, 2026-12-14: the ESP's mount point with spaces, and BACKOTTER."""
        (self.t / "mounts").write_text("/dev/sdz4 /media/bko/bs1-x13\n/dev/sdz1 /media/bko/Ubuntu-Server\\x2026.10\\x20amd64\n"
                                       "/dev/sdz3 /media/bko/BACKOTTER\n/dev/nvme0n1p3 /\n")
        r, log = self.go("bs1-x13")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /media/bko/bs1-x13", "umount /media/bko/Ubuntu-Server 26.10 amd64", "umount /media/bko/BACKOTTER"])
        self.assertIn("SAFE TO PULL: nothing", r.stdout)
        self.assertEqual((self.t / "mounts").read_text(), "/dev/nvme0n1p3 /\n")

    def test_escaped_characters(self):
        for raw in ("a b", "tab\there", "back\\slash", "back\\x20slash", "Café", "a\\nb", "new\nline", "100% 0407", "\\0041", "ends "):
            for part in ("sdz1", "sdz4"):
                with self.subTest(raw=raw, part=part):
                    (self.t / "log").unlink(missing_ok=True)
                    esc = "".join(chr(b) if 0x21 <= b <= 0x7e and b != 0x5c else f"\\x{b:02x}" for b in raw.encode())
                    (self.t / "mounts").write_text(f"/dev/{part} /media/m/{esc}\n")
                    r, _ = self.go("mybig512")
                    self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                    self.assertEqual((self.t / "log").read_text(), f"umount /media/m/{raw}\n")

    def test_several_mounts_of_one_partition(self):
        """At two places, one under the other, and twice at one mount point."""
        (self.t / "mounts").write_text("/dev/sdz4 /mnt/bs1-backup\n/dev/sdz4 /mnt/bs1-backup\n/dev/sdz3 /mnt/x\n/dev/sdz1 /mnt/x/in\\x20ner\n"
                                       "/dev/sdz3 /run/media/m/BACKOTTER\n/dev/sdz3 /run/media/m/BACKOTTER\n")
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /mnt/bs1-backup"] * 2 + ["umount /run/media/m/BACKOTTER", "umount /mnt/x/in ner", "umount /mnt/x",
                                                                "umount /run/media/m/BACKOTTER"])
        self.assertEqual((self.t / "mounts").read_text(), "")

    def test_one_partition_at_cdrom_and_on_the_desktop(self):
        """The running rescue's own mount stays, and is still named though lsblk shows another."""
        (self.t / "mounts").write_text("/dev/sdz1 /cdrom\n/dev/sdz1 /media/m/ESP\n/dev/sdz3 /media/m/BACKOTTER\n")
        (self.t / "busy/ESP").touch()
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertNotIn("umount /cdrom", log)
        self.assertIn("umount /media/m/BACKOTTER", log)
        self.assertIn("/dev/sdz1 at /cdrom", r.stdout)
        self.assertIn("/dev/sdz1 at /media/m/ESP", r.stdout)
        self.assertIn("NOT SAFE TO PULL /dev/sdz", r.stdout)

    def test_never_unmounts_the_systems_own(self):
        for at in ("/", "/boot", "/boot/efi", "/cdrom", "/run/live/medium", "/initrd/mnt/dev_save", "/mediaX", "/home/m/stick"):
            with self.subTest(at=at):
                (self.t / "log").unlink(missing_ok=True)
                (self.t / "mounts").write_text(f"/dev/sdz3 {at}\n")
                r, log = self.go("mybig512")
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertEqual(log, [])
                self.assertIn(f"/dev/sdz3 at {at}\n", r.stdout)

    def test_another_partition_busy_is_never_lazy(self):
        (self.t / "mounts").write_text("/dev/sdz3 /media/m/BACK\\x20OTTER\n")
        (self.t / "busy/BACK_OTTER").touch()
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(log, ["umount /media/m/BACK OTTER"] * 3)
        self.assertIn("4242", r.stdout)
        self.assertIn("/dev/sdz3 at /media/m/BACK OTTER\n", r.stdout)
        self.assertIn("NOT SAFE TO PULL /dev/sdz", r.stdout)

    def test_swap_on_the_disk(self):
        (self.t / "swap").write_text("sdz3\n")
        r, log = self.go("mybig512")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("/dev/sdz3 at [SWAP]", r.stdout)

    def test_the_kernel_still_has_another_partition(self):
        """Mounted in another mount namespace, say: in neither findmnt nor lsblk."""
        (self.t / "mounts").write_text("/dev/sdz3 /media/m/x\n")
        (self.t / "sys/fs/ext4/sdz3").mkdir(parents=True)
        r, _ = self.go("mybig512", "6")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("after 6 s the kernel still has /dev/sdz3 in use", r.stdout)
        self.assertIn("NOT SAFE TO PULL /dev/sdz", r.stdout)

    @unittest.skipUnless(shutil.which("unshare") and shutil.which("findmnt") and subprocess.run(
        ["unshare", "-Urm", "sh", "-c", "mount -t tmpfs x /media"], capture_output=True).returncode == 0, "needs user namespaces")
    def test_real_findmnt_and_umount(self):
        """In a mount namespace of its own, tmpfs mounts whose sources are named as the stick's partitions."""
        for n in ("findmnt", "umount", "fuser", "sleep"):
            (self.t / "bin" / n).unlink()
        (self.t / "mounts").write_text("")
        sh = r"""set -e
mount -t tmpfs x /media
cd /media
for d in "Ubuntu-Server 26.10 amd64" BACKOTTER bs1-x13 "$(printf 'Caf\303\251 \\134')"; do mkdir "$d"; done
mount -t tmpfs /dev/sdz1 "Ubuntu-Server 26.10 amd64"
mount -t tmpfs /dev/sdz3 BACKOTTER
mount -t tmpfs /dev/sdz3 BACKOTTER
mount -t tmpfs /dev/sdz3 Caf*
mount -t tmpfs /dev/sdz4 bs1-x13
cd /
[ "$(grep -c /dev/sdz /proc/self/mounts)" = 5 ]
rc=0
"$1" -s -- bs1-x13 4 <"$2" || rc=$?
echo "left: $(grep -c /dev/sdz /proc/self/mounts)"
exit $rc
"""
        r = subprocess.run(["unshare", "-Urm", SH, "-c", sh, "-", SH, str(self.script)], capture_output=True, text=True, timeout=60,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "FAKE_DEV": "/dev/sdz4"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("unmounted /media/Ubuntu-Server 26.10 amd64\n", r.stdout)
        self.assertIn("unmounted /media/Café \\134\n", r.stdout)
        self.assertIn("SAFE TO PULL: nothing", r.stdout)
        self.assertIn("left: 0", r.stdout)

    def test_a_holder_on_the_disk(self):
        (self.t / "sys/block/sdz/sdz4/holders/dm-3").mkdir()
        r, _ = self.go("mybig512")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("held by dm-3", r.stdout)

    def test_usage(self):
        for args in ([], ["my label"], ["x;rm"], ["mybig512", "6s"]):
            with self.subTest(args=args):
                r, log = self.go(*args)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertEqual(log, [])


@unittest.skipUnless(BASH, "needs bash")
class Driver(unittest.TestCase):
    """backshot1 release-drive and to-stick --no-drive, against a fake ssh and scp."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-drv-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        (self.t / "keys").mkdir()
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key.pub"):
            (self.t / "keys" / f).write_text(f + "\n")
        (self.t / "state").mkdir()
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nINTERNAL_SERIAL=S\nBACKUP_LABEL=mybig512\n")
        # ssh: logs "WHO COMMAND" (and stdin's first line, for sh -s); answers
        # mktemp with a directory and `true` unless WHO is down.
        exe(self.t / "bin/ssh", r"""#!/bin/sh
for a; do l=$a; done
w=; for a; do case $a in root@*) w=host ;; backotter@*) w=rescue ;; esac; done
case $l in
*'|| exit 96') [ ! -e "$T/$w-down" ] || exit 255; [ ! -e "$T/$w-wrong" ] || exit 96 ;;     # has_disk
true) [ ! -e "$T/$w-down" ] || exit 255; exit 0 ;;
*mktemp*) echo "$w mktemp" >>"$T/log"; echo /run/bs1-nodrive.Ab12Cd; exit 0 ;;
*'sh -s -- drive-check') cat >/dev/null; echo "DRIVE-CHECK OK 1"; exit 0 ;;     # backshot1's drive check: the drive matches
*"sh -s"*) echo "$w $l | $(head -n 1)" >>"$T/log"; cat >/dev/null; exit "${FAKE_RC:-0}" ;;
*bs1-to-stick*) echo "$w $l" >>"$T/log"; exit "${FAKE_RC:-0}" ;;
*) echo "$w other" >>"$T/log" ;;
esac
""")
        # scp: logs the sources' names and the destination, and wants each source there.
        exe(self.t / "bin/scp", r"""#!/bin/sh
o=
while [ $# -gt 0 ]; do
    case $1 in
    -o|-i) shift 2; continue ;;
    -*) ;;
    *@*) o="$o $1" ;;
    *) [ -e "$1" ] || { echo "scp: no $1" >&2; exit 1; }; o="$o ${1##*/}" ;;
    esac
    shift
done
echo "scp$o" >>"$T/log"
""")
        exe(self.t / "bin/sleep", '#!/bin/sh\necho "sleep $*" >>"$T/log"\nexit 1\n')

    def run_it(self, *args, **env):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), *args], capture_output=True, text=True, timeout=30, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                # (The testbed's claim: here, never on Chopin.)
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t),
                                "TMPDIR": str(self.t), "BS1_PREFIX": "192.0.2", **env})
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    def test_release_on_the_installed_system(self):
        r, log = self.run_it("release-drive")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["host sh -s -- 'mybig512' 60 | #!/bin/sh"])

    def test_release_on_the_stick(self):
        (self.t / "host-down").touch()
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        r, log = self.run_it("release-drive", BS1_RELEASE_WAIT="90")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log, ["rescue other",    # its marker
                               "rescue sudo -n sh -s -- 'mybig512' 90 | #!/bin/sh"])

    def test_release_says_not_safe_when_it_isnt(self):
        r, _ = self.run_it("release-drive", FAKE_RC="1")
        self.assertEqual(r.returncode, 1)

    def test_release_with_nobody_up(self):
        (self.t / "host-down").touch()
        r, log = self.run_it("release-drive")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("nothing says it is safe to pull", r.stderr)
        self.assertEqual(log, [])

    def test_no_drive_sends_the_scripts(self):
        r, log = self.run_it("to-stick", "--no-drive")
        # The fake sleep stops it where it would wait for the stick.
        self.assertNotEqual(r.returncode, 0)
        steps = [x for x in log if x != "host other"]     # net_cidr's probe
        self.assertEqual(steps[0], "host mktemp")
        self.assertEqual(steps[1], "scp bs1-common bs1-efi bs1-to-stick bs1.conf keys root@a100.local:/run/bs1-nodrive.Ab12Cd/")
        self.assertEqual(steps[2], "host chmod 700 '/run/bs1-nodrive.Ab12Cd'; bash '/run/bs1-nodrive.Ab12Cd/bs1-to-stick'; "
                                   "rc=$?; rm -rf '/run/bs1-nodrive.Ab12Cd'; exit $rc")
        self.assertEqual(steps[3], "sleep 30")
        self.assertFalse([x for x in log if "findmnt" in x or "bs1-backup" in x], log)

    def test_no_drive_sends_the_sticks_switch(self):
        """With STICK_SWITCH=yes (g3), what bs1-to-stick runs for it too."""
        self.conf.write_text(self.conf.read_text() + "STICK_SWITCH=yes\n")
        _, log = self.run_it("to-stick", "--no-drive")
        scp, = [x for x in log if x.startswith("scp")]
        self.assertEqual(scp, "scp bs1-common bs1-efi bs1-stick-switch bs1-to-stick bs1.conf keys root@a100.local:/run/bs1-nodrive.Ab12Cd/")

    def test_stage_sends_the_sticks_switch(self):
        tools = self.t / "tools"
        tools.mkdir()
        for b in ("bko-holt", "rustic-bko"):
            exe(tools / b, "#!/bin/sh\n")
        (self.t / "keys/ssh_host_ed25519_key").write_text("x\n")
        for text, n in (("", 0), ("STICK_SWITCH=yes\n", 1)):
            with self.subTest(conf=text):
                (self.t / "log").unlink(missing_ok=True)
                self.conf.write_text(self.conf.read_text() + text)
                r, log = self.run_it("stage", str(tools))
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(len([x for x in log if x.startswith("scp ") and "bs1-stick-switch" in x]), n, log)
                self.assertTrue([x for x in log if x.startswith("scp ") and "bs1-to-stick" in x], log)

    def test_no_drive_stops_when_the_machine_refuses(self):
        r, log = self.run_it("to-stick", "--no-drive", FAKE_RC="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("BootNext is left as it was", r.stderr)
        self.assertNotIn("sleep 30", log)

    def test_no_drive_needs_the_public_keys(self):
        (self.t / "keys/ssh_host_ed25519_key.pub").unlink()
        r, log = self.run_it("to-stick", "--no-drive")
        self.assertEqual(r.returncode, 1)
        self.assertIn("ssh_host_ed25519_key.pub", r.stderr)
        self.assertEqual(log, [])

    def test_no_drive_is_linux_only(self):
        self.conf.write_text("SOURCE_HOST=a100\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        r, log = self.run_it("to-stick", "--no-drive")
        self.assertEqual(r.returncode, 1)
        self.assertIn("Linux lane's", r.stderr)
        self.assertEqual(log, [])

    def test_to_stick_usage(self):
        r, log = self.run_it("to-stick", "--nodrive")
        self.assertEqual(r.returncode, 1)
        self.assertIn("usage: backshot1 to-stick [--no-drive]", r.stderr)
        self.assertEqual(log, [])

    def test_usage_lists_both(self):
        r, _ = self.run_it("nonesuch")
        self.assertEqual(r.returncode, 2)
        self.assertIn("backshot1 release-drive", r.stdout)
        self.assertIn("to-stick [--no-drive]", r.stdout)
        self.assertIn("--on a100-bsd is the FreeBSD lane", r.stdout)

    def test_the_scripts_it_sends_are_here(self):
        for f in ("bs1-common", "bs1-to-stick", "bs1-efi", "bs1-stick-switch", "bs1-release"):
            self.assertTrue((BS1 / f).exists(), f)
        self.assertIn('. "$(dirname "$(readlink -f "$0")")/bs1-common"', (BS1 / "bs1-to-stick").read_text())
        self.assertIn('. "$(dirname "$(readlink -f "$0")")/bs1-common"', (BS1 / "bs1-stick-switch").read_text())


if __name__ == "__main__":
    unittest.main()
