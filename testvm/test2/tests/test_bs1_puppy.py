"""BackShot1 on Puppy Linux (docs/design/puppy.md, items 7 and 8):
bs1-common's is_puppy (by PUPSTATE), PUPMODE, the root-on-disk mount, the
private tmpfs (puppy_scratch) TREE and RO_MOUNTS sit on, the layout's tree,
the package list, the distro name, the wait for rc.services, and no
systemd; bs1-backup's, bs1-verify's and bs1-restore's Puppy arms; and
bs1-adopt's puppy_check, which installs nothing.  bs1-manifest's Puppy rules
are test_bs1_manifest.py's PuppyChurn.  No root, no Puppy: each function
runs from the script's own text with fakes for the tools it calls
(test_bs1_mageia.py's way).  What needs /proc and GNU grep says so."""

import json
import re
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_mageia as M  # noqa: E402  (its root guard, Base and function)

ADOPT, BASH, Base, exe, function = M.ADOPT, M.BASH, M.Base, M.exe, M.function
BS1 = M.BS1
COMMON, BACKUP, VERIFY, RESTORE = BS1 / "bs1-common", BS1 / "bs1-backup", BS1 / "bs1-verify", BS1 / "bs1-restore"

PUPSTATE = "PUPMODE=12\nPDEV1='vda2'\nDEV1FS='ext4'\nPSUBDIR='/trixiepup64w'\nPSAVEMARK=''\n"


def layout():
    """bko-holt dump's backup_sources and boot.puppy for a live Puppy
    (holt/src/scenarios/puppy.rs)."""
    return {"storage": {"backup_sources": [
        {"path": "/initrd/mnt/dev_save", "from": "/initrd/mnt/dev_save", "fstype": "ext4", "source": "/dev/vda2"},
        {"path": "/run/puppy/esp", "from": None, "fstype": "vfat", "source": "/dev/vda1",
         "mount": {"device": "/dev/vda1", "fstype": "vfat", "options": "ro,nodev,nosuid,noexec", "command": None}}]},
        "boot": {"puppy": {"save": {"path": "trixiepup64w/dpupt64wsave"}}}}


class Common(Base):
    """A script with bs1-common's Puppy names and stubs, under set -euo pipefail."""

    def common(self, *names, pupstate=PUPSTATE, pre=""):
        st = self.t / "PUPSTATE"
        if pupstate is not None:
            st.write_text(pupstate)
        elif st.exists():
            st.unlink()
        lib = "".join(function(COMMON, n) for n in names)
        return (f'PUPSTATE="{st}"\nPUPPY_SAVE_AT=/initrd/mnt/dev_save\nPUPPY_SCRATCH=bs1-scratch\n'
                'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\nmust() { "$@" || die "this failed: $*"; }\n'
                f'is_ostree() {{ return 1; }}\nis_easyos() {{ return 1; }}\n{function(COMMON, "is_puppy")}{pre}\n{lib}')


