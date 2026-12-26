"""bko-stick-restore's name for a deepin 25 on a disk it is about to erase
(docs/design/stick-backup.md, "deepin 25"): os_of, and the confirm screen's
lines, run alone against x13's tree split on its two filesystems; and what
bko-realworld-1a says of one.  lsblk, blkid, findmnt, mount and umount are
fakes: a "mount" copies a tree in, and "umount" refuses, as the real one,
while something is mounted inside.  Nothing here can reach a disk."""

import json
import os
import re
import shutil
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_stick_backup_deepin as bd  # noqa: E402  (skips as root)

BASH, exe, function, put = bd.BASH, bd.exe, bd.function, bd.put
RESTORE = bd.stacks.BIN / "bko-stick-restore"
RW1A = bd.stacks.BIN / "bko-realworld-1a"
DATA = f"persistent/ostree/data/{bd.EXT}"
PARENT = f"{bd.CHECKOUT}/usr/share/deepin-immutable-ctl/state/ostree-parent"
UNREADABLE = "deepin (version unreadable)"

# $T/parts: "DEV FSTYPE UUID" a line; $T/mounts: "DEV DIR" for each mount.
FAKES = {
    "lsblk": '''case "$*" in
"-no PKNAME /dev/vda"*) echo vda ;;
"-lnpo NAME,TYPE,FSTYPE /dev/vda") echo "/dev/vda disk"; awk '{ print $1, "part", $2 }' $T/parts ;;
"-lnpo NAME,TYPE /dev/vda") echo "/dev/vda disk"; awk '{ print $1, "part" }' $T/parts ;;
*) exit 1 ;;
esac''',
    "blkid": '''[[ "$1 $2 $4 $5" == "-p -s -o value" ]] || exit 1
awk -v d="$6" -v k="$3" '$1 == d { print (k == "TYPE" ? $2 : $3); f = 1 } END { exit !f }' $T/parts''',
    "findmnt": '''[[ "$1 $2" == "-rn -S" ]] || exit 1
grep "^$3 " $T/mounts''',
    "mount": '''echo "$*" >>$T/calls
[[ "$1 $3" == "-t -o" && -d $T/${5##*/} && -d $6 ]] || { echo "mount: can't" >&2; exit 32; }
cp -a "$T/${5##*/}/." "$6" && echo "$5 $6" >>$T/mounts''',
    "umount": '''grep -q " $1$" $T/mounts && ! grep -q " $1/" $T/mounts || { echo "umount: $1: target is busy" >&2; exit 32; }
find "$1" -mindepth 1 -delete
grep -v " $1$" $T/mounts >$T/mounts.new; mv $T/mounts.new $T/mounts''',
}


