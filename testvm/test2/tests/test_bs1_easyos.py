"""BackShot1 on EasyOS (docs/design/easyos.md, "BackShot1 scripts"):
bs1-common's is_easyos (by DISTRO_SPECS, before is_puppy: easy.sfs carries
PUPSTATE too), the working partition's mount (/mnt/NAME, by wkg_uuid= or
PUPSTATE's WKG_DEV), the zram refusal, the layout's working partition, the
tree, the package list, the distro name, the wait for rc.services, and no
systemd; bs1-backup's, bs1-verify's and bs1-restore's EasyOS arms;
bs1-adopt's EasyOS branch (rc.services, easyos_adopt, easyos_check); and
disk_serial, by which bs1-to-stick finds the stick when lsblk has no SERIAL.
bs1-manifest's EasyOS rules are test_bs1_manifest.py's EasyosChurn.  No
root, no EasyOS: each function runs from the script's own text with fakes
for the tools it calls (test_bs1_puppy.py's way)."""

import json
import os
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

SPECS = "DISTRO_NAME='Easy Excalibur'\nDISTRO_NAME_NORMAL='EasyOS'\nDISTRO_VERSION=7.5.3\nDISTRO_BINARY_COMPAT='devuan'\n"
# What the initrd's 15prepare-switch writes (7.5.3, the session on the disk).
PUPSTATE = "PUPMODE=6\nEOSMODE=0\nWKG_UUID='0b6f'\nWKG_DEV='nvme0n1p2'\nWKG_DIR='easyos/'\nEOS_TOP_LEVEL_ZRAM=0\n"
CMDLINE = 'BOOT_IMAGE=/easyos/vmlinuz rw wkg_uuid=0B6F wkg_dir="easyos/" quiet\n'


def layout(at="/mnt/nvme0n1p2", lost_found=False):
    """bko-holt dump's backup_sources and boot.easyos for a live EasyOS
    (holt/src/scenarios/easyos.rs)."""
    return {"storage": {"backup_sources": [
        {"path": at, "from": at, "fstype": "ext4", "source": "/dev/nvme0n1p2"},
        {"path": "/run/easyos/esp", "from": None, "fstype": "vfat", "source": "/dev/nvme0n1p1",
         "mount": {"device": "/dev/nvme0n1p1", "fstype": "vfat", "options": "ro,nodev,nosuid,noexec", "command": None}}]},
        "boot": {"easyos": {"live": True, "wkg_uuid": "0b6f", "wkg_dir": "easyos", "wkg_at": at,
                            "wkg": {"root_lost_found": lost_found, "fsckme_flg": True},
                            "session": {"upper": ".session/session1", "tempwork": ".session/tempwork"}}}}


class Common(Base):
    """A script with bs1-common's EasyOS names and stubs, under set -euo pipefail."""

    def common(self, *names, specs=SPECS, pupstate=PUPSTATE, cmdline=CMDLINE, pre=""):
        for name, text in (("DISTRO_SPECS", specs), ("PUPSTATE", pupstate), ("cmdline", cmdline)):
            p = self.t / name
            if text is not None:
                p.write_text(text)
            elif p.exists():
                p.unlink()
        lib = "".join(function(COMMON, n) for n in names)
        return (f'PUPSTATE="{self.t}/PUPSTATE"\nEASYOS_SPECS="{self.t}/DISTRO_SPECS"\nEASYOS_CMDLINE="{self.t}/cmdline"\n'
                'PUPPY_SAVE_AT=/initrd/mnt/dev_save\nPUPPY_SCRATCH=bs1-scratch\nEASYOS_ESP_AT=/run/easyos/esp\n'
                'die() { echo "DIE: $*" >&2; exit 1; }\nsay() { echo "SAY: $*"; }\nmust() { "$@" || die "this failed: $*"; }\n'
                f'is_ostree() {{ return 1; }}\n{function(COMMON, "is_easyos")}{function(COMMON, "is_puppy")}'
                f'{function(COMMON, "easyos_state")}{function(COMMON, "easyos_arg")}{pre}\n{lib}')

    def blkid(self, dev="/dev/nvme0n1p2"):
        exe(self.bin / "blkid", f'#!/bin/sh\necho "blkid $*" >>{self.log}\n'
                                f'[ "$6" = "UUID=0b6f" ] && echo {dev}\nexit 0\n')


