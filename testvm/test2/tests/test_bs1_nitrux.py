"""BackShot1 on Nitrux (docs/design/nitrux.md): bs1-adopt's overlayroot
write-through.  / is overlayroot's overlay (lower the real root, read-only
at /media/root-ro; upper a tmpfs), so what adopt writes under / is gone at
the next boot unless it also lands in the real root.  is_overlayroot finds
it (overlayroot= on the kernel line, / an overlay with that lowerdir),
ovl_apply copies what adopt changed under etc, root and boot since its
stamp from the live view into the lower (a whiteout removes it), and
overlayroot_persist remounts the lower rw around that.  No root, no
Nitrux: each function runs from bs1-adopt's own text, against fakes for
findmnt and mount and temporary directories for the three layers (a fifo
stands in for a whiteout, which only root can make)."""

import os
import shlex
import sys
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

ADOPT, BASH, Base, exe, function = M.ADOPT, M.BASH, M.Base, M.exe, M.function

NITRUX_OPTS = "rw,relatime,lowerdir=/media/root-ro,upperdir=/media/root-rw/overlay,workdir=/media/root-rw/overlay-workdir/_"
CMDLINE = ("BOOT_IMAGE=/boot/vmlinuz-7.2.6-nitrux root=UUID=a91b amd_prefcore=enabled overlayroot=tmpfs:swap=1,recurse=0 "
           "quiet cryptdevice=UUID=56f6:luks-56f6 root=/dev/mapper/luks-56f6 splash\n")


def lib(**over):
    v = {"OVL_CMDLINE": "/proc/cmdline", "OVL_ROOT": "/", "OVL_RO": "/media/root-ro",
         "OVL_PREFIXES": "etc root boot", "OVL_SKIP": "etc/resolv.conf"}
    v.update(over)
    return ("".join(f"{k}={shlex.quote(str(x))}\n" for k, x in v.items())
            + "".join(function(ADOPT, f) for f in ("is_overlayroot", "ovl_upper", "ovl_apply", "overlayroot_persist")))


@unittest.skipUnless(BASH, "needs bash")
class Detect(Base):
    def findmnt(self, fstype="overlay", opts=NITRUX_OPTS):
        exe(self.bin / "findmnt", "#!/bin/sh\n"
            f"case \"$*\" in *FSTYPE*) echo {shlex.quote(fstype)} ;; *OPTIONS*) echo {shlex.quote(opts)} ;; *) exit 1 ;; esac\n")

    def detect(self, cmdline=CMDLINE):
        c = self.t / "cmdline"
        c.write_text(cmdline)
        return self.bash(lib(OVL_CMDLINE=c) + "is_overlayroot\n")

    def test_nitrux(self):
        self.findmnt()
        self.assertEqual(self.detect().returncode, 0)
        r = self.bash(lib() + "ovl_upper\n")
        self.assertEqual(r.stdout, "/media/root-rw/overlay\n")

    def test_lowerdir_with_a_slash(self):
        self.findmnt(opts=NITRUX_OPTS.replace("root-ro,", "root-ro/,"))
        self.assertEqual(self.detect().returncode, 0)

    def test_not_without_overlayroot_on_the_kernel_line(self):
        self.findmnt()
        self.assertNotEqual(self.detect(CMDLINE.replace("overlayroot=", "noverlay=")).returncode, 0)

    def test_not_a_plain_root(self):
        self.findmnt(fstype="xfs", opts="rw,relatime,inode64")
        self.assertNotEqual(self.detect().returncode, 0)

    def test_not_another_overlay(self):
        # Puppy's, EasyOS's or a live system's overlay has another lowerdir.
        self.findmnt(opts="rw,lowerdir=/initrd/pup_ro2,upperdir=/initrd/pup_rw")
        self.assertNotEqual(self.detect().returncode, 0)

    def test_wired_before_any_write(self):
        text = ADOPT.read_text()
        self.assertIn("    trap ovl_exit EXIT\n", text)
        # Set before the argument's case (--sleep-on and --luks-off write too)
        # and before no_sleep, adopt's first write.
        self.assertLess(text.index("if is_overlayroot; then"), text.index("case ${1:-} in"))
        self.assertLess(text.index("if is_overlayroot; then"), text.index("\nno_sleep\n"))


