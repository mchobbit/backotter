"""What vm-mount and ht1.sh do for MX 25.4's private guest mx254luks alone (docs/design/mx.md,
"HoltTest"): fstab's LUKS volumes by the names the guest's crypttab gives them, every mount of
fstab's or a failed run, the ESP's FAT time option from the source's dump, and /home in both fsmeta
records.  HoltTest1's run mxl1 had /home, a LUKS volume of its own, on neither side, and only
vm-mount's logs said so.  vm-mount's own lines, over stand-ins for the devices and the mounts.  No
VM, no root, no host."""

import importlib.util
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
import unittest.mock
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path.insert(0, str(TESTS.parent))

from t2lib import keys  # noqa: E402

VM_MOUNT = (TESTVM / "vm-mount").read_text()
HT1 = (TESTVM / "holttest1d/ht1.sh").read_text()
GUEST = "mx254luks"

ROOT, HOME = "c2b41815-a61c-4a15-b022-c597a73afd5a", "81f2ca39-fe73-4805-81e3-362852d1f0ea"
BOOT, ESP = "c7e0167e-045d-4460-8ff8-afa22f901778", "63C5-252D"
OPTIONS = "luks,keyscript=decrypt_keyctl,no-read-workqueue,no-write-workqueue,discard"
FSTAB = f"""# Pluggable devices are handled by uDev, they are not in fstab
/dev/mapper/luks-{ROOT} / ext4 noatime,lazytime 1 1
UUID={BOOT} /boot ext4 noatime,lazytime 1 1
UUID={ESP} /boot/efi vfat noatime,lazytime,dmask=0002,fmask=0113,iocharset=ascii,utf8 0 0
/dev/mapper/luks-{HOME} /home ext4 noatime,lazytime 1 0
/swap/swap swap swap defaults 0 0
"""


def crypttab(*pairs):
    return "# <target name> <source device> <key file> <options>\n" + "".join(f"{n} {d} none {OPTIONS}\n" for n, d in pairs)


CRYPTTAB = crypttab((f"luks-{ROOT}", f"UUID={ROOT}"), (f"luks-{HOME}", f"UUID={HOME}"))


def function(text, name):
    m = re.search(rf"^{re.escape(name)}\(\) {{\n.*?^}}\n", text, re.M | re.S)
    assert m, f"no function {name}"
    return m.group(0)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


class Case(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)