@unittest.skipUnless(BASH, "needs bash")
class Detect(Common):
    def test_by_distro_specs_and_never_puppy(self):
        for specs in (SPECS, 'DISTRO_NAME_NORMAL="EasyOS"\n', "DISTRO_NAME_NORMAL=EasyOS\n"):
            r = self.bash(self.common(specs=specs) + "is_easyos && ! is_puppy && echo yes")
            self.assertEqual(r.stdout, "yes\n", (specs, r.stderr))
        for specs in ("DISTRO_NAME='TrixiePup64 Wayland'\nDISTRO_VERSION='10.0.12'\n", "DISTRO_NAME_NORMAL='EasyOS2'\n", None):
            r = self.bash(self.common(specs=specs) + "is_easyos || is_puppy && echo puppy")
            self.assertEqual(r.stdout, "puppy\n", (specs, r.stderr))

    def test_cmdline_args(self):
        r = self.bash(self.common() + "easyos_arg wkg_uuid; easyos_arg wkg_dir; easyos_arg nothing")
        self.assertEqual(r.stdout, "0B6F\neasyos/\n", r.stderr)

    def test_wkg_at_by_uuid(self):
        self.blkid()
        r = self.bash(self.common("easyos_wkg_at", pupstate="WKG_DEV='sda2'\n") + "easyos_wkg_at")
        self.assertEqual(r.stdout, "/mnt/nvme0n1p2\n", r.stderr)
        # A full probe, no cache, by the lower-case UUID.
        self.assertIn("blkid -c /dev/null -o device -t UUID=0b6f", self.logged())

    def test_wkg_at_by_pupstate(self):
        self.blkid(dev="")
        r = self.bash(self.common("easyos_wkg_at", cmdline="quiet\n") + "easyos_wkg_at")
        self.assertEqual(r.stdout, "/mnt/nvme0n1p2\n", r.stderr)
        r = self.bash(self.common("easyos_wkg_at", cmdline="quiet\n", pupstate="WKG_DEV='../x y'\n") + "easyos_wkg_at || echo none")
        self.assertEqual(r.stdout, "none\n", r.stderr)

    def test_wkg_dir(self):
        r = self.bash(self.common("easyos_wkg_dir") + "easyos_wkg_dir")
        self.assertEqual(r.stdout, "easyos\n", r.stderr)
        r = self.bash(self.common("easyos_wkg_dir", cmdline="quiet\n", pupstate="WKG_DIR='/eos/'\n") + "easyos_wkg_dir")
        self.assertEqual(r.stdout, "eos\n", r.stderr)

    def test_pupstate_read_not_sourced(self):
        r = self.bash(self.common(pupstate="WKG_DEV=sda2; touch $HOME/sourced\n") + "easyos_state WKG_DEV")
        self.assertEqual(r.stdout.strip(), "sda2")
        self.assertFalse((self.t / "sourced").exists())

    def test_root_mount_is_the_working_partition(self):
        self.blkid()
        r = self.bash(self.common("root_mount", "easyos_wkg_at") + "root_mount")
        self.assertEqual(r.stdout, "/mnt/nvme0n1p2\n", r.stderr)
        r = self.bash(self.common("root_mount", "easyos_wkg_at", specs=None) + "root_mount")
        self.assertEqual(r.stdout, "/initrd/mnt/dev_save\n", r.stderr)

    def test_distro_name(self):
        r = self.bash(self.common("distro_name", pre="PUPPY_SPECS=/nonexistent") + "distro_name")
        self.assertEqual(r.stdout, "easyos-7.5.3", r.stderr)
        r = self.bash(self.common("distro_name", specs="DISTRO_NAME_NORMAL='EasyOS'\n", pre="PUPPY_SPECS=/nonexistent")
                      + "distro_name")
        self.assertEqual(r.stdout, "easyos", r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class Session(Common):
    """easyos_session_check: the session written straight to the disk, or
    bko-holt dump's zram refusal."""

    def setUp(self):
        super().setUp()
        self.wkg = self.t / "mnt/nvme0n1p2"
        (self.wkg / "easyos").mkdir(parents=True)
        (self.wkg / "easyos/.zramtl.flg").write_text("0")

    def check(self, upper=None, pupstate=PUPSTATE):
        upper = upper or f"{self.wkg}/easyos/.session/session1"
        exe(self.bin / "findmnt", f"#!/bin/sh\necho 'overlay lowerdir=/easy_ro,upperdir={upper},workdir=/x/tempwork'\n")
        stubs = f'easyos_wkg_at() {{ echo "{self.wkg}"; }}'
        return self.bash(self.common("easyos_wkg_dir", "easyos_session_check", pupstate=pupstate, pre=stubs)
                         + "easyos_session_check && echo ok")

    def test_on_the_disk(self):
        r = self.check()
        self.assertEqual(r.stdout, "ok\n", r.stderr)

    def test_zram_flag(self):
        (self.wkg / "easyos/.zramtl.flg").write_text("1")
        r = self.check()
        self.assertEqual(r.returncode, 1)
        self.assertIn("EasyOS: the session is in zram (easyos/.zramtl.flg says \"1\"", r.stdout)
        self.assertIn("Write 0 to easyos/.zramtl.flg", r.stdout)

    def test_no_flag_is_zram(self):
        (self.wkg / "easyos/.zramtl.flg").unlink()
        r = self.check()
        self.assertEqual(r.returncode, 1)
        self.assertIn("the session is in zram", r.stdout)

    def test_top_level_zram_and_eosmode(self):
        for st in (PUPSTATE.replace("EOS_TOP_LEVEL_ZRAM=0", "EOS_TOP_LEVEL_ZRAM=1"), PUPSTATE.replace("EOSMODE=0", "EOSMODE=2"),
                   PUPSTATE.replace("EOSMODE=0", "EOSMODE=3")):
            r = self.check(pupstate=st)
            self.assertEqual(r.returncode, 1, st)
            self.assertIn("the session is in zram", r.stdout)
        r = self.check(pupstate=PUPSTATE.replace("EOSMODE=0", "EOSMODE=1"))
        self.assertEqual(r.stdout, "ok\n", r.stderr)

    def test_upper_elsewhere(self):
        r = self.check(upper="/mnt/zram0/.session")
        self.assertEqual(r.returncode, 1)
        self.assertIn("has its upper at /mnt/zram0/.session, not", r.stdout)


@unittest.skipUnless(BASH, "needs bash")
class Layout(Common):
    def run_layout(self, lay):
        p = self.t / "layout.json"
        p.write_text(json.dumps(lay))
        return self.bash(self.common("easyos_layout") + f'easyos_layout "{p}"')

    def test_reads_boot_easyos(self):
        r = self.run_layout(layout())
        self.assertEqual(r.stdout, "/mnt/nvme0n1p2\teasyos\tno\tyes\n", r.stderr)
        r = self.run_layout(layout(at="/mnt/sda2", lost_found=True))
        self.assertEqual(r.stdout, "/mnt/sda2\teasyos\tyes\tyes\n", r.stderr)
        lay = layout()
        del lay["boot"]["easyos"]["wkg"]
        self.assertEqual(self.run_layout(lay).stdout, "/mnt/nvme0n1p2\teasyos\t-\t-\n")
        lay = layout()
        lay["boot"]["easyos"]["wkg_dir"] = ""
        lay["boot"]["easyos"]["wkg"]["fsckme_flg"] = False
        self.assertEqual(self.run_layout(lay).stdout, "/mnt/nvme0n1p2\t.\tno\tno\n")

    def test_nothing_else(self):
        self.assertEqual(self.run_layout({"storage": {}, "boot": {"puppy": {}}}).stdout, "")
        for at, d in (("/mnt/../etc", "easyos"), ("/run/x", "easyos"), ("/mnt/sda2", "../x"), (None, "easyos")):
            lay = layout()
            lay["boot"]["easyos"].update(wkg_at=at, wkg_dir=d)
            self.assertEqual(self.run_layout(lay).stdout, "", (at, d))


@unittest.skipUnless(BASH, "needs bash")
class Packages(Common):
    def test_dpkg_and_the_package_managers_lists(self):
        exe(self.bin / "dpkg-query", "#!/bin/sh\nprintf 'dpkg openssh-server\\t1:10.0\\n'\n")
        pk = self.t / "packages"
        pk.mkdir()
        (pk / "woof-installed-packages").write_text("aaa|1.0|x\n")
        (pk / "user-installed-packages").write_text("zzz|2.0|y\n")
        r = self.bash(self.common("easyos_packages", "package_list", pre=f'EASYOS_PKGS="{pk}"\nis_sysupdate() {{ return 1; }}')
                      + "package_list")
        self.assertEqual(r.returncode, 0, r.stderr)
        # package_list sorts what it is given.
        self.assertEqual(r.stdout.splitlines(), [f"devx: no {pk}/devx-only-installed-packages", "dpkg openssh-server\t1:10.0",
                                                 "user zzz|2.0|y", "woof aaa|1.0|x"])


@unittest.skipUnless(BASH, "needs bash")
class NoSystemd(Common):
    def test_failed_units(self):
        exe(self.bin / "systemctl", f"#!/bin/sh\necho \"systemctl $*\" >>{self.log}\necho bad.service\n")
        r = self.bash(self.common("failed_units") + "failed_units")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertEqual(self.logged(), [])

    def test_waits_for_rc_services(self):
        r = self.bash(self.common("system_settled", pre='RC_M=/nonexistent RC_D_RC=/nonexistent PCLINUXOS_RELEASE=/nonexistent')
                      + f'sleep() {{ echo x >>"{self.t}/slept"; }}\npuppy_rc_running() {{ [[ ! -e "{self.t}/slept" ]]; }}\nsystem_settled')
        self.assertEqual((r.returncode, r.stdout), (0, "rc.services-finished\n"), r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class Tree(Common):
    def fakes(self, mounted=()):
        mounted = " ".join(str(s) for s in mounted)
        exe(self.bin / "findmnt", f"""#!/bin/bash
last=${{@: -1}}
[[ $last == /* ]] || exit 0
for m in {mounted}; do [[ $last != "$m" ]] || exit 0; done
exit 1
""")
        exe(self.bin / "mount", f"#!/bin/sh\necho \"mount $*\" >>{self.log}\n")

    def stubs(self, tree, ro):
        return (f'TREE="{tree}"\nRO_MOUNTS="{ro}"\npuppy_scratch() {{ echo "scratch $1" >>{self.log}; mkdir -p "$1"; }}\n'
                f'mount_hints() {{ echo "hints $*" >>{self.log}; }}\nis_abroot() {{ return 1; }}\nis_steamos() {{ return 1; }}\n'
                f'internal_mounts() {{ printf "/mnt/nvme0n1p2\\t/mnt/nvme0n1p2\\text4\\n/run/easyos/esp\\t{ro}/run/easyos/esp\\tvfat\\n"; }}')

    def test_make_tree(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        p = self.t / "layout.json"
        p.write_text(json.dumps(layout()))
        self.fakes(mounted=[tree / "mnt/nvme0n1p2"])
        r = self.bash(self.common("make_tree", "easyos_layout", pre=self.stubs(tree, ro)) + f'make_tree nvme0n1 "{p}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.logged()
        self.assertEqual(log[:3], [f"scratch {ro}", f"hints nvme0n1 {p}", f"scratch {tree}"])
        self.assertIn(f"mount --bind /mnt/nvme0n1p2 {tree}/mnt/nvme0n1p2", log)
        self.assertIn(f"mount -o remount,bind,ro {tree}/run/easyos/esp", log)
        self.assertTrue((tree / "run/easyos/esp").is_dir())

    def test_make_tree_needs_the_layouts_working_partition(self):
        tree, ro = self.t / "run/bs1-src", self.t / "run/bs1-ro"
        p = self.t / "layout.json"
        # The tree has nvme0n1p2; the layout says sda2 (never assumed).
        p.write_text(json.dumps(layout(at="/mnt/sda2")))
        self.fakes(mounted=[tree / "mnt/nvme0n1p2"])
        r = self.bash(self.common("make_tree", "easyos_layout", pre=self.stubs(tree, ro)) + f'make_tree nvme0n1 "{p}"')
        self.assertEqual(r.returncode, 1)
        self.assertIn("DIE: EasyOS's working partition /mnt/sda2 (on nvme0n1) isn't in the tree", r.stderr)

    def test_internal_mounts_from_the_layout(self):
        p = self.t / "layout.json"
        p.write_text(json.dumps(layout()))
        stubs = ('REAL_FS="ext4|vfat|btrfs"\nRO_MOUNTS=/run/bs1-ro\non_disk() { [[ $1 == /dev/nvme0n1* ]]; }\n'
                 'is_abroot() { return 1; }\nis_steamos() { return 1; }\nis_sysupdate() { return 1; }')
        r = self.bash(self.common("internal_mounts", pre=stubs) + f'internal_mounts nvme0n1 "{p}"')
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), ["/mnt/nvme0n1p2\t/mnt/nvme0n1p2\text4",
                                                 "/run/easyos/esp\t/run/bs1-ro/run/easyos/esp\tvfat"])


class Scripts(unittest.TestCase):
    """bs1-backup's and bs1-verify's EasyOS arms, as written."""

    def test_backup(self):
        t = BACKUP.read_text()
        self.assertIn('if is_easyos; then why=$(easyos_session_check) || die "$why"; fi\non_disk', t)
        self.assertIn("is_abroot || is_steamos || is_puppy || is_easyos || check_coverage", t)
        block = t[t.index("step \"EasyOS's FAT, read-only\""):]
        block = block[:block.index("\nfi\n")]
        self.assertLess(block.index('puppy_scratch "$RO_MOUNTS"'), block.index('mount_hints "$disk" "$RUN/layout.json"'))
        self.assertLess(block.index("mount_hints"), block.index('check_coverage "$disk"'))

    def test_verify(self):
        t = VERIFY.read_text()
        self.assertIn('test -d "$eo_at/bko-holt"', t)
        self.assertIn('test ! -e "$eo_at/lost+found"', t)
        self.assertLess(t.index("if is_easyos; then\n    eo_at=$(root_mount)"), t.index('elif is_puppy; then\n    check "the restore\'s log'))

    def test_common(self):
        t = COMMON.read_text()
        self.assertIn("is_puppy() { [[ -f $PUPSTATE ]] && ! is_easyos; }", t)
        self.assertIn("elif is_easyos; then easyos_packages\n    elif is_puppy; then puppy_packages", t)
        self.assertNotIn("nvme0n1p2", "".join(ln for ln in t.splitlines(True) if not ln.lstrip().startswith("#")))


@unittest.skipUnless(BASH, "needs bash")
class RestoreWork(Common):
    """bs1-restore: the diff's removals under .session/tempwork, which load
    restores empty, aren't differences; a lost+found the source didn't have
    is named."""

    def block(self):
        t = RESTORE.read_text()
        a = t.index("# EasyOS (docs/design/easyos.md): load restores")
        return t[a:t.index("# A reformatted", a)].replace("/mnt/bko-target", str(self.t / "target"))

    def run_block(self, lay, diff):
        (self.t / "layout.json").write_text(json.dumps(lay))
        (self.t / "diff.txt").write_text(diff)
        script = (f'RUN="{self.t}"\nATTEMPT="{self.t}"\nchanges=5\nsay() {{ echo "SAY: $*"; }}\ndie() {{ echo "DIE: $*" >&2; exit 1; }}\n'
                  f'{function(COMMON, "easyos_layout")}{function(COMMON, "easyos_flag_said")}{self.block()}echo "changes=$changes"\n')
        return self.bash(script + 'echo "strict: ${strict_left[*]-}"\n')

    DIFF = ('-    "mnt/nvme0n1p2/easyos/.session/tempwork/work"\n'
            '-    "mnt/nvme0n1p2/easyos/.session/tempwork/index/x"\n'
            '-    "mnt/nvme0n1p2/easyos/.session/session1/etc/x"\n'
            '-    "mnt/nvme0n1p2/easyos/.session/tempwork"\n'
            'M    "mnt/nvme0n1p2/easyos/.session/tempwork/y"\n')

    def test_tempwork_only(self):
        r = self.run_block(layout(), self.DIFF)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("changes=3", r.stdout)
        self.assertIn("2 of the diff's removals are under EasyOS's /mnt/nvme0n1p2/easyos/.session/tempwork/", r.stdout)
        # Nor for the strict comparison: what is under tempwork, not tempwork itself.
        self.assertIn("\nstrict: --without mnt/nvme0n1p2/easyos/.session/tempwork/ overlayfs's work directory, ", r.stdout)

    def test_working_directory_at_the_root(self):
        lay = layout()
        lay["boot"]["easyos"]["wkg_dir"] = ""
        r = self.run_block(lay, '-    "mnt/nvme0n1p2/.session/tempwork/work"\n-    "mnt/nvme0n1p2/easyos/.session/tempwork/work"\n')
        self.assertIn("changes=4", r.stdout)
        self.assertIn("EasyOS's /mnt/nvme0n1p2/.session/tempwork/", r.stdout)
        self.assertIn("\nstrict: --without mnt/nvme0n1p2/.session/tempwork/ ", r.stdout)

    def test_the_layouts_path(self):
        r = self.run_block(layout(at="/mnt/sda2"), self.DIFF)
        self.assertIn("changes=5", r.stdout)

    def test_not_easyos(self):
        r = self.run_block({"storage": {}, "boot": {}}, self.DIFF)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("changes=5", r.stdout)

    FLAGS = ('-    "mnt/nvme0n1p2/easyos/.fsckme.flg"\n'
             'M    "mnt/nvme0n1p2/easyos/.XLOADED"\n')

    def load_log(self, *lines, at="mnt/nvme0n1p2"):
        d = self.t / "target" / at / "bko-holt"
        d.mkdir(parents=True, exist_ok=True)
        # The command's own text is in the log too, with $s$n for the path.
        (d / "load.log").write_text('sh -c \'...echo "easyos: running flag $s$n removed, as rc.shutdown removes it"\'\n'
                                    + "".join(f"{x}\n" for x in lines))

    def test_running_flags_reset_by_load(self):
        """Load's reset of a running EasyOS's flags (its log says so): the
        diff's .fsckme.flg removed and .XLOADED changed aren't differences."""
        self.load_log("easyos: running flag easyos/.fsckme.flg removed, as rc.shutdown removes it (the restored first boot runs no e2fsck)",
                      "easyos: running flag easyos/.XLOADED true written false, as xwin writes it when X exits cleanly")
        r = self.run_block(layout(), self.FLAGS)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("changes=3", r.stdout)
        self.assertIn("EasyOS's running flag /mnt/nvme0n1p2/easyos/.fsckme.flg: removed by load", r.stdout)
        self.assertIn("EasyOS's running flag /mnt/nvme0n1p2/easyos/.XLOADED: true written false by load", r.stdout)
        self.assertRegex(r.stdout, r"\nstrict: --without mnt/nvme0n1p2/easyos/\.fsckme\.flg a .* --without mnt/nvme0n1p2/easyos/\.XLOADED a ")

    def test_running_flags_only_where_the_log_says(self):
        # No such line (an older bko-holt; the command's own text doesn't count).
        self.load_log()
        r = self.run_block(layout(), self.FLAGS)
        self.assertIn("changes=5", r.stdout)
        self.assertNotIn("running flag", r.stdout)
        # Only .XLOADED said: only it.
        self.load_log("easyos: running flag easyos/.XLOADED true written false, as xwin writes it")
        r = self.run_block(layout(), self.FLAGS)
        self.assertIn("changes=4", r.stdout)
        # Other lines of the diff (the flag changed, not removed; another
        # directory's): counted.
        self.load_log("easyos: running flag easyos/.fsckme.flg removed", "easyos: running flag easyos/.XLOADED true written false")
        r = self.run_block(layout(), 'M    "mnt/nvme0n1p2/easyos/.fsckme.flg"\n-    "mnt/nvme0n1p2/other/.XLOADED"\n')
        self.assertIn("changes=5", r.stdout)
        # The working directory at the partition's root.
        lay = layout()
        lay["boot"]["easyos"]["wkg_dir"] = ""
        self.load_log("easyos: running flag .fsckme.flg removed")
        r = self.run_block(lay, '-    "mnt/nvme0n1p2/.fsckme.flg"\n')
        self.assertIn("changes=4", r.stdout)

    def test_lost_found(self):
        (self.t / "target/mnt/nvme0n1p2/lost+found").mkdir(parents=True)
        r = self.run_block(layout(), "")
        self.assertEqual(r.returncode, 1)
        self.assertIn("DIE: EasyOS: the restored working partition has a lost+found", r.stderr)
        r = self.run_block(layout(lost_found=True), "")
        self.assertEqual(r.returncode, 0, r.stderr)


@unittest.skipUnless(BASH, "needs bash")
class Adopt(Base):
    """bs1-adopt's EasyOS branch: rc.services, never sysv; easyos_adopt puts
    back the keys, the host key and the start script's mode bits only where
    they aren't so; easyos_check names what isn't as easyos-bootstrap.sh
    leaves it."""

    def setUp(self):
        super().setUp()
        t = self.t
        self.here = t / "drive"
        (self.here / "bin").mkdir(parents=True)
        (self.here / "keys").mkdir()
        exe(self.here / "bin/bko-holt", "#!/bin/sh\necho bko-holt 1.0\n")
        (self.here / "bs1-common").write_text(f'easyos_session_check() {{ cat "{t}/session"; [ ! -s "{t}/session" ]; }}\n'
                                              f'easyos_wkg_at() {{ echo "{t}/wkg"; }}\n')
        (t / "session").write_text("")
        for d in ("etc/ssh", "etc/init.d", "root/.ssh", "proc", "wkg"):
            (t / d).mkdir(parents=True)
        (self.here / "keys/authorized_keys").write_text("ssh-ed25519 AAAA drive\n")
        (t / "root/.ssh/authorized_keys").write_text("ssh-ed25519 OTHER x\nssh-ed25519 AAAA drive\n")
        for k in ("ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (self.here / "keys" / k).write_text(k)
            (t / "etc/ssh" / k).write_text(k)
        (t / "etc/hostname").write_text("easy")
        (t / "proc/hostname").write_text("easy\n")
        (t / "etc/hosts.allow").write_text("sshd: ALL\n")
        exe(t / "etc/init.d/sshd-backshot1", f"#!/bin/sh\necho \"sshd-backshot1 $*\" >>{self.log}\n")
        (t / "etc/init.d/sshd").write_text("")
        exe(self.bin / "sshd", "#!/bin/sh\n[ \"$1\" = -T ] && printf 'permitrootlogin prohibit-password\\npasswordauthentication no\\n'\nexit 0\n")
        exe(self.bin / "findmnt", f"#!/bin/sh\n[ \"$*\" = \"-rn {t}/wkg\" ]\n")
        for tool in ("python3", "lsblk", "sfdisk", "blkid", "dpkg-query", "modprobe"):
            exe(self.bin / tool, "#!/bin/sh\n")

    MOVES = None

    def lib(self, name):
        t = self.t
        moves = [("/root/", f"{t}/root/"), ("/proc/sys/kernel/hostname", f"{t}/proc/hostname"),
                 ("/etc/hostname", f"{t}/etc/hostname"), ("/etc/ssh/", f"{t}/etc/ssh/"), ("/etc/init.d/", f"{t}/etc/init.d/"),
                 ("/sys/firmware/efi", f"{t}/nonexistent")]
        body = function(ADOPT, name)
        for old, new in moves:
            body = body.replace(old, new)
        return body

    def named(self, etc, kernel, **conf):
        """easyos_check with those two names, and the conf's: what failed."""
        (self.t / "etc/hostname").write_text(etc)
        (self.t / "proc/hostname").write_text(kernel + "\n")
        sets = "".join(f"{k}='{v}'\n" for k, v in conf.items())
        r = self.bash(self.script(sets + "easyos_check"))
        return r.returncode, re.findall(r"(?m)^bs1-adopt: FAIL  (.*)$", r.stderr)

    def test_a_former_name(self):
        # A backup from before the testbed was renamed: easyos_adopt never
        # sets the name, so refusing it would be for good.
        conf = {"SOURCE_HOST": "a100", "FORMER_NAMES": "thinkpad old"}
        for name in ("a100", "thinkpad", "old"):
            self.assertEqual(self.named(name, name, **conf), (0, []), name)
        self.assertEqual(self.named("thinkpad\n", "thinkpad.local", **conf), (0, []))
        for etc, kernel in (("x13", "x13"), ("a100", "thinkpad"), ("", "")):
            rc, fails = self.named(etc, kernel, **conf)
            self.assertEqual((rc, len(fails)), (1, 1), (etc, kernel, fails))
            self.assertIn("the host name is a100, or the former thinkpad old", fails[0])
        self.assertEqual(self.named("thinkpad", "thinkpad", SOURCE_HOST="a100", FORMER_NAMES="")[0], 1)

    def script(self, call, running="sshd"):
        t = self.t
        start = function(ADOPT, "start_service").replace("/etc/init.d/", f"{t}/etc/init.d/")
        return (f'here="{self.here}"\nkeys="{self.here}/keys"\nSOURCE_HOST=easy\ninit=rc.services\n'
                f'EASYOS_START=sshd-backshot1\nEASYOS_IMAGE_SSHD="{t}/etc/init.d/sshd"\nEASYOS_HOSTS_ALLOW="{t}/etc/hosts.allow"\n'
                f'running() {{ [[ " {running} " == *" $1 "* ]]; }}\n{start}{self.lib("host_name_ours")}{self.lib("easyos_adopt")}{self.lib("easyos_check")}\n{call}')

    def test_init_system(self):
        body = function(ADOPT, "init_system")
        for easyos, want in (("yes", "rc.services"), ("no", "sysv")):
            r = self.bash(f'easyos={easyos}\ndistro=devuan\n{body}\ninit_system busybox')
            self.assertEqual(r.stdout.strip(), want, r.stderr)

    def test_as_bootstrap_leaves_it(self):
        r = self.bash(self.script("easyos_adopt && easyos_check"))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("unchanged: the host key", r.stdout)
        self.assertIn("ok    sshd -T: root by key only, no passwords", r.stdout)
        self.assertIn(f"ok    the working partition is mounted at {self.t}/wkg", r.stdout)
        # Nothing restarted, nothing added.
        self.assertEqual(self.logged(), [])
        self.assertEqual((self.t / "root/.ssh/authorized_keys").read_text(), "ssh-ed25519 OTHER x\nssh-ed25519 AAAA drive\n")

    def test_puts_back_the_keys_and_restarts(self):
        (self.t / "root/.ssh/authorized_keys").write_text("ssh-ed25519 OTHER x\n")
        (self.t / "etc/ssh/ssh_host_ed25519_key").write_text("a key of its own")
        (self.t / "etc/init.d/sshd-backshot1").chmod(0o644)
        r = self.bash(self.script("easyos_adopt && easyos_check"))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.t / "root/.ssh/authorized_keys").read_text(), "ssh-ed25519 OTHER x\nssh-ed25519 AAAA drive\n")
        self.assertEqual((self.t / "etc/ssh/ssh_host_ed25519_key").read_text(), "ssh_host_ed25519_key")
        self.assertTrue((self.t / "etc/init.d/sshd-backshot1").stat().st_mode & 0o100)
        self.assertEqual(self.logged(), ["sshd-backshot1 restart"])

    def test_no_start_script(self):
        (self.t / "etc/init.d/sshd-backshot1").unlink()
        r = self.bash(self.script("easyos_adopt"))
        self.assertEqual(r.returncode, 1)
        self.assertIn("install it with that", r.stderr)

    def test_what_isnt_so_is_named(self):
        (self.t / "session").write_text("EasyOS: the session is in zram (easyos/.zramtl.flg says \"1\")")
        exe(self.t / "etc/init.d/sshd", "#!/bin/sh\n")
        (self.t / "etc/hosts.allow").write_text("ALL: LOCAL\n")
        r = self.bash(self.script("easyos_check", running=""))
        self.assertEqual(r.returncode, 1, r.stdout)
        fails = re.findall(r"(?m)^bs1-adopt: FAIL  (.*)$", r.stderr)
        self.assertEqual(len(fails), 4, r.stderr)
        self.assertTrue(fails[0].startswith("the session is written straight to the disk"), fails)
        self.assertIn("the session is in zram", fails[0])
        self.assertTrue(any(f.startswith("TCP wrappers") for f in fails))
        self.assertTrue(any(f.startswith("the image's own") for f in fails))
        self.assertIn("sshd runs", fails)
        self.assertIn("put it right, or install it again", r.stderr)

    def test_adopt_exits_before_installing(self):
        t = ADOPT.read_text()
        a = t.index('if [[ $easyos == yes ]]; then\n    echo "== EasyOS')
        self.assertLess(a, t.index('if [[ $puppy == yes ]]; then'))
        block = t[a:t.index("\nfi\n", a)]
        self.assertIn("easyos_adopt || exit 1", block)
        self.assertIn("easyos_check || exit 1", block)
        self.assertIn("exit 0", block)
        for word in ("pkg_install", "set_hostname", "open_firewall"):
            self.assertNotIn(word, block)


@unittest.skipUnless(BASH, "needs bash")
class FsckLostFound(Common):
    """bs1-common's easyos_fsck_lost_found: e2fsck's lost+found (empty,
    0700, 0:0, one block), not mke2fs's (16 KiB) nor anything else; and
    bs1-verify takes it only when the snapshot carried .fsckme.flg."""

    def run_check(self, stat_out, entries=()):
        lf = self.t / "wkg/lost+found"
        lf.mkdir(parents=True)
        for e in entries:
            (lf / e).write_text("")
        exe(self.bin / "stat", f'#!/bin/sh\n[ "$1" = -f ] && {{ echo 4096; exit 0; }}\necho "{stat_out}"\n')
        return self.bash(self.common("easyos_fsck_lost_found") + f'easyos_fsck_lost_found "{self.t}/wkg" && echo fsck')

    def test_e2fsck_made(self):
        self.assertEqual(self.run_check("700 0 0 4096").stdout, "fsck\n")

    def test_not_e2fsck_made(self):
        for out, entries in (("700 0 0 16384", ()), ("755 0 0 4096", ()), ("700 1000 0 4096", ()), ("700 0 0 4096", ("x",))):
            with self.subTest(out=out, entries=entries):
                self.assertEqual(self.run_check(out, entries).stdout, "")
                import shutil
                shutil.rmtree(self.t / "wkg")

    def test_verify_takes_it_only_with_the_flag(self):
        t = VERIFY.read_text()
        a = t.index("if is_easyos; then\n    eo_at=$(root_mount)")
        block = t[a:t.index("elif is_puppy; then", a)]
        self.assertIn('read -r _ eo_dir eo_lf eo_fsck < <(easyos_layout "$RUN/layout.json")', block)
        self.assertIn('elif [[ ${eo_fsck:-} == yes && -d $eo_at/lost+found', block)
        self.assertLess(block.index('easyos_flag_reset "$eo_at" "${eo_dir:-.}"'), block.index("easyos_fsck_lost_found"))
        self.assertIn('easyos_fsck_lost_found "$eo_at"', block)
        self.assertIn('test ! -e "$eo_at/lost+found"', block)


@unittest.skipUnless(BASH, "needs bash")
class VerifyLostFound(Common):
    """bs1-verify's EasyOS block, run: where load's log says it removed the
    snapshot's running flag (2026-12-12's reset), a lost+found at the
    working partition's root is a failure again; where it doesn't (an
    older bko-holt), e2fsck's is taken, as before."""

    def run_verify(self, log_lines, lost_found, fsck=True):
        at = self.t / "mnt/nvme0n1p2"
        (at / "bko-holt").mkdir(parents=True, exist_ok=True)
        (at / "bko-holt/load.log").write_text("".join(f"{x}\n" for x in log_lines))
        if lost_found:
            (at / "lost+found").mkdir(exist_ok=True)
        lay = layout()
        lay["boot"]["easyos"]["wkg"]["fsckme_flg"] = fsck
        (self.t / "layout.json").write_text(json.dumps(lay))
        exe(self.bin / "stat", '#!/bin/sh\n[ "$1" = -f ] && { echo 4096; exit 0; }\necho "700 0 0 4096"\n')
        t = VERIFY.read_text()
        a = t.index("if is_easyos; then\n    eo_at=$(root_mount)")
        block = t[a:t.index("elif is_puppy; then", a)] + "fi\n"
        lib = "".join(function(COMMON, n) for n in ("easyos_layout", "easyos_flag_said", "easyos_flag_reset", "easyos_fsck_lost_found"))
        script = (f'RUN="{self.t}"\nis_easyos() {{ return 0; }}\nroot_mount() {{ echo "{at}"; }}\n'
                  'easyos_fsck_said() { echo said; }\n'
                  'check() { local d=$1; shift; if "$@"; then echo "PASS $d"; else echo "FAIL $d"; fi; }\n'
                  f'{lib}{block}')
        r = self.bash(script)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    RESET = "easyos: running flag easyos/.fsckme.flg removed, as rc.shutdown removes it (the restored first boot runs no e2fsck)"

    def test_reset_by_load_no_lost_found(self):
        out = self.run_verify([self.RESET], lost_found=False)
        self.assertIn("PASS the working partition's root has no lost+found, as the source's had none (load removed mke2fs's, and the snapshot's running flag", out)
        out = self.run_verify([self.RESET], lost_found=True)
        self.assertIn("FAIL the working partition's root has no lost+found", out)
        self.assertNotIn("e2fsck's, made at the restored first boot", out)

    def test_older_restore_takes_e2fscks(self):
        out = self.run_verify(['echo "easyos: running flag $s$n removed"'], lost_found=True)
        self.assertIn("PASS the working partition's lost+found is e2fsck's", out)
        # No flag in the snapshot: none, whatever the log.
        out = self.run_verify([], lost_found=True, fsck=False)
        self.assertIn("FAIL the working partition's root has no lost+found, as the source's had none (load removes mke2fs's)", out)


@unittest.skipUnless(BASH, "needs bash")
class StickSerial(Base):
    """bs1-common's disk_serial, which bs1-to-stick matches STICK_SERIAL
    against: lsblk's SERIAL where it has one; else, as udev's usb_id makes
    ID_SERIAL_SHORT, the iSerial of the USB device the disk hangs from
    (EasyOS 7.5.3 on the A100: lsblk's SERIAL empty, the SCSI device's
    serial unreadable).  A fake sysfs tree of the A100's stick."""

    USB = "devices/pci0000:00/0000:00:14.0/usb1"
    STICK = USB + "/1-4/1-4.1"
    SCSI = STICK + "/1-4.1:1.0/host0/target0:0:0/0:0:0:0"

    def setUp(self):
        super().setUp()
        self.sys = (self.t / "sys").resolve()
        for d, files in ((self.USB, {"idVendor": "1d6b", "idProduct": "0002", "serial": "0000:00:14.0"}),
                         (self.USB + "/1-4", {"idVendor": "05e3", "idProduct": "0610"}),
                         (self.STICK, {"idVendor": "0bda", "idProduct": "9210", "serial": "FC27186B4E209"}),
                         (self.SCSI, {"vendor": "Realtek", "serial": "nothing"}),
                         ("devices/pci0000:00/0000:00:1d.0/nvme/nvme0/nvme0n1", {}),
                         ("devices/pci0000:00/0000:00:1d.0", {"vendor": "0x144d", "device": "0xa80a"})):
            (self.sys / d).mkdir(parents=True, exist_ok=True)
            for name, text in files.items():
                (self.sys / d / name).write_text(text + "\n")
        (self.sys / "block/sda").mkdir(parents=True)
        (self.sys / "block/sda/device").symlink_to(self.sys / self.SCSI)
        (self.sys / "block/nvme0n1").mkdir(parents=True)
        (self.sys / "block/nvme0n1/device").symlink_to(self.sys / "devices/pci0000:00/0000:00:1d.0/nvme/nvme0")
        self.lsblk("")

    def lsblk(self, serial):
        exe(self.bin / "lsblk", f'#!/bin/sh\necho "lsblk $*" >>{self.log}\nprintf "%s\\n" "{serial}"\n')

    def serial(self, disk="sda"):
        r = self.bash(f'DISK_SYS="{self.sys}"\n{function(COMMON, "disk_serial")}disk_serial {disk}')
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def stick_serial(self, text):
        (self.sys / self.STICK / "serial").write_bytes(text)

    def test_lsblk_first(self):
        self.lsblk("  SN 1 ")
        self.assertEqual(self.serial(), "SN1\n")
        self.assertEqual(self.logged(), ["lsblk -dno SERIAL /dev/sda"])

    def test_the_usb_devices_iserial(self):
        self.assertEqual(self.serial(), "FC27186B4E209\n")

    def test_as_usb_id_makes_it(self):
        for text, want in ((b"  AB  CD 9 \n", "AB_CD_9"), (b"ab/c$d#+.:=@_-\n", "ab_c_d#+.:=@_-"), (b"a\x7fb\n", "a_b"),
                           (b"AB,CD\n", ""), (b"AB\tCD\n", ""), (b"AB\xc3\xa9\n", ""), (b"\n", ""), (b"   \n", "")):
            with self.subTest(text=text):
                self.stick_serial(text)
                self.assertEqual(self.serial(), want + "\n")

    def test_only_the_nearest_usb_device(self):
        (self.sys / self.STICK / "serial").unlink()
        self.assertEqual(self.serial(), "\n")
        if os.geteuid() != 0:
            self.stick_serial(b"FC27186B4E209\n")
            os.chmod(self.sys / self.STICK / "serial", 0)
            self.assertEqual(self.serial(), "\n")

    def test_not_a_usb_disk(self):
        self.assertEqual(self.serial("nvme0n1"), "\n")
        self.assertEqual(self.serial("sdz"), "\n")

    def test_to_stick_matches_by_it(self):
        t = (BS1 / "bs1-to-stick").read_text()
        self.assertNotIn("lsblk -dno SERIAL", t)
        self.assertIn("\nfind_stick\n", t)
        t = (BS1 / "bs1-common").read_text()
        self.assertIn('serial=$(disk_serial "$1")', t)
        self.assertIn('[[ -n $d && $(disk_serial "$d") == "$STICK_SERIAL" ]] || continue', t)


class Qemu(Base):
    """bs1-qemu.py on the easyos guest: no avahi-daemon to wait for (reached
    by its address, said so), and the restored boot's disk found through
    the working partition, / being an overlay."""

    def consts(self):
        src = (BS1 / "bs1-qemu.py").read_text()
        ns = {}
        exec(src[src.index("EASYOS_PROBE = "):src.index("# Points GRUB")], ns)
        return src, ns

    def fake(self, specs):
        (self.t / "etc/rc.d").mkdir(parents=True, exist_ok=True)
        (self.t / "etc/DISTRO_SPECS").write_text(specs)
        (self.t / "etc/rc.d/PUPSTATE").write_text(PUPSTATE)

    def sh(self, cmd):
        return subprocess.run(["sh", "-c", cmd.replace("/etc/", f"{self.t}/etc/")], capture_output=True, text=True)

    def test_probe_and_root(self):
        _, ns = self.consts()
        self.fake(SPECS)
        self.assertEqual(self.sh(ns["EASYOS_PROBE"]).stdout, "easyos-system\n")
        self.assertEqual(self.sh("r=/; " + ns["EASYOS_ROOT"] + "echo $r").stdout, "/mnt/nvme0n1p2\n")
        self.fake("DISTRO_NAME='TrixiePup64 Wayland'\n")
        self.assertEqual(self.sh(ns["EASYOS_PROBE"]).stdout, "")
        self.assertEqual(self.sh("r=/; " + ns["EASYOS_ROOT"] + "echo $r").stdout, "/\n")

    def test_no_avahi_check_on_easyos(self):
        src, _ = self.consts()
        self.assertIn('if easyos:\n        print("  (no mDNS: EasyOS has no avahi-daemon', src)
        self.assertIn('else:\n        check(mdns_up(), "avahi-daemon is running")', src)
        self.assertIn('else:\n                check(mdns_up(), "avahi-daemon comes up at boot")', src)
        self.assertIn('{EASYOS_ROOT}findmnt -no FSTYPE $r', src)


if __name__ == "__main__":
    unittest.main()