@unittest.skipUnless(BASH, "needs bash")
class WriteThrough(Base):
    """ovl_apply: what changed in the upper since the stamp, from the live
    view into the lower; nothing older, nothing outside etc, root and boot,
    not resolv.conf."""

    def setUp(self):
        super().setUp()
        self.live, self.up, self.ro = self.t / "live", self.t / "upper", self.t / "ro"
        for d in (self.live, self.up, self.ro):
            (d / "etc" / "ssh" / "sshd_config.d").mkdir(parents=True)
        # The real root as the bootstrap left it.
        for d in (self.live, self.ro):
            (d / "etc" / "hostname").write_text("nxtest\n")
            (d / "etc" / "resolv.conf").write_text("nameserver 10.0.2.3\n")
            (d / "etc" / "ssh" / "ssh_host_rsa_key").write_text("rsa\n")
            (d / "etc" / "ssh" / "sshd_config.d" / "10-backshot1.conf").write_text("PermitRootLogin prohibit-password\n")
        # Copied up before adopt started (by the boot): not adopt's.
        (self.up / "etc" / "old.conf").write_text("boot's\n")
        (self.live / "etc" / "old.conf").write_text("boot's\n")
        time.sleep(0.05)
        self.stamp = self.t / "stamp"
        self.stamp.write_text("")
        time.sleep(0.05)

    def adopt_writes(self):
        """What bs1-adopt does on Nitrux, in the live view and the upper."""
        for d in (self.live, self.up):
            (d / "etc" / "elogind" / "sleep.conf.d").mkdir(parents=True)
            (d / "etc" / "elogind" / "sleep.conf.d" / "90-backshot1.conf").write_text("[Sleep]\nAllowSuspend=no\n")
            (d / "etc" / "backshot1").mkdir(mode=0o700)
            (d / "etc" / "ssh" / "sshd_config.d" / "00-backshot1.conf").write_text("PermitRootLogin prohibit-password\n")
            (d / "etc" / "resolv.conf").write_text("nameserver 192.168.1.1\n")
            (d / "var" / "log").mkdir(parents=True)
            (d / "var" / "log" / "rc.log").write_text("not adopt's prefix\n")
        # The record: the upper's own copy a metacopy (no data), the live
        # view the file itself.
        (self.live / "etc" / "backshot1" / "luks-unlock").write_text("family=A\n")
        (self.up / "etc" / "backshot1" / "luks-unlock").write_text("")
        os.chmod(self.live / "etc" / "backshot1" / "luks-unlock", 0o600)
        os.chmod(self.up / "etc" / "backshot1", 0o700)
        # rm -f /etc/ssh/ssh_host_rsa_key*: a whiteout in the upper.
        (self.live / "etc" / "ssh" / "ssh_host_rsa_key").unlink()
        os.mkfifo(self.up / "etc" / "ssh" / "ssh_host_rsa_key")
        # The fixed host key installed again: unchanged content, a new copy.
        (self.live / "etc" / "hostname").write_text("nxtest\n")
        (self.up / "etc" / "hostname").write_text("nxtest\n")

    def apply(self):
        return self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + "ovl_whiteout() { [[ -p $1 ]]; }\n"
                         + f"ovl_apply {shlex.quote(str(self.up))} {shlex.quote(str(self.stamp))}\n")

    def test_adopts_writes_reach_the_real_root(self):
        self.adopt_writes()
        r = self.apply()
        self.assertEqual(r.returncode, 0, r.stderr)
        ro = self.ro / "etc"
        self.assertEqual((ro / "backshot1" / "luks-unlock").read_text(), "family=A\n")
        self.assertEqual(oct((ro / "backshot1" / "luks-unlock").stat().st_mode & 0o777), "0o600")
        self.assertEqual(oct((ro / "backshot1").stat().st_mode & 0o777), "0o700")
        self.assertTrue((ro / "elogind" / "sleep.conf.d" / "90-backshot1.conf").is_file())
        self.assertTrue((ro / "ssh" / "sshd_config.d" / "00-backshot1.conf").is_file())
        self.assertFalse((ro / "ssh" / "ssh_host_rsa_key").exists())
        self.assertIn("overlayroot: removed /etc/ssh/ssh_host_rsa_key from", r.stdout)
        self.assertIn("overlayroot: /etc/backshot1/luks-unlock into", r.stdout)
        # Not adopt's: older than the stamp, outside the prefixes, resolv.conf.
        self.assertFalse((ro / "old.conf").exists())
        self.assertFalse((self.ro / "var").exists())
        self.assertEqual((ro / "resolv.conf").read_text(), "nameserver 10.0.2.3\n")
        self.assertEqual((ro / "ssh" / "sshd_config.d" / "10-backshot1.conf").read_text(), "PermitRootLogin prohibit-password\n")

    def test_twice_changes_nothing_more(self):
        self.adopt_writes()
        self.assertEqual(self.apply().returncode, 0)
        before = sorted((str(p.relative_to(self.ro)), p.read_bytes() if p.is_file() else b"") for p in self.ro.rglob("*"))
        r = self.apply()
        self.assertEqual(r.returncode, 0, r.stderr)
        after = sorted((str(p.relative_to(self.ro)), p.read_bytes() if p.is_file() else b"") for p in self.ro.rglob("*"))
        self.assertEqual(before, after)

    def test_nothing_new_nothing_written(self):
        r = self.apply()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "")

    def test_persist_remounts_around_it(self):
        self.adopt_writes()
        exe(self.bin / "findmnt", f"#!/bin/sh\necho {shlex.quote(NITRUX_OPTS.replace('/media/root-rw/overlay,', str(self.up) + ','))}\n")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{shlex.quote(str(self.log))}\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + "ovl_whiteout() { [[ -p $1 ]]; }\n"
                      + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.logged(), [f"mount -o remount,rw {self.ro}", f"mount -o remount,ro {self.ro}"])
        self.assertTrue((self.ro / "etc" / "backshot1" / "luks-unlock").is_file())
        self.assertFalse(self.stamp.exists())

    def test_persist_fails_without_an_upper(self):
        exe(self.bin / "findmnt", "#!/bin/sh\necho rw,lowerdir=/media/root-ro\n")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{shlex.quote(str(self.log))}\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("last this boot only", r.stderr)
        self.assertEqual(self.logged(), [])

    def test_persist_fails_when_the_remount_does(self):
        exe(self.bin / "findmnt", f"#!/bin/sh\necho {shlex.quote(NITRUX_OPTS.replace('/media/root-rw/overlay,', str(self.up) + ','))}\n")
        exe(self.bin / "mount", "#!/bin/sh\nexit 32\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("couldn't remount", r.stderr)


if __name__ == "__main__":
    unittest.main()