@unittest.skipUnless(sys.platform.startswith("linux"), "vm-mount runs on Linux hosts (bash 4)")
class Mounts(Case):
    """vm-mount's fstab part: its own lines, resolve and guest_file, over a table for blkid."""

    # What blkid says: the four partitions, and what the two volumes hold.
    TAGS = {
        "/dev/nbd0p1": {"TYPE": "vfat", "UUID": ESP, "PARTUUID": "p1-guid"},
        "/dev/nbd0p2": {"TYPE": "ext4", "UUID": BOOT, "PARTUUID": "p2-guid"},
        "/dev/nbd0p3": {"TYPE": "crypto_LUKS", "UUID": ROOT, "PARTUUID": "p3-guid"},
        "/dev/nbd0p4": {"TYPE": "crypto_LUKS", "UUID": HOME, "PARTUUID": "p4-guid"},
        "/dev/mapper/vm-mount-PID-nbd0p3": {"TYPE": "ext4", "UUID": "root-fs"},
        "/dev/mapper/vm-mount-PID-nbd0p4": {"TYPE": "ext4", "UUID": "home-fs"},
    }

    def mount(self, fstab=FSTAB, crypt=CRYPTTAB, parts=None, crypttab_on=True, **env):
        """(exit status, {target: (device, options)} in the order mounted, stderr)."""
        mp = self.t / "mp"
        shutil.rmtree(mp, ignore_errors=True)
        (mp / "etc").mkdir(parents=True)
        (mp / "etc/fstab").write_text(fstab)
        if crypt is not None:
            (mp / "etc/crypttab").write_text(crypt)
        (self.t / "tags").write_text("".join(f"{d} {k} {v}\n" for d, tags in self.TAGS.items() for k, v in tags.items()))
        log = self.t / "mounted"
        log.write_text("")
        part = VM_MOUNT[VM_MOUNT.index("root_spec=$(awk "):VM_MOUNT.index("if [[ -n $deepin ]]; then\n    for t in persistent")]
        lines = [next(x for x in VM_MOUNT.splitlines() if x.startswith(f"{n}() {{")) for n in ("fstab_line", "subvol_opts", "die")]
        script = "\n".join([
            "set -euo pipefail",
            f"mp={mp} fstab_file={mp}/etc/fstab legacy_root= ostree_dep= TAGS={self.t}/tags LOG={log}",
            "root=/dev/mapper/vm-mount-$$-nbd0p3",
            f"parts=({' '.join(parts or self.TAGS)})", 'parts=("${parts[@]//PID/$$}")',
            "declare -A lvdev=() raid_uuid=()",
            *lines, function(VM_MOUNT, "resolve"), function(VM_MOUNT, "guest_file"),
            'undo() { echo "undone" >>"$LOG"; }', "trap 'undo; die \"failed\"' ERR",
            # blkid -s TAG -o value DEVICE
            'blkid() { local d=${@: -1}; awk -v d="${d//-$$-/-PID-}" -v k="$2" \'$1 == d && $2 == k { print $3; f = 1 } END { exit !f }\' "$TAGS"; }',
            'mount_fs() { echo "${2#"$mp"} ${1//-$$-/-PID-} $3" >>"$LOG"; }',
            'mountpoint() { [[ $2 == "$mp/" ]] || grep -q "^${2#"$mp"} " "$LOG"; }',    # (/ is mounted by then)
            part, "exit 0"])
        env = {**{k: v for k, v in os.environ.items() if not k.startswith("VM_MOUNT_")}, **env}
        if crypttab_on:
            env["VM_MOUNT_CRYPTTAB"] = "1"
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env, timeout=60)
        got = log.read_text().splitlines()
        self.undone = "undone" in got
        return r.returncode, {x.split(" ")[0]: tuple(x.split(" ")[1:]) for x in got if x != "undone"}, r.stderr

    def fails(self, why, **kw):
        rc, _, err = self.mount(**kw)
        self.assertEqual((rc, self.undone), (1, True), err)
        self.assertIn(why, err)
        return err

    def test_home_by_the_name_crypttab_gives_its_volume(self):
        rc, got, err = self.mount(VM_MOUNT_FAT_OPTS="time_offset=60")
        self.assertEqual((rc, err, self.undone), (0, "", False))
        self.assertEqual(got, {"/boot": ("/dev/nbd0p2", ""), "/home": ("/dev/mapper/vm-mount-PID-nbd0p4", ""),
                               "/boot/efi": ("/dev/nbd0p1", "time_offset=60")})
        self.assertEqual(list(got)[-1], "/boot/efi")    # after /boot, as ever

    def test_without_the_variable_nothing_changes(self):
        # A Test2 cell's run: vm-mount as it was, /home left out with its line, the FAT option alone taken for nothing.
        rc, got, err = self.mount(crypttab_on=False, VM_MOUNT_FAT_OPTS="time_offset=60")
        self.assertEqual((rc, self.undone), (0, False), err)
        self.assertEqual(got, {"/boot": ("/dev/nbd0p2", ""), "/boot/efi": ("/dev/nbd0p1", "")})
        self.assertEqual(err, f"vm-mount: skipping /home: /dev/mapper/luks-{HOME} is not on this image\n")
        self.assertEqual(self.mount(crypttab_on=False, crypt=None)[:2], (0, got))

    def test_the_volume_is_the_one_crypttab_names(self):
        # Names that say nothing of the volume, the lines in the other order.
        fstab = FSTAB.replace(f"luks-{HOME}", "one").replace(f"luks-{ROOT}", "two")
        rc, got, err = self.mount(fstab=fstab, crypt=crypttab(("two", f"UUID={ROOT}"), ("one", f"UUID={HOME}")))
        self.assertEqual((rc, got.get("/home")), (0, ("/dev/mapper/vm-mount-PID-nbd0p4", "")), err)
        rc, got, err = self.mount(fstab=fstab, crypt=crypttab(("one", f"UUID={ROOT}"), ("two", f"UUID={HOME}")))
        self.assertEqual((rc, got.get("/home")), (0, ("/dev/mapper/vm-mount-PID-nbd0p3", "")), err)

    def test_other_ways_to_name_the_partition(self):
        for spec in ("PARTUUID=p4-guid", "/dev/disk/by-partuuid/p4-guid", f"/dev/disk/by-uuid/{HOME}"):
            rc, got, err = self.mount(crypt=crypttab((f"luks-{ROOT}", f"UUID={ROOT}"), (f"luks-{HOME}", spec)))
            self.assertEqual((rc, got.get("/home")), (0, ("/dev/mapper/vm-mount-PID-nbd0p4", "")), f"{spec}: {err}")

    def test_a_volume_that_is_not_open_fails(self):
        err = self.fails(f"fstab's /home (/dev/mapper/luks-{HOME}) isn't mounted", parts=[d for d in self.TAGS if d != "/dev/mapper/vm-mount-PID-nbd0p4"])
        self.assertIn(f"crypttab's luks-{HOME}: UUID={HOME} isn't open", err)

    def test_a_volume_that_is_not_on_the_disk_fails(self):
        # The restored disk with another LUKS UUID than its crypttab has.
        err = self.fails("fstab's /home ", crypt=CRYPTTAB.replace(f"UUID={HOME}", f"UUID={HOME[:-1]}b"))
        self.assertIn("is not on this image", err)

    def test_a_volume_crypttab_does_not_name_fails(self):
        self.fails("fstab's /home ", crypt=crypttab((f"luks-{ROOT}", f"UUID={ROOT}")))
        self.fails("fstab's /home ", crypt=CRYPTTAB.replace(f"luks-{HOME} UUID", f"#luks-{HOME} UUID"))
        self.fails("no /etc/crypttab in the guest", crypt=None)

    def test_any_other_mount_left_out_fails(self):
        self.fails("fstab's /boot/efi (UUID=0000-0000) isn't mounted", fstab=FSTAB.replace(ESP, "0000-0000"))
        self.fails("fstab's /srv (LABEL=none) isn't mounted", fstab=FSTAB + "LABEL=none /srv ext4 defaults 0 2\n")

    def test_what_is_never_mounted_is_not_asked_for(self):
        rc, got, err = self.mount(fstab=FSTAB + "LABEL=none /mnt/usb ext4 noauto,user 0 0\nUUID=none none swap sw 0 0\n")
        self.assertEqual((rc, sorted(got)), (0, ["/boot", "/boot/efi", "/home"]), err)

    def test_the_fat_option_is_mount_options_only(self):
        for bad in ("time_offset=60 /etc", "tz=UTC;id", "$(id)", "a\nb"):
            self.fails("not mount options", VM_MOUNT_FAT_OPTS=bad)
        self.assertEqual(self.mount(VM_MOUNT_FAT_OPTS="")[1]["/boot/efi"], ("/dev/nbd0p1", ""))


