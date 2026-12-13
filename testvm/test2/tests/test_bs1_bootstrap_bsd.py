"""BackShot1's FreeBSD install (docs/design/freebsd-bs1.md, F6): the
passphrase shim bsddialog-bs1, what freebsd-bootstrap.sh refuses before it
touches anything, and the driver's `stage --rescue`, which puts the bootstrap
and its shim in the lane drive's backshot1/freebsd/.  Fakes only, no root."""

import os
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
RW = TESTS.parent.parent / "realworld"
BS1 = RW / "backshot1"
BASH = shutil.which("bash")
BSDTAR = shutil.which("bsdtar")


def exe(p, text):
    p.write_text(text)
    p.chmod(0o755)


class Shim(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-shim-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.pw = self.t / "disk-passphrase"

    def run_shim(self, *args):
        return subprocess.run(["sh", str(RW / "bsddialog-bs1"), *args], capture_output=True, timeout=10,
                              env={"PATH": os.environ["PATH"], "BS1_GELI_PASSFILE": str(self.pw)})

    def test_passwordbox_answers_with_the_file_bytes(self):
        self.pw.write_bytes(b"abc123xyz")
        r = self.run_shim("--title", "GELI", "--passwordbox", "Enter a strong passphrase", "0", "0")
        self.assertEqual((r.returncode, r.stderr, r.stdout), (0, b"abc123xyz", b""))

    def test_no_passphrase_cancels_silently(self):
        # zfsboot takes whatever is on stderr for the answer.
        r = self.run_shim("--passwordbox", "x", "0", "0")
        self.assertEqual((r.returncode, r.stderr), (1, b""))
        self.pw.write_bytes(b"")
        r = self.run_shim("--passwordbox", "x", "0", "0")
        self.assertEqual((r.returncode, r.stderr), (1, b""))


class Refusals(unittest.TestCase):
    """What freebsd-bootstrap.sh refuses before it looks at a disk."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-fbb-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def run_it(self, *args):
        # It sets its own PATH, so it asks this host's uname.
        return subprocess.run(["sh", str(RW / "freebsd-bootstrap.sh"), *args], capture_output=True, text=True, timeout=10)

    def test_usage(self):
        r = self.run_it("S", "zfs")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: freebsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME", r.stderr)

    def test_not_freebsd(self):
        r = self.run_it("S", "zfs", "/m", "/k", "a100")
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, r"this is \w+, not FreeBSD")


class EntriesOn(unittest.TestCase):
    """entries_on: which entries labelled FreeBSD named this disk's partitions
    (the last install's, deleted before the new one is made).  In QEMU, OVMF
    prunes entries outside QEMU's boot order at the stick's boot, so the
    rehearsal never meets one: here, efibootmgr -v as FreeBSD prints it."""

    EFI = """Boot to FW : false
BootCurrent: 0001
BootOrder  : 0003, 0001, 0000
+Boot0001* UEFI QEMU QEMU USB HARDDRIVE STICK PciRoot(0x0)/Pci(0x3,0x0)/USB(0x0,0x0)
 Boot0003* FreeBSD HD(1,GPT,90DC2E1D-F345-11F1-83AA-00E04C6823C3,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)
                      nda0p1:/efi/freebsd/loader.efi (null)
 Boot0004* FreeBSD HD(1,GPT,11111111-2222-3333-4444-555555555555,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)
 Boot0005* FreeBSD 2 HD(1,GPT,90dc2e1d-f345-11f1-83aa-00e04c6823c3,0x28,0x82000)/File(\\efi\\freebsd\\loader.efi)
 Boot0006* ubuntu HD(1,GPT,90dc2e1d-f345-11f1-83aa-00e04c6823c3,0x28,0x82000)/File(\\EFI\\ubuntu\\shimx64.efi)


Unreferenced Variables:
 Boot0007* FreeBSD HD(2,GPT,aaaaaaaa-f345-11f1-83aa-00e04c6823c3,0x1000028,0x82000)/File(\\efi\\freebsd\\loader.efi)
"""

    def test_only_freebsd_entries_on_these_partitions(self):
        t = Path(tempfile.mkdtemp(prefix="bs1-ent-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        (t / "efi.txt").write_text(self.EFI)
        exe(t / "bin/efibootmgr", f'#!/bin/sh\ncat "{t}/efi.txt"\n')
        (t / "guids").write_text("90dc2e1d-f345-11f1-83aa-00e04c6823c3\naaaaaaaa-f345-11f1-83aa-00e04c6823c3\n")
        text = (RW / "freebsd-bootstrap.sh").read_text()
        start = text.index("entries_on() {")
        fn = text[start:text.index("\n}\n", start) + 3]
        r = subprocess.run(["sh", "-c", f'LABEL=FreeBSD\n{fn}\nentries_on "$1"', "sh", str(t / "guids")],
                           capture_output=True, text=True, timeout=10, env={"PATH": f"{t}/bin:{os.environ['PATH']}"})
        self.assertEqual(r.stdout.split(), ["0003", "0007"], r.stderr)


class ClearPart(unittest.TestCase):
    """clear_part: the last install's ZFS labels and GELI metadata go, and
    every old partition's first 2 MiB is zeroed, so a stale FAT or UFS can't
    read through a new partition laid over it (F7: `ufs`'s swap at sector 40
    over `zfs`'s ESP read as msdosfs, and the preflight stopped)."""

    def run_it(self, kind, dd_rc=0):
        t = Path(tempfile.mkdtemp(prefix="bs1-clr-"))
        self.addCleanup(shutil.rmtree, t, True)
        (t / "bin").mkdir()
        log = t / "calls"
        for tool in ("zpool", "geli"):
            exe(t / "bin" / tool, f'#!/bin/sh\necho "{tool} $*" >>"{log}"\n')
        exe(t / "bin/dd", f'#!/bin/sh\necho "dd $*" >>"{log}"\nexit {dd_rc}\n')
        exe(t / "bin/fstyp", f'#!/bin/sh\n[ "$1" = -u ] || exit 9\necho "fstyp $*" >>"{log}"\n'
                             + (f"echo {kind}\n" if kind else "exit 1\n"))
        text = (RW / "freebsd-bootstrap.sh").read_text()
        start = text.index("clear_part() {")
        fn = text[start:text.index("\n}\n", start) + 3]
        r = subprocess.run(["sh", "-c", f'set -eu\n{fn}\nclear_part nda0p1; echo rc=$?'], capture_output=True, text=True,
                           timeout=10, env={"PATH": f"{t}/bin:{os.environ['PATH']}"})
        return r, (log.read_text().splitlines() if log.exists() else [])

    def test_fat_under_a_new_swap_is_zeroed(self):
        r, calls = self.run_it("msdosfs")
        self.assertEqual(calls, ["fstyp -u /dev/nda0p1", "dd if=/dev/zero of=/dev/nda0p1 bs=1m count=2"])
        self.assertIn("nda0p1: its first 2 MiB zeroed", r.stdout)
        self.assertIn("rc=0", r.stdout)

    def test_zfs_and_geli_cleared_first(self):
        _, calls = self.run_it("zfs")
        self.assertEqual(calls[1:], ["zpool labelclear -f /dev/nda0p1", "dd if=/dev/zero of=/dev/nda0p1 bs=1m count=2"])
        _, calls = self.run_it("geli")
        self.assertEqual(calls[1:], ["geli clear /dev/nda0p1", "dd if=/dev/zero of=/dev/nda0p1 bs=1m count=2"])

    def test_nothing_known_still_zeroed_and_dd_error_not_fatal(self):
        r, calls = self.run_it("", dd_rc=1)
        self.assertEqual(calls[-1], "dd if=/dev/zero of=/dev/nda0p1 bs=1m count=2")
        self.assertIn("not all zeroed", r.stdout)
        self.assertIn("rc=0", r.stdout)


@unittest.skipUnless(BASH and BSDTAR, "needs bash and bsdtar")
class StageRescue(unittest.TestCase):
    """stage --rescue's tar stream has backshot1/freebsd/'s bootstrap and shim."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-stg-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "state", "tools/freebsd/media/offline"):
            (self.t / d).mkdir(parents=True)
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (self.t / "keys" / f).write_text("x\n")
        (self.t / "state/rescue-ip").write_text("192.0.2.9\n")
        for b in ("bko-holt", "rustic-bko"):
            exe(self.t / "tools" / b, "#!/bin/sh\n")
        (self.t / "tools/freebsd/media/offline/packagesite.pkg").write_text("p\n")
        self.conf = self.t / "c.conf"
        self.conf.write_text("SOURCE_HOST=a100\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        # The stick: the guard passes; the stage command's stdin is the tar.
        exe(self.t / "bin/ssh", """#!/bin/sh
for a; do l=$a; done
case $l in
*guard*) cat >/dev/null ;;
*tar\\ -xpf*) cat >"$T/stage.tar" ;;
*) ;;
esac
""")

    def test_bootstrap_and_shim_staged(self):
        r = subprocess.run([BASH, str(BS1 / "backshot1"), "stage", "--rescue", str(self.t / "tools")],
                           capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "BS1_CONF": str(self.conf),
                                "BS1_KEYS": str(self.t / "keys"), "BS1_STATE": str(self.t / "state"), "HOME": str(self.t)})
        self.assertEqual(r.returncode, 0, r.stderr)
        with tarfile.open(self.t / "stage.tar") as tf:
            members = {m.name.lstrip("./"): m for m in tf.getmembers()}
        for n in ("freebsd/freebsd-bootstrap.sh", "freebsd/bsddialog-bs1"):
            self.assertIn(n, members)
            self.assertEqual(members[n].mode & 0o777, 0o755, n)
            self.assertEqual(members[n].uid, 0, n)
        self.assertIn("freebsd/media/offline/packagesite.pkg", members)
        self.assertIn("bs1-lane", members)
        self.assertEqual(members["freebsd/freebsd-bootstrap.sh"].size, (RW / "freebsd-bootstrap.sh").stat().st_size)


if __name__ == "__main__":
    unittest.main()