@unittest.skipUnless(BASH, "needs bash")
class Detect(Common):
    def test_by_pupstate_only(self):
        r = self.bash(self.common() + "is_puppy && echo yes")
        self.assertEqual(r.stdout, "yes\n", r.stderr)
        r = self.bash(self.common(pupstate=None) + "is_puppy || echo no")
        self.assertEqual(r.stdout, "no\n", r.stderr)

    def test_pupmode_read_not_sourced(self):
        for text, want in ((PUPSTATE, "12"), ("PUPMODE='13'\n", "13"), ('PUPMODE="5"\n', "5"), ("PDEV1=vda2\n", ""),
                           ("PUPMODE=12; touch $HOME/sourced\n", "12")):
            r = self.bash(self.common("puppy_mode", pupstate=text) + "puppy_mode")
            self.assertEqual(r.stdout.strip(), want, text)
        self.assertFalse((self.t / "sourced").exists())

    def test_root_mount_is_the_save_partition(self):
        r = self.bash(self.common("root_mount") + "root_mount")
        self.assertEqual(r.stdout, "/initrd/mnt/dev_save\n", r.stderr)
        r = self.bash(self.common("root_mount", pupstate=None) + "root_mount")
        self.assertEqual(r.stdout, "/\n", r.stderr)

    def test_distro_name(self):
        specs = self.t / "DISTRO_SPECS"
        specs.write_text("DISTRO_NAME='TrixiePup64 Wayland'\nDISTRO_VERSION='10.0.12'\n")
        r = self.bash(self.common("distro_name", pre=f'PUPPY_SPECS="{specs}"') + "distro_name")
        self.assertEqual(r.stdout, "puppy-10.0.12", r.stderr)
        specs.unlink()
        r = self.bash(self.common("distro_name", pre=f'PUPPY_SPECS="{specs}"') + "distro_name")
        self.assertEqual(r.stdout, "puppy", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class Packages(Common):
    def test_dpkg_and_woof(self):
        exe(self.bin / "dpkg-query", "#!/bin/sh\nprintf 'dpkg openssh-server\\t1:10.0\\ndpkg avahi-daemon\\t0.8\\n'\n")
        woof = self.t / "woof-installed-packages"
        woof.write_text("aaa|1.0|x\nzzz|2.0|y\n")
        r = self.bash(self.common("puppy_packages", "package_list", pre=f'PUPPY_PKGS="{woof}"\nis_sysupdate() {{ return 1; }}')
                      + "package_list")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["dpkg avahi-daemon\t0.8", "dpkg openssh-server\t1:10.0",
                                                 "woof aaa|1.0|x", "woof zzz|2.0|y"])

    def test_unreadable_lists_say_so(self):
        exe(self.bin / "dpkg-query", "#!/bin/sh\nexit 2\n")
        r = self.bash(self.common("puppy_packages", pre=f'PUPPY_PKGS="{self.t}/none"') + "puppy_packages")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["dpkg: dpkg-query listed nothing", f"woof: no {self.t}/none"])


@unittest.skipUnless(BASH, "needs bash")
class NoSystemd(Common):
    """bdrv's systemctl is there, but busybox init is PID 1."""

    def setUp(self):
        super().setUp()
        exe(self.bin / "systemctl", f"#!/bin/sh\necho \"systemctl $*\" >>{self.log}\necho bad.service\n")
        # Even were systemd PID 1 (is_systemd_booted), Puppy is Puppy.
        (self.t / "pid1").mkdir()
        (self.t / "pid1" / "comm").write_text("systemd\n")
        self.sd = f'PID1="{self.t}/pid1"\n{function(COMMON, "pid1_name")}{function(COMMON, "is_systemd_booted")}'

    def test_failed_units_and_snapshotters(self):
        r = self.bash(self.common("failed_units", "hold_snapshotters", pre="SNAPSHOTTERS=snapper-timeline\n" + self.sd)
                      + "failed_units\nhold_snapshotters\n")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertEqual(self.logged(), [])

    def test_elsewhere_as_before(self):
        r = self.bash(self.common("failed_units", pupstate=None, pre=self.sd) + "failed_units")
        self.assertEqual(r.stdout, "bad.service\n", r.stderr)

    def settled(self, script):
        return self.bash(self.common("system_settled", pre='RC_M=/nonexistent RC_D_RC=/nonexistent PCLINUXOS_RELEASE=/nonexistent')
                         + f"{script}\nsystem_settled")

    def test_waits_for_rc_services(self):
        r = self.settled(f'sleep() {{ echo x >>"{self.t}/slept"; }}\npuppy_rc_running() {{ [[ ! -e "{self.t}/slept" ]]; }}')
        self.assertEqual((r.returncode, r.stdout), (0, "rc.services-finished\n"), r.stderr)
        self.assertEqual(self.logged(), [])

    def test_gives_up(self):
        r = self.settled("sleep() { :; }\npuppy_rc_running() { true; }")
        self.assertEqual((r.returncode, r.stdout), (1, "unknown\n"), r.stderr)

    def test_verify_takes_the_state(self):
        r = self.bash(f'{function(VERIFY, "boot_finished")}\nboot_finished rc.services-finished 0 && ! boot_finished unknown 1\n')
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    @unittest.skipUnless(Path("/proc/self/cmdline").exists(), "needs /proc and GNU grep")
    def test_the_pattern(self):
        for name in ("rc.sysinit", "rc.services", "rc.servicesX"):
            exe(self.t / name, "#!/bin/bash\nsleep 3\n")
        rc = f"{self.t}/rc.sysinit {self.t}/rc.services"
        ask = f'PUPPY_RC="{rc}"\n{function(COMMON, "puppy_rc_running")}\nsleep 1\nif puppy_rc_running; then echo yes; else echo no; fi\n'
        for name, want in (("rc.sysinit", "yes"), ("rc.services", "yes"), ("rc.servicesX", "no"), (None, "no")):
            p = subprocess.Popen([str(self.t / name), "start"]) if name else None
            r = self.bash(ask)
            if p:
                p.wait()
            self.assertEqual(r.stdout.strip(), want, name)


