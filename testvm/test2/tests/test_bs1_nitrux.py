"""BackShot1 on Nitrux (docs/design/nitrux.md): bs1-adopt's overlayroot
write-through.  / is overlayroot's overlay (lower the real root, read-only
at /media/root-ro; upper a tmpfs), so what adopt writes under / is gone at
the next boot unless it also lands in the real root.  is_overlayroot finds
it (overlayroot= on the kernel line, / an overlay with that lowerdir),
ovl_apply copies what adopt changed under etc, root and boot since its
stamp from the overlay's upper into the lower (a whiteout removes it;
what the lower has the same already is left; each checked after), and
overlayroot_persist remounts the lower rw around that (a busy ro remount
only warns).  And bs1-common's grub_luks_boot: GRUB reads /boot from the
lower's device (the LUKS root), so adopt's family is A, GRUB's reason
first (rehearsal 6 recorded own).  No root, no Nitrux: each function runs
from bs1-adopt's or bs1-common's own text, against fakes for findmnt,
lsblk and mount and temporary directories for the three layers (a fifo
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
COMMON = ADOPT.parent / "bs1-common"
LUKS = ADOPT.parent / "bs1-luks"

NITRUX_OPTS = "rw,relatime,lowerdir=/media/root-ro,upperdir=/media/root-rw/overlay,workdir=/media/root-rw/overlay-workdir/_"
CMDLINE = ("BOOT_IMAGE=/boot/vmlinuz-7.2.6-nitrux root=UUID=a91b amd_prefcore=enabled overlayroot=tmpfs:swap=1,recurse=0 "
           "quiet cryptdevice=UUID=56f6:luks-56f6 root=/dev/mapper/luks-56f6 splash\n")


def lib(**over):
    v = {"OVL_CMDLINE": "/proc/cmdline", "OVL_ROOT": "/", "OVL_RO": "/media/root-ro",
         "OVL_PREFIXES": "etc root boot", "OVL_SKIP": "etc/resolv.conf"}
    v.update(over)
    return ("".join(f"{k}={shlex.quote(str(x))}\n" for k, x in v.items())
            + "".join(function(ADOPT, f) for f in ("is_overlayroot", "ovl_upper", "ovl_same", "ovl_apply", "overlayroot_persist")))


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
    """ovl_apply: what changed in the upper since the stamp, from the upper
    into the lower; nothing older, nothing outside etc, root and boot, not
    resolv.conf, nothing the lower has the same already."""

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
        # The record.  The merged view isn't read: there its inode numbers
        # are the lower's (rehearsal 6's cp skipped such files), so here it
        # holds other bytes to show the upper's are the ones copied.
        (self.live / "etc" / "backshot1" / "luks-unlock").write_text("the merged view\n")
        (self.up / "etc" / "backshot1" / "luks-unlock").write_text("family=A\n")
        os.chmod(self.up / "etc" / "backshot1" / "luks-unlock", 0o600)
        os.chmod(self.up / "etc" / "backshot1", 0o700)
        # root's authorized_keys, written again with other keys.
        for d in (self.live, self.up):
            (d / "root" / ".ssh").mkdir(parents=True)
        (self.ro / "root" / ".ssh").mkdir(parents=True)
        (self.ro / "root" / ".ssh" / "authorized_keys").write_text("ssh-ed25519 OLD\n")
        (self.up / "root" / ".ssh" / "authorized_keys").write_text("ssh-ed25519 NEW\n")
        # rm -f /etc/ssh/ssh_host_rsa_key*: a whiteout in the upper.
        (self.live / "etc" / "ssh" / "ssh_host_rsa_key").unlink()
        os.mkfifo(self.up / "etc" / "ssh" / "ssh_host_rsa_key")
        # The fixed host key installed again: unchanged content, a new copy.
        (self.live / "etc" / "hostname").write_text("nxtest\n")
        (self.up / "etc" / "hostname").write_text("nxtest\n")

    def apply(self, cp=""):
        return self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + "ovl_whiteout() { [[ -p $1 ]]; }\n" + cp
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
        self.assertEqual((self.ro / "root" / ".ssh" / "authorized_keys").read_text(), "ssh-ed25519 NEW\n")
        # The same bytes, mode and owner already in the lower: left alone.
        self.assertNotIn("/etc/hostname", r.stdout)
        # Not adopt's: older than the stamp, outside the prefixes, resolv.conf.
        self.assertFalse((ro / "old.conf").exists())
        self.assertFalse((self.ro / "var").exists())
        self.assertEqual((ro / "resolv.conf").read_text(), "nameserver 10.0.2.3\n")
        self.assertEqual((ro / "ssh" / "sshd_config.d" / "10-backshot1.conf").read_text(), "PermitRootLogin prohibit-password\n")

    def test_twice_changes_nothing_more(self):
        self.adopt_writes()
        self.assertEqual(self.apply().returncode, 0)
        def state():
            return sorted((str(p.relative_to(self.ro)), p.read_bytes() if p.is_file() else b"", p.stat().st_mtime_ns)
                          for p in self.ro.rglob("*"))
        before = state()
        # adopt again: the same files written anew, newer than the stamp.
        self.adopt_writes_again()
        r = self.apply()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "")
        self.assertEqual(state(), before)

    def adopt_writes_again(self):
        time.sleep(0.05)
        for f in ("etc/elogind/sleep.conf.d/90-backshot1.conf", "etc/ssh/sshd_config.d/00-backshot1.conf",
                  "etc/backshot1/luks-unlock", "etc/hostname", "root/.ssh/authorized_keys"):
            (self.up / f).write_bytes((self.up / f).read_bytes())

    def test_a_file_that_doesnt_reach_the_lower_fails(self):
        self.adopt_writes()
        # cp skips it (as rehearsal 6's did /etc/hostname) yet exits 0: the
        # check after the copy catches it.
        r = self.apply(cp='cp() { [[ $* == *00-backshot1.conf* ]] || command cp "$@"; }\n')
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("overlayroot: /etc/ssh/sshd_config.d/00-backshot1.conf didn't reach", r.stderr)
        # The rest still went.
        self.assertEqual((self.ro / "etc" / "backshot1" / "luks-unlock").read_text(), "family=A\n")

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

    def test_persist_fails_when_the_rw_remount_does(self):
        exe(self.bin / "findmnt", f"#!/bin/sh\necho {shlex.quote(NITRUX_OPTS.replace('/media/root-rw/overlay,', str(self.up) + ','))}\n")
        exe(self.bin / "mount", "#!/bin/sh\nexit 32\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("couldn't remount", r.stderr)

    def test_persist_a_busy_ro_remount_only_warns(self):
        # Rehearsal 6: "mount point is busy".  As overlayroot-chroot: the
        # lower stays rw till the next boot; adopt's status is whether its
        # files arrived.
        self.adopt_writes()
        exe(self.bin / "findmnt", f"#!/bin/sh\necho {shlex.quote(NITRUX_OPTS.replace('/media/root-rw/overlay,', str(self.up) + ','))}\n")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{shlex.quote(str(self.log))}\n"
            "case $2 in *ro) echo \"mount: $3: mount point is busy.\" >&2; exit 32 ;; esac\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + "ovl_whiteout() { [[ -p $1 ]]; }\n"
                      + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("warning: " + str(self.ro) + " is still mounted read/write", r.stderr)
        self.assertEqual(self.logged(), [f"mount -o remount,rw {self.ro}", f"mount -o remount,ro {self.ro}"])
        self.assertEqual((self.ro / "etc" / "backshot1" / "luks-unlock").read_text(), "family=A\n")

    def test_persist_refuses_metacopy(self):
        self.adopt_writes()
        exe(self.bin / "findmnt", "#!/bin/sh\necho "
            + shlex.quote(NITRUX_OPTS.replace('/media/root-rw/overlay,', str(self.up) + ',') + ",metacopy=on") + "\n")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{shlex.quote(str(self.log))}\n")
        r = self.bash(lib(OVL_ROOT=self.live, OVL_RO=self.ro) + f"overlayroot_persist {shlex.quote(str(self.stamp))}\n")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("metacopy=on", r.stderr)
        self.assertEqual(self.logged(), [])


@unittest.skipUnless(BASH, "needs bash")
class GrubOverlayroot(Base):
    """grub_luks_boot on overlayroot: findmnt -T /boot/grub says
    "overlayroot" (no device); GRUB reads /boot from the lower's, the LUKS
    root.  Rehearsal 6's adopt recorded family own for want of it."""

    ROOT = "luks-56f6c0de-1111-4222-8333-944455556666"
    SWAP = "luks-0a1b2c3d-1111-4222-8333-944455556666"

    def setUp(self):
        super().setUp()
        self.lower = self.t / "ro"
        self.grub = self.t / "boot" / "grub"
        for d in (self.grub, Path(str(self.lower) + str(self.grub))):
            d.mkdir(parents=True)
            (d / "grub.cfg").write_text("cryptomount -u 56f6c0de11114222833394445555666\n")
        (self.t / "default-grub").write_text("GRUB_ENABLE_CRYPTODISK=y\n")
        self.fake()
        exe(self.bin / "lsblk", "#!/bin/sh\nfor a; do :; done\n"
            f"[ \"$a\" = /dev/mapper/{self.ROOT} ] && printf '%s\\n' {self.ROOT} nvme0n1p2 nvme0n1\nexit 0\n")

    def fake(self, fstype="overlay", opts=None, lower_source=None):
        # Nitrux's options, its lowerdir the test's lower.
        opts = opts or NITRUX_OPTS.replace("/media/root-ro", str(self.lower))
        lower_source = lower_source or f"/dev/mapper/{self.ROOT}"
        exe(self.bin / "findmnt", "#!/bin/sh\n# findmnt -nro FIELD -T PATH\n"
            f"case \"$4\" in {shlex.quote(str(self.lower))}/*) [ \"$2\" = SOURCE ] && echo {lower_source}; exit 0 ;; esac\n"
            f"case \"$2\" in SOURCE) echo overlayroot ;; FSTYPE) echo {fstype} ;; OPTIONS) echo {shlex.quote(opts)} ;; esac\n")

    def vars(self):
        return (f"GRUB_DIRS={shlex.quote(str(self.grub))} GRUB_LOADER_INFO=/nonexistent "
                f"GRUB_DEFAULTS={shlex.quote(str(self.t / 'default-grub'))} GRUB_OVERLAYROOT_LOWER={shlex.quote(str(self.lower))}\n")

    def boot(self):
        r = self.bash(self.vars() + function(COMMON, "grub_luks_boot") + f"grub_luks_boot {self.ROOT} {self.SWAP}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def test_the_lowers_luks_root(self):
        self.assertEqual(self.boot(), f"{self.ROOT}\n")

    def test_lowerdir_with_a_slash(self):
        self.fake(opts=NITRUX_OPTS.replace("root-ro,", "root-ro/,").replace("/media/root-ro", str(self.lower)))
        self.assertEqual(self.boot(), f"{self.ROOT}\n")

    def test_not_another_overlay_or_no_overlay(self):
        self.fake(opts="rw,lowerdir=/initrd/pup_ro2,upperdir=/initrd/pup_rw")
        self.assertEqual(self.boot(), "")
        self.fake(fstype="xfs")
        self.assertEqual(self.boot(), "")

    def test_not_an_unencrypted_lower(self):
        self.fake(lower_source="/dev/nvme0n1p2")
        self.assertEqual(self.boot(), "")

    def test_no_grub_cfg_in_the_lower(self):
        (Path(str(self.lower) + str(self.grub)) / "grub.cfg").unlink()
        self.assertEqual(self.boot(), "")

    def test_adopt_family_a_grubs_reason_first(self):
        # luks_adopt's lk_grub_luks: GRUB's prompt first in its unhandled,
        # which makes the family A.
        vols = f"/dev/nvme0n1p2 56f6 {self.ROOT}\n/dev/nvme0n1p5 0a1b {self.SWAP}"
        r = self.bash(self.vars() + "".join(function(COMMON, f) for f in ("grub_luks_boot", "grub_luks_reason"))
                      + function(LUKS, "lk_grub_luks") + "unhandled=()\n"
                      + f"lk_grub_luks {shlex.quote(vols)}\nprintf '%s\\n' \"${{unhandled[@]}}\"\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, f"GRUB asks for the passphrase of {self.ROOT} before Linux: /boot is inside LUKS "
                                   f"(GRUB_ENABLE_CRYPTODISK=y in {self.t / 'default-grub'})\n")


if __name__ == "__main__":
    unittest.main()
