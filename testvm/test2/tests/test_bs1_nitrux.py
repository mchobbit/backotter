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
first (rehearsal 6 recorded own).  And the rest of a run on it (the x13
preflight stopped at "/ isn't on nvme0n1"): bs1-common's is_overlayroot,
the one test of it, makes root_mount the real root and the tree the
layout's; nuts_busy and nuts_state stand in for an updater hold, which
NUTS (no service, no timer) has nothing for; bs1-backup and bs1-verify
use them, the real root's fstab and overlayroot.txt.  No root, no Nitrux: each function runs
from bs1-adopt's or bs1-common's own text, against fakes for findmnt,
lsblk and mount and temporary directories for the three layers (a fifo
stands in for a whiteout, which only root can make)."""

import json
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
    return ("".join(f"{k}={shlex.quote(str(x))}\n" for k, x in v.items()) + function(COMMON, "is_overlayroot")
            + "".join(function(ADOPT, f) for f in ("ovl_upper", "ovl_same", "ovl_apply", "overlayroot_persist")))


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
        wired = 'if (. "$here/bs1-common" && is_overlayroot); then'
        self.assertLess(text.index(wired), text.index("case ${1:-} in"))
        self.assertLess(text.index(wired), text.index("\nno_sleep\n"))
        # bs1-common's, the one test of it: adopt has none of its own.
        self.assertNotIn("\nis_overlayroot() {", text)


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

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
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

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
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

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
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

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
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

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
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

    def vars(self, cmdline=CMDLINE):
        (self.t / "cmdline").write_text(cmdline)
        return (f"GRUB_DIRS={shlex.quote(str(self.grub))} GRUB_LOADER_INFO=/nonexistent "
                f"GRUB_DEFAULTS={shlex.quote(str(self.t / 'default-grub'))}\n"
                f"OVL_CMDLINE={shlex.quote(str(self.t / 'cmdline'))} OVL_ROOT=/ OVL_RO={shlex.quote(str(self.lower))}\n"
                + function(COMMON, "is_overlayroot"))

    def boot(self, cmdline=CMDLINE):
        r = self.bash(self.vars(cmdline) + function(COMMON, "grub_luks_boot") + f"grub_luks_boot {self.ROOT} {self.SWAP}\n")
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

    def test_not_booted_with_overlayroot_disabled(self):
        # overlayroot=disabled: no overlay at / (is_overlayroot's kernel-line
        # test alone fails here, the fake still says overlay).
        self.assertEqual(self.boot(CMDLINE.replace("overlayroot=tmpfs:swap=1,recurse=0", "")), "")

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


def nx_findmnt(lower="/media/root-ro", root_fs="overlay", lower_opts="ro,relatime,inode64", uuid="a91b0c2d-1111-4222-8333-944455556666"):
    """findmnt as a Nitrux under NX Overlayroot answers bs1-common: / the
    overlay over LOWER, LOWER the XFS (LOWER_OPTS)."""
    opts = NITRUX_OPTS.replace("/media/root-ro", lower)
    return ("#!/bin/sh\ncase \"$*\" in\n"
            f"  '-no FSTYPE /') echo {root_fs} ;;\n"
            f"  '-no OPTIONS /') echo {shlex.quote(opts)} ;;\n"
            f"  '-nro OPTIONS -M {lower}') echo {lower_opts} ;;\n"
            f"  '-nro FSTYPE,UUID -M {lower}') echo xfs {uuid} ;;\n"
            f"  '-nro SOURCE {lower}') echo /dev/mapper/luks-56f6 ;;\n"
            "  *) exit 1 ;;\nesac\n")


class Common(Base):
    """bs1-common's overlayroot names, under set -euo pipefail, with the
    other systems' tests false."""

    def setUp(self):
        super().setUp()
        self.cmdline = self.t / "cmdline"
        self.cmdline.write_text(CMDLINE)
        exe(self.bin / "findmnt", nx_findmnt())

    def common(self, *names, pre=""):
        return (f"OVL_CMDLINE={shlex.quote(str(self.cmdline))} OVL_ROOT=/ OVL_RO=/media/root-ro\n"
                f"NUTS_LOCK={self.t}/nuts-cpp.lock NUTS_PENDING={self.t}/nuts-cpp-pending-reboot "
                f"NUTS_XFS={self.t}/home/.nuts/xfs NX_PROC={self.t}/proc\n"
                "PUPPY_SAVE_AT=/initrd/mnt/dev_save\n"
                'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\n'
                "is_ostree() { return 1; }\nis_easyos() { return 1; }\nis_puppy() { return 1; }\n"
                "is_abroot() { return 1; }\nis_steamos() { return 1; }\nis_sysupdate() { return 1; }\n"
                + pre + "\n" + "".join(function(COMMON, n) for n in ("is_overlayroot",) + names))

    def proc(self, pid, *argv):
        d = self.t / "proc" / str(pid)
        d.mkdir(parents=True, exist_ok=True)
        (d / "cmdline").write_bytes(b"".join(a.encode() + b"\0" for a in argv))