def dump(tz=-60, options="rw,noatime", super_options="rw,lazytime,fmask=0113,dmask=0002,utf8", esp=True, **more):
    mounts = [{"target": "/", "fstype": "ext4", "options": "rw,noatime"}]
    if esp:
        mounts.append({"target": "/boot/efi", "fstype": "vfat", "options": options, "super_options": super_options})
    return {"storage": {"mounts": mounts, "sys_tz_minuteswest": tz, **more}}


@unittest.skipUnless(sys.platform.startswith("linux"), "ht1.sh runs on Linux hosts (bash 4)")
class Run(Case):
    """ht1.sh's functions for the guest, and what its phases make of a mount that fails."""

    PRE = ('say() { echo "$*"; }\nok() { say "PASS $*"; }\nbad() { say "FAIL $*"; fails=$((fails + 1)); }\nfails=0\n')

    def setUp(self):
        super().setUp()
        self.r = self.t / "run"
        for d in ("dumps", "logs", "tmp", "share"):
            (self.r / d).mkdir(parents=True)

    def sh(self, call, *names, guest=GUEST, pre="", path=None):
        fns = "".join(function(HT1, n) for n in names)
        script = f"set -uo pipefail\nG={guest} R={self.r} VARIANT=\n{self.PRE}{pre}\n{fns}\n{call}\n"
        env = {k: v for k, v in os.environ.items() if not k.startswith("VM_MOUNT_")}
        if path:
            env["PATH"] = f"{path}:{env['PATH']}"
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env, timeout=60)
        self.assertEqual(r.stderr, "")
        return r.stdout.splitlines()

    ENV = "mx_env; echo \"rc=$?\"; sh -c 'echo \"${VM_MOUNT_CRYPTTAB-unset} ${VM_MOUNT_FAT_OPTS-unset}\"'"

    def env(self, d, **kw):
        f = self.r / "dumps/src.json"
        f.unlink(missing_ok=True)
        if d is not None:
            f.write_text(json.dumps(d))
        return self.sh(self.ENV, "mx_env", **kw)

    def test_the_esps_option_is_loads(self):
        # holt/src/load/commands/tests/fat.rs, fat_time_options: the same cases.
        for d, want in ((dump(), "time_offset=60"), (dump(tz=0), "tz=UTC"), (dump(tz=300), "time_offset=-300"),
                        (dump(super_options="rw,fmask=0022,tz=UTC,errors=remount-ro"), "tz=UTC"),
                        (dump(tz=None, options="rw,time_offset=-120"), "time_offset=-120")):
            out = self.env(d)
            self.assertEqual(out[1:], ["rc=0", f"1 {want}"])
            self.assertIn(f"the ESP with -o {want} ", out[0])
            self.assertTrue(out[0].startswith("note: mx254luks: "), out[0])

    def test_a_dump_that_can_not_say_is_a_fail(self):
        for d, why in ((None, "No such file"), (dump(tz=None), "no time zone"), (dump(tz=True), "no time zone"), (dump(tz=2000), "no time zone"),
                       (dump(esp=False), "no vfat mount at /boot/efi"), ({}, "no vfat mount at /boot/efi")):
            out = self.env(d)
            self.assertEqual(out[1:], ["rc=1", "unset unset"])
            self.assertTrue(out[0].startswith("FAIL mx254luks: the ESP's time option"), out[0])
            self.assertIn(why, out[0])

    def test_another_guest_is_left_alone(self):
        for g in ("mx25", "debian14", "mx254luks2"):
            self.assertEqual(self.env(dump(), guest=g), ["rc=0", "unset unset"])
            self.assertEqual(self.env(None, guest=g), ["rc=0", "unset unset"])
            self.assertEqual(self.sh("mx_home", "mx_home", guest=g), [])

    def record(self, name, *paths, plain=False):
        with unittest.mock.patch.object(sys, "argv", ["fsmeta.py"]):
            spec = importlib.util.spec_from_file_location("fsmeta_under_mx_test", TESTVM / "compare/fsmeta.py")
            F = importlib.util.module_from_spec(spec)
            sys.modules[spec.name] = F
            spec.loader.exec_module(F)
        for old in self.r.glob(f"{name}-meta.json*"):
            old.unlink()
        F.write_record({p: {"type": "file", "mode": 0o644, "xattrs": {}} for p in paths}, str(self.r / f"{name}-meta.json{'' if plain else '.zst'}"))

    def home(self):
        return self.sh("mx_home", "mx_home", pre=next(x for x in (TESTVM / "holttest1d/ht1-lib.sh").read_text().splitlines() if x.startswith("ht_meta() {")))

    @unittest.skipUnless(shutil.which("zstd"), "no zstd")
    def test_home_is_in_both_records(self):
        full = (".", "home", "home/tester", "home/tester/.bashrc", "home/tester/a b", 'home/tester/"q"', "usr/home/tester/x")
        for plain in (False, True):
            self.record("src", *full, plain=plain)
            self.record("dst", *full[:-2], plain=plain)
            self.assertEqual(self.home(), ["PASS mx254luks: /home, a LUKS volume of its own, is compared too: 3 paths under home/tester in the source's "
                                           "record, 2 in the restored disk's"])

    @unittest.skipUnless(shutil.which("zstd"), "no zstd")
    def test_home_in_one_record_or_none_is_a_fail(self):
        # Run mxl1's records had /home's bare mount point, on both sides.
        full, bare = ("home", "home/tester", "home/tester/.bashrc"), (".", "home", "usr/home/tester/x")
        for src, dst, said in ((bare, bare, "0 paths under home/tester in the source's record, 0 in"), (full, bare, "1 paths under home/tester in the source's record, 0 in"),
                               (bare, full, "0 paths under home/tester in the source's record, 1 in")):
            self.record("src", *src)
            self.record("dst", *dst)
            out = self.home()
            self.assertEqual(len(out), 1)
            self.assertTrue(out[0].startswith("FAIL mx254luks: /home isn't compared: " + said), out[0])
        (self.r / "dst-meta.json.zst").unlink()
        self.assertIn("FAIL mx254luks: /home isn't compared", self.home()[0])

    # vm-mount standing for one that fails, as it does when a mount of fstab's is missing.
    def tools(self, rc):
        t = self.t / "testvm"
        t.mkdir()
        exe(t / "vm-mount", f'#!/bin/sh\necho "$* with ${{VM_MOUNT_CRYPTTAB-unset}} ${{VM_MOUNT_FAT_OPTS-unset}}" >>"{self.t}/calls"\nexit {rc}\n')
        exe(t / "vm-umount", "#!/bin/sh\nexit 0\n")
        return (f"T={t} S={self.r}/share SRC_MP={self.t}/src DST_MP={self.t}/dst gpass= HT_MOUNTED= src=(src-0.qcow2) dst=(dst-0.qcow2) extra_src=() extra_dst=() key=()\n"
                "tinyhat_env() { :; }\neasyos_env() { :; }\ngnomeos_env() { :; }\ntu_mount_root() { :; }\n")

    def test_a_source_that_does_not_mount_whole_is_a_fail(self):
        (self.r / "dumps/src.json").write_text(json.dumps(dump()))
        out = self.sh('phase_backup; echo "fails=$fails"', "mx_env", "phase_backup", pre=self.tools(1))
        self.assertEqual((out[0], out[2:]), ("== backup", ["FAIL mount the source read-only", "fails=1"]))
        self.assertEqual((self.t / "calls").read_text(), f"--ro src-0.qcow2 {self.t}/src with 1 time_offset=60\n")

    def test_a_restored_disk_that_does_not_mount_whole_is_a_fail(self):
        (self.r / "dumps/src.json").write_text(json.dumps(dump()))
        out = self.sh('mx_env; verify_tree; echo "fails=$fails"', "mx_env", "verify_tree", pre=self.tools(1))
        self.assertEqual(out[1:], ["FAIL mount the restored disk", "fails=1"])
        self.assertEqual((self.t / "calls").read_text(), f"--ro dst-0.qcow2 {self.t}/dst with 1 time_offset=60\n")