@unittest.skipUnless(BASH, "needs bash")
class Named(bd.stacks.LibBase):

    def setUp(self):
        super().setUp()
        (self.t / "probe").mkdir()
        (self.t / "mounts").write_text("")
        (self.t / "calls").write_text("")
        for n, body in FAKES.items():
            exe(self.t / "bin" / n, f"#!/bin/bash\nT={self.t}\n{body}\n")
        t = RESTORE.read_text()
        self.funcs = f"PROBE={self.t}/probe\n" + "".join(
            function(t, n, "bko-stick-restore") for n in ("os_release_name", "pretty_name", "deepin_name", "os_of"))
        # x13's tree, as its two filesystems are on disk.
        self.root, self.data = self.t / "vda4", self.t / "vda5"
        bd.deepin(self.root)
        put(self.root, {f"{DATA}/config": "# deepin's\nupper=a769c2cac15c142a\nlower=default\n",
                        PARENT: bd.BASE + "\n"})
        (self.root / "persistent").rename(self.data)
        (self.root / "persistent").mkdir()
        (self.root / "etc/fstab").write_text(
            "# /persistent\nUUID=RA / ext4 rw 0 1\nUUID=DA /persistent ext4 rw 0 2\n"
            "/persistent/home /home none bind 0 0\n")
        self.parts("/dev/vda1 vfat E1", "/dev/vda4 ext4 RA", "/dev/vda5 ext4 DA")

    def parts(self, *lines):
        (self.t / "parts").write_text("".join(x + "\n" for x in lines))

    def in_data(self, rel):
        return self.data / Path(rel).relative_to("persistent")

    def os_of(self, dev="/dev/vda4", busy=""):
        """What os_of prints, and nothing left mounted."""
        (self.t / "mounts").write_text(busy)
        r = self.run_bash(self.funcs + f'o=$(os_of {dev}); echo "RC=$? [$o]"')
        self.assertEqual((self.t / "mounts").read_text(), busy, r.stderr)
        self.assertEqual(r.stderr, "")
        m = re.search(r"^RC=(\d) \[(.*)\]$", r.stdout, re.M)
        self.assertEqual(m.group(1), "0" if m.group(2) else "1", r.stdout)
        return m.group(2)

    def log(self):
        return (self.t / "work/run.log").read_text()

    def test_deepin_is_named_read_only(self):
        self.assertEqual(self.os_of(), "Deepin 25")
        calls = (self.t / "calls").read_text().splitlines()
        self.assertEqual(calls, [f"-t ext4 -o ro,noload,loop,nodev,nosuid,noexec /dev/vda4 {self.t}/probe",
                                 f"-t ext4 -o ro,noload,loop,nodev,nosuid,noexec /dev/vda5 {self.t}/probe/persistent"])

    def test_the_view_is_the_one_source_open_gives(self):
        shutil.rmtree(self.root / "persistent")
        shutil.copytree(self.data, self.root / "persistent", symlinks=True)
        r = self.run_bash(f"SRC={self.root}; deepin_view")
        got = json.loads(r.stdout.split("REASON=")[0])
        self.assertEqual(got, {v["at"]: v["dirs"] for v in bd.VIEW if v["at"] in ("usr", "etc")}, r.stderr)

    def test_the_topmost_layer_names_it(self):
        put(self.data, {"overlay/data/layer-a769c2cac15c142a/usr/lib/os-release": "PRETTY_NAME='Deepin 25.1'\n"})
        self.assertEqual(self.os_of(), "Deepin 25.1")
        # An /etc/os-release of its own comes first.
        put(self.data, {"overlay/data/layer-a769c2cac15c142a/etc/os-release": "PRETTY_NAME=Mine\n"})
        self.assertEqual(self.os_of(), "Mine")

    def test_by_uuid_path_and_quotes(self):
        for spec in ('UUID="DA"', "/dev/disk/by-uuid/DA"):
            (self.root / "etc/fstab").write_text(f"{spec} /persistent ext4 rw 0 2\n")
            self.assertEqual(self.os_of(), "Deepin 25", spec)

    def test_damaged_layers_are_unreadable_never_a_failure(self):
        def gone(rel):
            return lambda: shutil.rmtree(p) if (p := self.in_data(rel)).is_dir() else p.unlink()

        def text(rel, s):
            return lambda: self.in_data(rel).write_text(s)

        def fifo():
            self.in_data(f"{DATA}/config").unlink()
            os.mkfifo(self.in_data(f"{DATA}/config"))

        def link():     # out of the tree: never followed
            gone(DATA)()
            self.in_data(DATA).symlink_to("/etc")

        def no_release():
            self.in_data(f"{bd.CHECKOUT}/usr/lib/os-release").unlink()
            shutil.rmtree(self.root / bd.DEPLOY / "usr/lib")

        status = "persistent/ostree/data/status.list"
        keep = self.t / "keep"
        keep.mkdir()
        for d in (self.root, self.data):
            shutil.copytree(d, keep / d.name, symlinks=True)
        for name, harm in {
                "no status.list": gone(status), "an empty one": text(status, "\n"),
                "only a key": text(status, "expired:x\n"), "a path for an id": text(status, "../../etc\n"),
                "bytes": lambda: self.in_data(status).write_bytes(b"\xff\x00\xfe\n"),
                "no config": gone(f"{DATA}/config"), "a fifo": fifo, "a link": link,
                "a bad layer": text(f"{DATA}/config", "upper=../x\n"),
                "no parent": gone(PARENT), "another parent": text(PARENT, "0.1\n"),
                "no os-release": no_release,
                "an empty os-release": text(f"{bd.CHECKOUT}/usr/lib/os-release", ""),
                "no checkout": gone(bd.CHECKOUT), "nothing there": gone("persistent/ostree"),
                "no fstab line": lambda: (self.root / "etc/fstab").write_text("UUID=RA / ext4 rw 0 1\n"),
                "a fstab out of the tree": lambda: ((self.root / "etc/fstab").unlink(),
                                                    (self.root / "etc/fstab").symlink_to("/nowhere")),
                "can't be mounted": lambda: self.data.rename(self.t / "away"),
        }.items():
            with self.subTest(name):
                harm()
                self.assertEqual(self.os_of(), UNREADABLE)
                self.assertNotIn("Traceback", self.log())
                for d in (self.root, self.data):
                    shutil.rmtree(d, True)
                    shutil.copytree(keep / d.name, d, symlinks=True)
        self.assertEqual(self.os_of(), "Deepin 25")

    def test_second_filesystem_not_here_locked_or_in_use(self):
        for part in ("", "/dev/vda5 ext4 OTHER", "/dev/vda5 crypto_LUKS DA"):
            self.parts("/dev/vda4 ext4 RA", *[part] if part else [])
            self.assertEqual(self.os_of(), UNREADABLE, part)
        self.parts("/dev/vda4 ext4 RA", "/dev/vda5 ext4 DA")
        self.assertEqual(self.os_of(busy="/dev/vda5 /mnt/shell\n"), UNREADABLE)

    def test_other_systems_as_before(self):
        # An encrypted deepin's partitions (LUKS, its /boot), a data partition,
        # an ostree that isn't deepin's, and a plain system.
        bd.plain(self.t / "vda6")
        put(self.t / "vda7", {"grub/grub.cfg": ""})
        put(self.t / "vda8", {"etc/fstab": "", "ostree/deploy/fedora/deploy/x": "", "persistent/x": ""})
        self.parts("/dev/vda6 ext4 U6", "/dev/vda7 ext4 U7", "/dev/vda8 xfs U8", "/dev/vda9 crypto_LUKS U9",
                   "/dev/vda5 ext4 DA")
        self.assertEqual([self.os_of(f"/dev/vda{n}") for n in (6, 7, 8, 9, 5)], ["Ubuntu 26.04", "", "", "", ""])
        calls = (self.t / "calls").read_text()
        self.assertNotIn("/persistent", calls)   # deepin_name not reached
        self.assertNotIn("vda9", calls)
        # One with an os-release of its own is named by it, deepin's files or not.
        put(self.root, {"usr/lib/os-release": "PRETTY_NAME=Plain\n"})
        self.parts("/dev/vda4 ext4 RA", "/dev/vda5 ext4 DA")
        self.assertEqual(self.os_of(), "Plain")

    def test_the_confirm_screen_shows_it(self):
        loop = re.search(r"^ *while read -r p type; do\n[^\n]*== part[^\n]*\n[^\n]*os_of.*?^ *done [^\n]*\n",
                         RESTORE.read_text(), re.M | re.S)
        self.assertTrue(loop, "the confirm screen's os_of loop moved")
        r = self.run_bash(self.funcs + "t=vda\n" + loop.group(0))
        self.assertEqual(r.stdout.split("REASON=")[0], "  /dev/vda4 holds Deepin 25.\n", r.stderr)
        self.in_data("persistent/ostree/data/status.list").unlink()
        r = self.run_bash(self.funcs + "t=vda\n" + loop.group(0) + "echo WENT ON\n")
        self.assertEqual(r.stdout.split("REASON=")[0], f"  /dev/vda4 holds {UNREADABLE}.\nWENT ON\n", r.stderr)

    def test_one_lookup(self):
        # bko-stick-backup runs its own copies of the lib's two functions.
        backup, lib = bd.SCRIPT.read_text(), bd.stacks.LIB.read_text()
        for n in ("resolve_in_src", "in_src"):
            if f"\n{n}() {{" in backup:
                self.assertEqual(function(backup, n), function(lib, n, "bko-stick-lib"), n)


@unittest.skipUnless(BASH, "needs bash")
class Realworld1a(bd.Base):

    def found(self, *parts):
        bd.Found.disks(self, *parts)
        block = re.search(r'^find_roots\n.*?^mount_installed [^\n]*\n', RW1A.read_text(), re.M | re.S).group(0)
        return self.run_bash('THIS="this test" INTERNAL=(vda)\nmount_installed() { echo "MOUNT $1"; }\n' + block).stdout

    def test_deepin_is_refused_by_name(self):
        out = self.found(lambda p: put(p, {"grub/grub.cfg": ""}), bd.deepin)
        self.assertIn("REASON=/dev/vda2 holds a deepin 25,", out)
        self.assertNotIn("MOUNT", out)

    def test_none_as_before(self):
        self.assertIn("REASON=no installed system on the internal disks", self.found(lambda p: put(p, {"f": ""})))

    def test_plain_as_before(self):
        self.assertIn("MOUNT /dev/vda1", self.found(bd.plain))

    def test_plain_beside_deepin_as_before(self):
        # refuse_unmounted stops it later, as it did.
        self.assertIn("MOUNT /dev/vda1", self.found(bd.plain, bd.deepin))


if __name__ == "__main__":
    unittest.main()