@unittest.skipUnless(BASH, "needs bash")
class Tree(Common):
    """The tree on a private tmpfs, never in the save layer's /run."""

    def fakes(self, scratch=(), mounted=()):
        # findmnt -M DIR says bs1-scratch for the dirs in SCRATCH; findmnt
        # PATH is true for those and MOUNTED; a listing of every mount is
        # empty.
        scratch = " ".join(str(s) for s in scratch)
        mounted = " ".join(str(s) for s in mounted)
        exe(self.bin / "findmnt", f"""#!/bin/bash
echo "findmnt $*" >>{self.log}
last=${{@: -1}}
[[ $last == /* ]] || exit 0
for m in {scratch}; do
    if [[ $last == "$m" ]]; then [[ $* == *SOURCE* ]] && echo bs1-scratch; exit 0; fi
done
for m in {mounted}; do [[ $last != "$m" ]] || exit 0; done
exit 1
""")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{self.log}\n")
        exe(self.bin / "umount", f"#!/bin/sh\necho \"umount $*\" >>{self.log}\n")

    def test_scratch_mounted_once(self):
        d = self.t / "run/bs1-src"
        self.fakes()
        r = self.bash(self.common("puppy_scratch") + f'puppy_scratch "{d}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(d.is_dir())
        mounts = [x for x in self.logged() if x.startswith("mount")]
        self.assertEqual(mounts, [f"mount -t tmpfs -o mode=755,size=1m bs1-scratch {d}", f"mount --make-private {d}"])
        self.log.unlink()
        self.fakes(scratch=[d])
        r = self.bash(self.common("puppy_scratch") + f'puppy_scratch "{d}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x for x in self.logged() if x.startswith("mount")], [])

    def test_make_tree(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        self.fakes(mounted=[tree / "initrd/mnt/dev_save"])
        stubs = (f'TREE="{tree}"\nRO_MOUNTS="{ro}"\n'
                 f'puppy_scratch() {{ echo "scratch $1" >>{self.log}; mkdir -p "$1"; }}\n'
                 f'mount_hints() {{ echo "hints $*" >>{self.log}; }}\nis_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\n'
                 f'internal_mounts() {{ printf "/initrd/mnt/dev_save\\t/initrd/mnt/dev_save\\text4\\n/run/puppy/esp\\t{ro}/run/puppy/esp\\tvfat\\n"; }}')
        r = self.bash(self.common("make_tree", pre=stubs) + "make_tree vda layout.json")
        self.assertEqual(r.returncode, 0, r.stderr)
        log = [x for x in self.logged() if not x.startswith("findmnt")]
        self.assertEqual(log[:3], [f"scratch {ro}", "hints vda layout.json", f"scratch {tree}"])
        self.assertIn(f"mount --bind /initrd/mnt/dev_save {tree}/initrd/mnt/dev_save", log)
        self.assertIn(f"mount --bind {ro}/run/puppy/esp {tree}/run/puppy/esp", log)
        self.assertIn(f"mount -o remount,bind,ro {tree}/run/puppy/esp", log)
        # holt's ESP_AT, in the tree's tmpfs.
        self.assertTrue((tree / "run/puppy/esp").is_dir())
        self.assertTrue((tree / "initrd/mnt/dev_save").is_dir())

    def test_make_tree_needs_the_save_partition(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        self.fakes()
        stubs = (f'TREE="{tree}"\nRO_MOUNTS="{ro}"\npuppy_scratch() {{ mkdir -p "$1"; }}\nmount_hints() {{ :; }}\n'
                 'is_abroot() { return 1; }\nis_steamos() { return 1; }\ninternal_mounts() { :; }')
        r = self.bash(self.common("make_tree", pre=stubs) + "make_tree vda layout.json")
        self.assertEqual(r.returncode, 1)
        self.assertIn("DIE: /initrd/mnt/dev_save (on vda) isn't in the tree", r.stderr)

    def test_drop_tree_takes_the_mount_points_away(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        tree.mkdir(parents=True)
        ro.mkdir()
        self.fakes(scratch=[ro])
        r = self.bash(self.common("drop_tree", pre=f'TREE="{tree}"\nRO_MOUNTS="{ro}"\nsync() {{ :; }}') + "drop_tree")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"umount {ro}", self.logged())
        self.assertFalse(tree.exists())
        # Still mounted (the fake's umount does nothing): left, not removed.
        self.assertTrue(ro.exists())

    def test_drop_tree_elsewhere_leaves_them(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        tree.mkdir(parents=True)
        ro.mkdir()
        self.fakes()
        r = self.bash(self.common("drop_tree", pupstate=None, pre=f'TREE="{tree}"\nRO_MOUNTS="{ro}"\nsync() {{ :; }}') + "drop_tree")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(tree.exists() and ro.exists())

    def test_internal_mounts_from_the_layout(self):
        p = self.t / "layout.json"
        p.write_text(json.dumps(layout()))
        stubs = ('REAL_FS="ext4|vfat|btrfs"\nRO_MOUNTS=/run/bs1-ro\non_disk() { [[ $1 == /dev/vda* ]]; }\n'
                 'is_abroot() { return 1; }\nis_steamos() { return 1; }\nis_sysupdate() { return 1; }')
        r = self.bash(self.common("internal_mounts", pre=stubs) + f'internal_mounts vda "{p}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["/initrd/mnt/dev_save\t/initrd/mnt/dev_save\text4",
                                                 "/run/puppy/esp\t/run/bs1-ro/run/puppy/esp\tvfat"])


class Scripts(unittest.TestCase):
    """bs1-backup's and bs1-verify's Puppy arms, as written."""

    def test_backup(self):
        t = BACKUP.read_text()
        self.assertIn("is_abroot || is_steamos || is_puppy || is_easyos || check_coverage", t)
        self.assertIn("if is_abroot || is_steamos || is_puppy || is_easyos || is_ostree ||", t)
        self.assertRegex(t, r'if is_puppy \|\| is_easyos; then puppy_scratch "\$RO_MOUNTS"; hdr_at=\$RO_MOUNTS; fi\n'
                            r' *hdr=\$\(mktemp -d "\$hdr_at/bs1-hdr\.XXXXXX"\)')
        block = t[t.index("step \"Puppy's ESP, read-only\""):]
        block = block[:block.index("\nfi\n")]
        self.assertLess(block.index('puppy_scratch "$RO_MOUNTS"'), block.index('mount_hints "$disk" "$RUN/layout.json"'))
        self.assertLess(block.index("mount_hints"), block.index('check_coverage "$disk"'))

    def test_verify(self):
        t = VERIFY.read_text()
        self.assertIn('test -d "$PUPPY_SAVE_AT/bko-holt"', t)
        self.assertIn("rc.services-finished", t)

    def test_common_gates(self):
        t = COMMON.read_text()
        self.assertIn("if is_ostree || is_abroot || is_steamos || is_sysupdate || is_puppy || is_easyos || is_overlayroot; then", t)
        self.assertRegex(t, r'(?m)^PUPSTATE=/etc/rc\.d/PUPSTATE$')
        self.assertRegex(t, r'(?m)^PUPPY_SAVE_AT=/initrd/mnt/dev_save$')


@unittest.skipUnless(BASH, "needs bash")
class RestoreWork(Base):
    """bs1-restore: the diff's removals under the save folder's work/,
    which load restores empty, aren't differences; nothing else is taken."""

    def block(self):
        t = RESTORE.read_text()
        a = t.index("# Puppy (docs/design/puppy.md): load restores")
        return t[a:t.index("# A reformatted", a)]

    def run_block(self, lay, diff):
        (self.t / "layout.json").write_text(json.dumps(lay))
        (self.t / "diff.txt").write_text(diff)
        script = f'RUN="{self.t}"\nATTEMPT="{self.t}"\nchanges=5\nsay() {{ echo "SAY: $*"; }}\n{self.block()}echo "changes=$changes"\n'
        return self.bash(script + 'echo "strict: ${strict_left[*]-}"\n')

    DIFF = ('-    "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/work"\n'
            '-    "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/index/x"\n'
            '-    "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/upper/etc/x"\n'
            '-    "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work"\n'
            'M    "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/y"\n')

    def test_work_only(self):
        r = self.run_block(layout(), self.DIFF)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("changes=3", r.stdout)
        self.assertIn("2 of the diff's removals", r.stdout)
        # Nor for the strict comparison: what is under work/, not work/ itself.
        self.assertIn("\nstrict: --without initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/ overlayfs's scratch, ", r.stdout)

    def test_not_puppy(self):
        r = self.run_block({"storage": {}, "boot": {}}, self.DIFF)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("changes=5\nstrict: \n", r.stdout)


@unittest.skipUnless(BASH, "needs bash")
class AdoptCheck(Base):
    """bs1-adopt's puppy_check: checks puppy-bootstrap.sh's setup, changes
    nothing, and names what isn't so."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive"
        (self.here / "bin").mkdir(parents=True)
        (self.here / "keys").mkdir()
        exe(self.here / "bin/bko-holt", "#!/bin/sh\necho bko-holt 1.0\n")
        (self.here / "bs1-common").write_text(f'puppy_mode() {{ cat "{t}/mode"; }}\n')
        (t / "mode").write_text("12\n")
        for d in ("etc/ssh", "etc/init.d", "root/.ssh", "proc"):
            (t / d).mkdir(parents=True)
        (self.here / "keys/authorized_keys").write_text("ssh-ed25519 AAAA drive\n")
        (t / "root/.ssh/authorized_keys").write_text("ssh-ed25519 OTHER x\nssh-ed25519 AAAA drive\n")
        for k in ("ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (self.here / "keys" / k).write_text(k)
            (t / "etc/ssh" / k).write_text(k)
        (t / "etc/hostname").write_text("pup\n")
        (t / "proc/hostname").write_text("pup\n")
        (t / "etc/hosts.allow").write_text("ALL: LOCAL\nsshd: ALL\n")
        exe(t / "etc/init.d/rc.firewall-backshot1", "#!/bin/sh\n")
        (t / "etc/init.d/ssh").write_text("")
        exe(self.bin / "sshd", "#!/bin/sh\n[ \"$1\" = -T ] && printf 'PermitRootLogin without-password\\npasswordauthentication no\\n'\nexit 0\n")
        exe(self.bin / "iptables", f"#!/bin/sh\necho \"iptables $*\" >>{self.log}\n")
        for tool in ("findmnt", "lsblk", "sfdisk", "blkid", "dpkg-query", "efibootmgr"):
            exe(self.bin / tool, "#!/bin/sh\n")

    def test_a_former_name(self):
        for conf, rc in (("SOURCE_HOST=a100 FORMER_NAMES=pup", 0), ("SOURCE_HOST=a100 FORMER_NAMES=", 1)):
            r = self.check(conf=conf)
            self.assertEqual(r.returncode, rc, r.stderr)

    def check(self, running="sshd avahi-daemon", conf=""):
        t = self.t
        kernel = ("/proc/sys/kernel/hostname", f"{t}/proc/hostname")
        lib = function(ADOPT, "host_name_ours", [kernel, ("/etc/hostname", f"{t}/etc/hostname")]) + function(ADOPT, "puppy_check", [
            ("/root/", f"{t}/root/"), kernel, ("/etc/ssh/", f"{t}/etc/ssh/"),
            ("/etc/init.d/ssh", f"{t}/etc/init.d/ssh"), ("/etc/init.d/avahi-daemon", f"{t}/etc/init.d/avahi-daemon"),
            ("/sys/firmware/efi", f"{t}/nonexistent")])
        script = (f'here="{self.here}"\nkeys="{self.here}/keys"\nSOURCE_HOST=pup\n{conf}\n'
                  f'PUPPY_START="{t}/etc/init.d/rc.firewall-backshot1"\nPUPPY_HOSTS_ALLOW="{t}/etc/hosts.allow"\n'
                  f'running() {{ [[ " {running} " == *" $1 "* ]]; }}\n{lib}\npuppy_check')
        return self.bash(script)

    def test_as_bootstrap_leaves_it(self):
        r = self.check()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("ok    PUPMODE is 12", r.stdout)
        self.assertIn("ok    sshd -T: root by key only, no passwords", r.stdout)
        self.assertIn("iptables -C INPUT -p udp --dport 5353 -j ACCEPT", self.logged())
        # Checks only: nothing inserted.
        self.assertFalse(any(" -I " in x or " -A " in x for x in self.logged()))

    def test_what_isnt_so_is_named(self):
        (self.t / "mode").write_text("13\n")
        (self.t / "root/.ssh/authorized_keys").write_text("ssh-ed25519 OTHER x\n")
        exe(self.t / "etc/init.d/ssh", "#!/bin/sh\n")
        r = self.check(running="sshd")
        self.assertEqual(r.returncode, 1, r.stdout)
        fails = re.findall(r"(?m)^bs1-adopt: FAIL  (.*)$", r.stderr)
        self.assertEqual(len(fails), 4, r.stderr)
        self.assertTrue(fails[0].startswith("PUPMODE is 12 (PUPSTATE says 13)"))
        self.assertIn("root's authorized_keys has the drive's keys", fails)
        self.assertTrue(any(f.startswith("Debian's own") for f in fails))
        self.assertTrue(any(f.startswith("avahi-daemon runs") for f in fails))
        self.assertIn("put it right, or install it again", r.stderr)

    def test_password_login_fails(self):
        exe(self.bin / "sshd", "#!/bin/sh\n[ \"$1\" = -T ] && printf 'permitrootlogin yes\\npasswordauthentication yes\\n'\nexit 0\n")
        r = self.check()
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL  sshd -T: root by key only", r.stderr)

    def test_adopt_exits_before_installing(self):
        t = ADOPT.read_text()
        a = t.index('if [[ $puppy == yes ]]; then')
        self.assertLess(a, t.index("install_tools\n", a) if "install_tools\n" in t[a:] else len(t))
        block = t[a:t.index("\nfi\n", a)]
        self.assertIn("puppy_check || exit 1", block)
        self.assertIn("exit 0", block)
        for word in ("pkg_install", "start_service", "set_hostname", "open_firewall", ">>/root/.ssh/authorized_keys"):
            self.assertNotIn(word, block)


if __name__ == "__main__":
    unittest.main()