class Wiring(unittest.TestCase):
    def test_both_phases_set_it_before_they_mount(self):
        for name, mounts in (("phase_backup", '"$T/vm-mount"'), ("phase_verify", "verify_tree\n")):
            f = function(HT1, name)
            self.assertLess(f.index("    mx_env || return\n"), f.index(mounts), name)
        f = function(HT1, "verify_tree")
        self.assertLess(f.index('fsmeta.py" record "$DST_MP"'), f.index("        mx_home\n"))

    def test_no_registered_cell_keys_it(self):
        """What a cell keys of the two files has none of it: for a plain cell and every +VARIANT there
        is.  So nothing outside the blocks may use what is inside."""
        classes = (TESTVM / "test2/classes.json").read_text()
        self.assertNotIn(GUEST, classes)
        variants = {None} | set(re.findall(r"\+([a-z][a-z0-9-]*)", classes))
        self.assertGreater(len(variants), 3)
        for f in ("vm-mount", "holttest1d/ht1.sh"):
            data = (TESTVM / f).read_bytes()
            self.assertIn(b"VM_MOUNT_CRYPTTAB", data)
            for v in variants:
                text = keys.only_text(data, v)
                self.assertLess(len(text), len(data))
                for word in (b"mx254luks", b"mx_env", b"mx_home", b"VM_MOUNT_CRYPTTAB", b"VM_MOUNT_FAT_OPTS"):
                    self.assertNotIn(word, text, f"{f}, {v}")
                r = subprocess.run(["bash", "-n"], input=text, capture_output=True)
                self.assertEqual(r.returncode, 0, r.stderr.decode())

    def test_what_the_guest_has(self):
        """The layout these tests stand for is the bootstrap's."""
        boot = (TESTVM / "realworld/mx-bootstrap.sh").read_text()
        self.assertIn('echo "/dev/mapper/luks-$4 /home ext4 $EXT4_OPTS 1 0"', boot)
        self.assertIn('for u in "$@"; do echo "luks-$u UUID=$u none $o"; done', boot)


if __name__ == "__main__":
    unittest.main()