@unittest.skipUnless(BASH, "needs bash")
class RootAndTree(Common):
    """The real root is /media/root-ro: the root-on-disk checks ask for it,
    and the tree is the layout's (bko-holt dump records it as /)."""

    def layout(self):
        p = self.t / "layout.json"
        src = lambda path, frm, fs, dev: {"path": path, "from": frm, "fstype": fs, "source": dev, "device": dev}
        p.write_text(json.dumps({"storage": {"backup_sources": [
            src("/", "/media/root-ro", "xfs", "/dev/mapper/luks-56f6"),
            src("/boot/efi", "/boot/efi", "vfat", "/dev/nvme0n1p1"),
            src("/home", "/home", "f2fs", "/dev/mapper/luks-77aa"),
            src("/var/lib", "/var/lib", "f2fs", "/dev/mapper/luks-88bb")]}}))
        return p

    def test_root_mount_is_the_real_root(self):
        r = self.bash(self.common("root_mount", "root_source") + "root_mount; root_source\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "/media/root-ro\n/dev/mapper/luks-56f6\n")

    def test_root_mount_plain(self):
        # overlayroot=disabled: / is the XFS itself.
        self.cmdline.write_text(CMDLINE.replace("overlayroot=tmpfs:swap=1,recurse=0", "overlayroot=disabled"))
        exe(self.bin / "findmnt", nx_findmnt(root_fs="xfs"))
        r = self.bash(self.common("root_mount") + "root_mount\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "/\n")

    def test_internal_mounts_from_the_layout(self):
        pre = 'REAL_FS="ext4|xfs|vfat|f2fs"\nRO_MOUNTS=/run/bs1-ro\non_disk() { [[ $1 == /dev/nvme0n1* || $1 == /dev/mapper/luks-* ]]; }'
        r = self.bash(self.common("internal_mounts", pre=pre) + f"internal_mounts nvme0n1 {shlex.quote(str(self.layout()))}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["/\t/media/root-ro\txfs", "/boot/efi\t/boot/efi\tvfat",
                                                 "/home\t/home\tf2fs", "/var/lib\t/var/lib\tf2fs"])

    def test_internal_mounts_wants_the_layout(self):
        # Never the generic findmnt walk, which would put the real root at
        # /media/root-ro in the tree and nothing at /.
        pre = 'REAL_FS="ext4|xfs|vfat|f2fs"\nRO_MOUNTS=/run/bs1-ro\non_disk() { return 0; }'
        r = self.bash(self.common("internal_mounts", pre=pre) + "internal_mounts nvme0n1 || echo refused\n")
        self.assertEqual(r.stdout, "refused\n")
        self.assertIn("there is none", r.stderr)

    def test_overlayroot_record(self):
        r = self.bash(self.common("overlayroot_record") + "overlayroot_record\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "overlayroot=tmpfs:swap=1,recurse=0\nlower /media/root-ro xfs a91b0c2d-1111-4222-8333-944455556666\n")


@unittest.skipUnless(BASH, "needs bash")
class Nuts(Common):
    """NUTS has no service to hold: nuts_busy refuses while it is at work,
    nuts_state is phase 1's before and after."""

    def setUp(self):
        super().setUp()
        self.proc(1, "/sbin/openrc-init")
        self.proc(2)                       # a kernel thread: empty
        self.proc(812, "/usr/bin/plasmashell", "--no-respawn")

    def busy(self):
        return self.bash(self.common("nuts_procs", "nuts_busy") + "nuts_busy\n")

    def test_idle(self):
        r = self.busy()
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)

    def test_procs(self):
        self.proc(900, "/usr/lib/x86_64-linux-gnu/libexec/nuts-helper")
        self.proc(901, "/bin/sh", "/usr/sbin/overlayroot-chroot", "/usr/sbin/nuts-agent", "/run/nuts-agent-params.ini")
        self.proc(902, "/usr/sbin/nuts-agent", "/run/nuts-agent-params.ini")
        self.proc(903, "less", "/var/log/nuts-cpp.log")
        r = self.bash(self.common("nuts_procs") + "nuts_procs\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.split(), ["nuts-agent", "nuts-helper", "overlayroot-chroot"])

    def test_an_update_refuses(self):
        self.proc(900, "/usr/lib/x86_64-linux-gnu/libexec/nuts-helper")
        (self.t / "nuts-cpp.lock").write_text("")
        r = self.busy()
        self.assertEqual(r.returncode, 1)
        self.assertIn("NUTS is updating", r.stdout)
        self.proc(902, "/usr/sbin/nuts-agent", "/run/nuts-agent-params.ini")
        r = self.busy()
        self.assertEqual(r.returncode, 1)
        self.assertIn("NUTS's agent is running", r.stdout)
        self.assertIn("; NUTS is updating", r.stdout)

    def test_a_chroot_or_xfsdump_refuses(self):
        self.proc(901, "/bin/sh", "/usr/sbin/overlayroot-chroot")
        self.assertIn("overlayroot-chroot session", self.busy().stdout)
        (self.t / "proc" / "901" / "cmdline").write_bytes(b"xfsdump\0-l0\0")
        r = self.busy()
        self.assertEqual(r.returncode, 1)
        self.assertIn("xfsdump or xfsrestore runs", r.stdout)

    def test_a_pending_reboot_refuses(self):
        (self.t / "nuts-cpp-pending-reboot").write_text("")
        r = self.busy()
        self.assertEqual(r.returncode, 1)
        self.assertIn("waits for its reboot", r.stdout)

    def test_a_stale_lock_and_a_rw_lower_warn(self):
        (self.t / "nuts-cpp.lock").write_text("")
        exe(self.bin / "findmnt", nx_findmnt(lower_opts="rw,relatime,inode64"))
        r = self.busy()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("WARNING: Nitrux: ", r.stdout)
        self.assertIn("stale", r.stdout)
        self.assertIn("mounted read/write", r.stdout)

    def state(self):
        r = self.bash(self.common("nuts_procs", "nuts_state") + "nuts_state\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    @unittest.skipUnless(sys.platform.startswith("linux"), "the script's tools are Linux's (GNU sed -i, stat -c, chown --reference)")
    def test_state(self):
        before = self.state()
        self.assertEqual(before, "lock no\npending no\nrunning \nlower ro\n")
        # A check for updates starts the helper: that writes nothing.
        self.proc(900, "/usr/lib/x86_64-linux-gnu/libexec/nuts-helper")
        self.assertEqual(self.state(), before)
        # Its backup, then its update: each moves it.
        x = self.t / "home" / ".nuts" / "xfs"
        x.mkdir(parents=True)
        (x / "xfs-backup.xfs.zst").write_bytes(b"x" * 10)
        self.assertIn("xfs xfs-backup.xfs.zst 10 ", self.state())
        (self.t / "nuts-cpp-pending-reboot").write_text("")
        self.assertIn("pending yes\n", self.state())


class Scripts(unittest.TestCase):
    """bs1-backup's and bs1-verify's overlayroot arms, as written."""

    BACKUP, VERIFY = ADOPT.parent / "bs1-backup", ADOPT.parent / "bs1-verify"

    def test_backup(self):
        t = self.BACKUP.read_text()
        gate = 'if is_overlayroot; then\n    why=$(nuts_busy) || die "$why"'
        # In the preflight and phase 1 both, after the root-on-disk check.
        self.assertLess(t.index('on_disk "$(root_source)" "$disk"'), t.index(gate))
        self.assertLess(t.index(gate), t.index("if [[ ${1:-} == --preflight ]]; then"))
        before = 'is_overlayroot && nuts_state >"$RUN/baseline/nuts-before.txt"'
        self.assertLess(t.index(before), t.index('step "the layout"'))
        self.assertLess(t.index('step "backing up"'), t.index('nuts_state >"$RUN/baseline/nuts-after.txt"'))
        self.assertLess(t.index('nuts_state >"$RUN/baseline/nuts-after.txt"'), t.index('step "checking the backup'))
        self.assertIn('cp "${OVL_RO%/}/etc/fstab" "$B/fstab"', t)
        self.assertIn('overlayroot_record >"$B/overlayroot.txt"', t)

    def test_verify(self):
        t = self.VERIFY.read_text()
        self.assertIn('elif is_overlayroot; then\n    # NUTS has nothing to hold (bs1-common): not at work, nothing waiting.\n'
                      '    check "NUTS isn\'t at work', t)
        self.assertIn('overlayroot_same() { is_overlayroot && overlayroot_record | same_as "$RUN/baseline/overlayroot.txt"; }', t)
        self.assertIn('test -d "${OVL_RO%/}/var/log/bko-holt"', t)
        # Before the tree: the files are compared from the layout's tree.
        self.assertLess(t.index("overlayroot_same() {"), t.index('make_tree "$disk" "$tree_layout"'))

    def test_one_test_of_it(self):
        # bs1-common's is_overlayroot is the only one; root_mount, the tree
        # and grub_luks_boot all ask it.
        common = COMMON.read_text()
        self.assertEqual(common.count("\nis_overlayroot() {"), 1)
        for p in (ADOPT, self.BACKUP, self.VERIFY, LUKS):
            self.assertNotIn("\nis_overlayroot() {", p.read_text(), p.name)
        self.assertIn("elif is_overlayroot; then echo \"${OVL_RO%/}\"", common)
        self.assertIn("is_puppy || is_easyos || is_overlayroot; then", common)
        self.assertNotIn("GRUB_OVERLAYROOT_LOWER", common)


# Nitrux 7.0.0's /usr/bin/systemctl: docker-systemctl-replacement's
# systemctl.py under OpenRC, which answers as no systemd would.
SHIM = """#!/bin/sh
case "$*" in
  is-system-running*) echo offline ;;
  *--failed*) echo "ERROR:systemctl:the unit list is unknown"; echo "bad.service" ;;
  *) echo "ERROR:systemctl:$*" >&2 ;;
esac
echo "systemctl $*" >>"$SHIM_LOG"
"""
# What dpkg-query printed for phase 1's baseline/packages.txt before
# package_list knew Nitrux (its art, colours and all, differs each run).
BANNER = ("\x1b[1;31m############################################################\x1b[0m\n"
          "\x1b[1;33m# Usage of \x1b[1mdpkg-query\x1b[0m\x1b[1;33m is not supported on the host\x1b[0m system. #\x1b[0m\n"
          "\x1b[38;5;45m   /\\_/\\  \x1b[0m\n")
VERIFY = ADOPT.parent / "bs1-verify"


@unittest.skipUnless(BASH, "needs bash")
class NotSystemd(Base):
    """systemd counts only where it is PID 1 (is_systemd_booted, by
    pid1_name), not for a systemctl on the PATH: Nitrux's OpenRC
    has a Python stand-in, whose is-system-running said "offline" and failed
    "the boot finished" on the x13 (2026-12-16)."""

    def setUp(self):
        super().setUp()
        exe(self.bin / "systemctl", SHIM)
        # Nitrux's PID 1: comm init, its executable OpenRC's.
        self.pid1 = self.t / "proc1"
        self.pid1.mkdir()
        (self.pid1 / "comm").write_text("init\n")
        os.symlink("/usr/sbin/openrc-init", self.pid1 / "exe")

    def lib(self):
        return (f"PID1={shlex.quote(str(self.pid1))} SHIM_LOG={shlex.quote(str(self.log))}\n"
                "RC_M=/nonexistent RC_D_RC=/nonexistent PCLINUXOS_RELEASE=/nonexistent SNAPSHOTTERS=snapper-timeline\n"
                "is_puppy() { return 1; }\nis_easyos() { return 1; }\nis_dinit() { return 1; }\n"
                "say() { echo \"SAY: $*\"; }\nsleep() { :; }\n"
                + "".join(function(COMMON, n) for n in ("pid1_name", "is_systemd_booted", "system_settled", "failed_units",
                                                         "failed_units_by", "hold_snapshotters")))

    def test_a_stand_in_is_no_systemd(self):
        r = self.bash(self.lib() + "pid1_name\nis_systemd_booted || echo not\nsystem_settled\nfailed_units\n"
                      "failed_units_by || echo nothing-to-ask\nhold_snapshotters\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "openrc-init\nnot\nno-systemd\nnothing-to-ask\n")
        # The stand-in is never asked.
        self.assertEqual(self.logged(), [])

    def test_booted_by_systemd(self):
        (self.pid1 / "comm").write_text("systemd\n")
        r = self.bash(self.lib() + "is_systemd_booted && echo yes\nfailed_units_by\n")
        self.assertEqual((r.returncode, r.stdout), (0, "yes\nsystemd\n"), r.stderr)

    def test_every_systemd_test_is_the_one(self):
        # No "command -v systemctl" stands for systemd in BackShot1's steps.
        for name in ("bs1-common", "bs1-verify", "bs1-backup", "bs1-adopt", "bs1-to-stick"):
            self.assertNotIn("command -v systemctl", (ADOPT.parent / name).read_text().replace(
                "&& command -v systemctl >/dev/null\n}", "").replace(
                # MX's: a systemctl there under sysvinit (is_sysv_rc).
                "    command -v systemctl >/dev/null && [[ $(pid1_name) == init ]] &&\n", ""), name)
        self.assertIn('[ \\"$(cat /proc/1/comm 2>/dev/null)\\" = systemd ] && command -v systemctl', (ADOPT.parent / "bs1-qemu.py").read_text())


@unittest.skipUnless(BASH, "needs bash")
class Packages(Base):
    """Nitrux keeps no package database (undebianize), and its dpkg-query
    prints a refusal banner whose art changes each run: package_list says
    so, with the release, never asking it."""

    def setUp(self):
        super().setUp()
        exe(self.bin / "dpkg-query", f"#!/bin/sh\necho dpkg-query >>{self.log}\nprintf '\\033[1;33m# Usage of dpkg-query is not supported on the host system. #\\033[0m\\n'\n")
        self.ro = self.t / "root-ro"
        (self.ro / "etc").mkdir(parents=True)
        self.osr = self.t / "os-release"

    def packages(self):
        return self.bash(f"NX_OS_RELEASE={shlex.quote(str(self.osr))} OVL_RO={shlex.quote(str(self.ro))}\n"
                         "is_sysupdate() { return 1; }\nis_easyos() { return 1; }\nis_puppy() { return 1; }\n"
                         "is_mocaccino() { return 1; }\n"
                         + function(COMMON, "nitrux_version") + function(COMMON, "package_list") + "package_list\n")

    def test_nitrux(self):
        self.osr.write_text('NAME="Nitrux"\nID=nitrux\nID_LIKE=debian\nVERSION_ID="7.0.0"\n')
        r = self.packages()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "Nitrux keeps no package database (its installer removed dpkg's)\nnitrux 7.0.0\n")
        self.assertEqual(self.logged(), [])

    def test_nitrux_by_the_real_root(self):
        # No /etc/os-release in the merged / (or another's): the real root's.
        (self.ro / "etc" / "os-release").write_text("ID=nitrux\nVERSION_ID=7.0.1\n")
        r = self.packages()
        self.assertEqual(r.stdout, "Nitrux keeps no package database (its installer removed dpkg's)\nnitrux 7.0.1\n", r.stderr)

    def test_debian_asks_dpkg(self):
        self.osr.write_text("ID=debian\nVERSION_ID=13\n")
        r = self.packages()
        self.assertEqual(self.logged(), ["dpkg-query"], r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class VerifyOldBaselines(Base):
    """bs1-verify against a Nitrux baseline from before these fixes: its
    packages.txt is dpkg-query's refusal, and its failed-units-by.txt says
    systemd for the stand-in.  Neither fails the restore alone."""

    def setUp(self):
        super().setUp()
        self.run_dir = self.t / "run"
        (self.run_dir / "baseline").mkdir(parents=True)
        self.v = VERIFY.read_text()

    def block(self, start, end):
        i = self.v.index(start)
        return self.v[i:self.v.index(end, i) + len(end)]

    def verify(self, body, pre=""):
        return self.bash(f"RUN={shlex.quote(str(self.run_dir))} fails=0 na=0\n"
                         'say() { echo "SAY: $*"; }\n'
                         'check() { local what=$1; shift; if "$@"; then say "  ok    $what"; else say "  FAIL  $what"; fails=$((fails + 1)); fi; }\n'
                         'not_applicable() { say "  n/a   $1"; na=$((na + 1)); }\n'
                         'pid1_name() { echo openrc-init; }\n'
                         + function(VERIFY, "same_as") + function(VERIFY, "packages_same") + function(VERIFY, "nitrux_refusal")
                         + pre + "\n" + body + 'echo "fails=$fails na=$na"\n')

    def packages(self, baseline):
        (self.run_dir / "baseline" / "packages.txt").write_text(baseline)
        now = "Nitrux keeps no package database (its installer removed dpkg's)\nnitrux 7.0.0\n"
        return self.verify(self.block("if nitrux_refusal ", "fi\n"),
                           pre=f"package_list() {{ printf %s {shlex.quote(now)}; }}")

    def test_a_banner_baseline_is_not_applicable(self):
        r = self.packages(BANNER)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("  n/a   the package list is unchanged: the baseline holds Nitrux's dpkg-query refusal, not a package list", r.stdout)
        self.assertIn("now: Nitrux keeps no package database (its installer removed dpkg's);nitrux 7.0.0)", r.stdout)
        self.assertIn("fails=0 na=1", r.stdout)

    def test_another_list_still_fails(self):
        r = self.packages("openssh-server\t1:10.0\n")
        self.assertIn("  FAIL  the package list is unchanged", r.stdout, r.stderr)
        self.assertIn("fails=1 na=0", r.stdout)

    def test_the_same_list_passes(self):
        r = self.packages("Nitrux keeps no package database (its installer removed dpkg's)\nnitrux 7.0.0\n")
        self.assertIn("  ok    the package list is unchanged", r.stdout, r.stderr)

    def failed(self, by, now_by=None):
        b = self.run_dir / "baseline"
        (b / "failed-units.txt").write_text("ERROR:systemctl:the\n")
        if by is not None:
            (b / "failed-units-by.txt").write_text(by + "\n")
        fub = f"echo {now_by}" if now_by else "return 1"
        return self.verify(self.block("if ! by=$(failed_units_by); then", 'check "no unit fails that didn\'t before the backup" test -z "$new_failed"\nfi\n'),
                           pre=f"failed_units_by() {{ {fub}; }}\nnew_failed=")

    def test_a_systemd_baseline_with_nothing_to_ask_now(self):
        r = self.failed("systemd")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("  n/a   no unit fails that didn't before the backup: nothing here tells which failed under this init "
                      "(openrc-init); the baseline's \"systemd\" was a systemctl with no systemd booted", r.stdout)
        self.assertIn("fails=0 na=1", r.stdout)

    def test_nothing_asked_then_or_now(self):
        r = self.failed(None)
        self.assertIn("  n/a   no unit fails that didn't before the backup: nothing here tells which failed under this init (openrc-init)\n", r.stdout, r.stderr)
        self.assertNotIn("baseline's", r.stdout)

    def test_systemd_both_times_is_checked(self):
        r = self.failed("systemd", now_by="systemd")
        self.assertIn("  ok    no unit fails that didn't before the backup", r.stdout, r.stderr)

    def test_the_boot_finished_under_openrc(self):
        r = self.verify(self.block("if [[ $state == no-systemd ]]", "fi\n"), pre="state=no-systemd settled=0")
        self.assertIn("  n/a   the boot finished: nothing here tells under this init (openrc-init)", r.stdout, r.stderr)
        self.assertIn("fails=0 na=1", r.stdout)

    def test_nitrux_refusal(self):
        for text, want in ((BANNER, 0), ("dpkg\t1.22\n", 1), ("", 1)):
            p = self.t / "p.txt"
            p.write_text(text)
            r = self.bash(function(VERIFY, "nitrux_refusal") + f"nitrux_refusal {shlex.quote(str(p))}\n")
            self.assertEqual(r.returncode, want, repr(text))


if __name__ == "__main__":
    unittest.main()
