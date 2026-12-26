"""make-unlisted-mount.sh (testvm: a private guest whose ext4 and FAT32 the
running system mounts by systemd units, where no line of its fstab mounts
them) and holttest1d/check-unlisted-mount.sh (where a restore put their
files): what each refuses, the guest made from a fake one (its partitions,
filesystems, files, units, and the fstab block only the host's tools see,
the base untouched, nothing left behind by a failure), and the check's
verdicts on a restore that put the files on their filesystems (bko-holt
since holt/src/load/unlisted.rs) and on one that put them into the root's
directories (before it).  The disk, the partition table, the mounts and the
filesystem tools are faked.  No root, no disk, no VM."""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
MAKE = TESTVM / "make-unlisted-mount.sh"
CHECK = TESTVM / "holttest1d" / "check-unlisted-mount.sh"
BASH = shutil.which("bash")
HIDE = "/^# bko-unlisted begin/,/^# bko-unlisted end/d"
BASE_FSTAB = "UUID=bc000000-0000-4000-8000-000000000004 / ext4 errors=remount-ro 0 1\nUUID=AB12-CD34 /boot/efi vfat umask=0077 0 1\n"
EXT4_UUID = "5e0f2b1c-0000-4000-8000-0000000000d1"
FAT_UUID = "1A2B-3C4D"

# The disk's partition table: sfdisk -J, --relocate and --append on
# STATE/table.json (16 GiB, an ESP and /, then 1 GiB more), each new
# partition's PARTUUID in STATE/partuuid-nbd9pN for the fake blkid.
SFDISK = r"""#!/usr/bin/env python3
import json, os, sys, uuid
st = os.environ["STATE"]
tp = os.path.join(st, "table.json")
a = [x for x in sys.argv[1:] if x != "-q"]
t = json.load(open(tp))
if a[0] == "--relocate":
    if os.environ.get("FAIL_SFDISK"):
        sys.exit(1)
    t["lastlba"] = 17 * 2**30 // 512 - 34
elif a[0] == "-J":
    parts = [dict(p, node=f"{a[1]}{i + 1}") for i, p in enumerate(t["partitions"])]
    print(json.dumps({"partitiontable": {"label": "gpt", "device": a[1], "unit": "sectors", "firstlba": 2048,
                                         "lastlba": t["lastlba"], "sectorsize": 512, "partitions": parts}}))
elif a[0] == "--append":
    text = sys.stdin.read()
    open(os.path.join(st, "append.txt"), "w").write(text)
    for line in text.splitlines():
        kv = dict(x.strip().split("=", 1) for x in line.split(","))
        u = str(uuid.uuid4()).upper()
        t["partitions"].append({"start": int(kv["start"]), "size": int(kv["size"]), "type": kv["type"], "uuid": u, "name": kv["name"]})
        open(os.path.join(st, f"partuuid-nbd9p{len(t['partitions'])}"), "w").write(u.lower() + "\n")
else:
    sys.exit(9)
json.dump(t, open(tp, "w"))
"""

# STATE/mounted: a line "DIR DEVICE" per mount.  vm-mount copies TREE (the
# guest as vm-mount shows it) to its mount point and vm-umount copies it
# back to STATE/result; mount -t copies STATE/fs/DEV in and umount back;
# mount --bind copies ROOTVIEW (the root filesystem alone) in.
FAKES = {
    "bin/sudo": '[ "$1" = -n ] && shift; exec "$@"',
    "bin/qemu-img": r"""case $1 in
convert) [ -z "${FAIL_CONVERT:-}" ] || exit 1; for a; do s=$d; d=$a; done; cp "$s" "$d" ;;
check) ;;
info) [ -z "${LOCKED:-}" ] || exit 1 ;;
*) exit 9 ;;
esac""",
    "bin/truncate": 'case $2 in +*) echo "$*" >>"$STATE/truncate.log" ;; *) exec /usr/bin/truncate "$@" ;; esac',
    "bin/sfdisk": SFDISK,
    "bin/mountpoint": '[ -f "$STATE/mounted" ] && grep -q "^$2 " "$STATE/mounted"',
    "bin/findmnt": r"""for a; do m=$a; done
case $m in
*/mnt/data) [ -z "${UNMOUNTED:-}" ] && echo /dev/nbd9p3 ;;
*/media/data) [ -z "${UNMOUNTED:-}" ] && echo /dev/nbd9p4 ;;
*) echo "${ROOTDEV:-/dev/nbd9p2}" ;;
esac""",
    "bin/blkid": r"""for a; do d=$a; done
case " $* " in
*" PART_ENTRY_UUID "*) cat "$STATE/partuuid-${d##*/}" ;;
*) cat "$STATE/blk-${d##*/}" ;;
esac""",
    "bin/mkfs.ext4": '[ -z "${FAIL_MKFS:-}" ] || exit 1; echo "mkfs.ext4 $*" >>"$STATE/mkfs.log"',
    "bin/mkfs.fat": 'echo "mkfs.fat $*" >>"$STATE/mkfs.log"',
    "bin/mount": r"""case $1 in
--bind) cp -a "$ROOTVIEW/." "$3/"; echo "$3 bind" >>"$STATE/mounted" ;;
-o) ;;
-t) for a; do d=$dev; dev=$a; done; mkdir -p "$STATE/fs/${d##*/}"; cp -a "$STATE/fs/${d##*/}/." "$dev/"
    echo "$dev $d" >>"$STATE/mounted" ;;
*) exit 9 ;;
esac""",
    "bin/umount": r"""d=$(awk -v m="$1" '$1 == m { print $2 }' "$STATE/mounted")
case $d in /dev/*) rm -rf "$STATE/fs/${d##*/}"; mkdir -p "$STATE/fs/${d##*/}"; cp -a "$1/." "$STATE/fs/${d##*/}/" ;; esac
find "$1" -mindepth 1 -delete
grep -v "^$1 " "$STATE/mounted" >"$STATE/mounted.new" || :; mv "$STATE/mounted.new" "$STATE/mounted" """,
    "bin/setfattr": 'echo "setfattr $*" >>"$STATE/meta.log"',
    "bin/setfacl": 'echo "setfacl $*" >>"$STATE/meta.log"',
    "bin/chown": 'echo "chown $*" >>"$STATE/meta.log"',
    "vm-mount": r"""[ -z "${FAIL_VM_MOUNT:-}" ] || { echo "vm-mount: no" >&2; exit 1; }
for a; do m=$a; done
echo "$*" >"$STATE/vm-mount.args"; cp -a "$TREE/." "$m/"; echo "$m vm" >>"$STATE/mounted" """,
    "vm-umount": r"""rm -rf "$STATE/result"; mkdir "$STATE/result"; cp -a "$1/." "$STATE/result/"; find "$1" -mindepth 1 -delete
grep -v "^$1 " "$STATE/mounted" >"$STATE/mounted.new" || :; mv "$STATE/mounted.new" "$STATE/mounted" """,
}


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def entries(top):
    """data.json's form of the files under TOP."""
    out = []
    for p in sorted(top.rglob("*")):
        r = str(p.relative_to(top))
        if p.is_symlink():
            out.append(["l", r, os.readlink(p)])
        elif p.is_dir():
            out.append(["d", r, ""])
        else:
            out.append(["f", r, hashlib.sha256(p.read_bytes()).hexdigest()])
    return sorted(out, key=lambda e: e[1])


class Fake(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="unl-")
        self.addCleanup(t.cleanup)
        self.d = Path(os.path.realpath(t.name))
        for script in (MAKE, CHECK):
            dst = self.d / "testvm" / script.relative_to(TESTVM)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(script, dst)
        for name, body in FAKES.items():
            p = self.d / "testvm" / name
            write(p, body if body.startswith("#!") else f"#!{BASH}\nset -e\n{body}\n")
            p.chmod(0o755)
        self.state = self.d / "state"
        self.state.mkdir()
        self.tree = self.d / "tree"
        (self.d / "tmp").mkdir()

    def run_script(self, script, *args, **env):
        e = dict(os.environ, PATH=f"{self.d}/testvm/bin:{os.environ['PATH']}", STATE=str(self.state), TREE=str(self.tree),
                 ROOTVIEW=str(self.d / "rootview"), TMPDIR=str(self.d / "tmp"), VMS=str(self.d / "vms"), **env)
        return subprocess.run([BASH, str(self.d / "testvm" / script), *map(str, args)], env=e, capture_output=True,
                              text=True, check=False)


class MakeFake(Fake):
    def setUp(self):
        super().setUp()
        self.base = self.d / "vms" / "ubuntu24-uefi"
        for f, text in (("ubuntu24-uefi.qcow2", "disk"), ("id_ed25519", "key"), ("id_ed25519.pub", "pub"),
                        ("root-password", "pw"), ("vm-run-options", "--uefi\n")):
            write(self.base / f, text)
        write(self.tree / "etc/fstab", BASE_FSTAB)
        write(self.tree / "etc/passwd", "root:x:0:0:root:/root:/bin/bash\nu:x:1000:1000::/home/u:/bin/bash\n")
        (self.tree / "etc/systemd/system/sysinit.target.wants").mkdir(parents=True)
        (self.tree / "mnt").mkdir()
        (self.tree / "media").mkdir()
        sectors = 16 * 2**30 // 512
        self.table0 = json.dumps({"lastlba": sectors - 34, "partitions": [
            {"start": 2048, "size": 1048576, "type": "C12A7328-F81F-11D2-BA4B-00A0C93EC93B", "uuid": "AA", "name": ""},
            {"start": 1050624, "size": sectors - 34 - 1050624 + 1, "type": "0FC63DAF-8483-4772-8E79-3D69D8477DE4", "uuid": "BB", "name": ""}]})
        write(self.state / "table.json", self.table0)
        self.out = self.d / "out" / "g"

    def make(self, name="ubuntu24-unlisted", *opts, **env):
        write(self.state / "table.json", self.table0)   # (the disk as the base has it, each time)
        return self.run_script("make-unlisted-mount.sh", *opts, name, self.base, self.out, **env)

    def refused(self, r, word):
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(word, r.stderr)
        if (self.state / "mounted").exists():
            self.assertEqual((self.state / "mounted").read_text(), "")
        if self.out.parent.exists():
            self.assertEqual(list(self.out.parent.iterdir()), [])


class MakeRefusals(MakeFake):
    def test_arguments(self):
        for args, word in (
            ((), "usage:"),
            (("ubuntu24-unlisted", self.base), "usage:"),
            (("--x", "ubuntu24-unlisted", self.base, self.out), "usage:"),
            (("debian13-unlisted", self.base, self.out), "NAME is ubuntu"),
            (("ubuntu26-arm64", self.base, self.out), "NAME is ubuntu"),
            (("ubuntu24-uefi", self.base, self.out), "NAME is the base guest's"),
            (("ubuntu24-unlisted", self.d / "none", self.out), "no such guest directory"),
            (("ubuntu24-unlisted", self.base, self.base / "x"), "inside the base guest's"),
            (("--fat-opts", "uid=1000;x", "ubuntu24-unlisted", self.base, self.out), "--fat-opts: vfat mount options"),
            (("--fat-opts", "", "ubuntu24-unlisted", self.base, self.out), "--fat-opts: vfat mount options"),
        ):
            with self.subTest(args=args):
                self.refused(self.run_script("make-unlisted-mount.sh", *args), word)

    def test_an_existing_output_is_kept(self):
        write(self.out / "ubuntu24-unlisted.qcow2", "mine")
        r = self.make()
        self.assertEqual(r.returncode, 1)
        self.assertIn("already exists", r.stderr)
        self.assertEqual((self.out / "ubuntu24-unlisted.qcow2").read_text(), "mine")

    def test_bases(self):
        for opts in ("--uefi --disk b.qcow2", "--uefi --guest-vars uefi-vars.fd"):
            with self.subTest(opts=opts):
                write(self.base / "vm-run-options", opts + "\n")
                self.refused(self.make(), "vm-run-options")
        write(self.base / "vm-run-options", "--uefi\n")
        write(self.base / "console-passphrase", "x")
        self.refused(self.make(), "encrypted")


@unittest.skipUnless(sys.platform.startswith("linux"), "the tool is for the farm's hosts (GNU rm, find and touch)")
class Made(MakeFake):
    def test_made(self):
        r = self.make()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual({p.name for p in self.out.iterdir()},
                         {"ubuntu24-unlisted.qcow2", "id_ed25519", "id_ed25519.pub", "root-password", "vm-run-options",
                          "data.json", "made.txt"})
        self.assertEqual((self.out / "vm-run-options").read_text(), "--uefi\n")
        self.assertEqual((self.out / "id_ed25519").stat().st_mode & 0o777, 0o600)
        self.assertEqual((self.base / "ubuntu24-uefi.qcow2").read_text(), "disk")
        self.assertRegex((self.state / "truncate.log").read_text(), r"^-s \+1024M .*/disk\.raw\n$")
        self.assertEqual((self.state / "mounted").read_text(), "")

        # Two partitions after /, 1 MiB aligned: the ext4's 512 MiB, the FAT's the rest.
        table = json.loads((self.state / "table.json").read_text())["partitions"]
        self.assertEqual([p["name"] for p in table[2:]], ["bko-data", "bko-fat"])
        self.assertEqual(table[2]["type"], "0FC63DAF-8483-4772-8E79-3D69D8477DE4")
        self.assertEqual(table[3]["type"], "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7")
        self.assertEqual(table[2]["start"] % 2048, 0)
        self.assertGreaterEqual(table[2]["start"], table[1]["start"] + table[1]["size"])
        self.assertEqual(table[2]["size"], 512 * 2048)
        self.assertEqual(table[3]["start"], table[2]["start"] + table[2]["size"])
        self.assertLessEqual(table[3]["start"] + table[3]["size"], 17 * 2**30 // 512 - 34 + 1)

        data = json.loads((self.out / "data.json").read_text())
        ext4, fat = data["mounts"]
        self.assertEqual((ext4["path"], ext4["fstype"], ext4["unit"]), ("/mnt/data", "ext4", "mnt-data.mount"))
        self.assertEqual((fat["path"], fat["fstype"], fat["unit"]), ("/media/data", "vfat", "media-data.mount"))
        self.assertEqual(ext4["partuuid"], table[2]["uuid"].lower())
        self.assertEqual(fat["partuuid"], table[3]["uuid"].lower())
        self.assertRegex(fat["uuid"], r"^[0-9A-F]{4}-[0-9A-F]{4}$")
        mkfs = (self.state / "mkfs.log").read_text()
        self.assertIn(f"mkfs.ext4 -q -F -U {ext4['uuid']} -L bko-data /dev/nbd9p3", mkfs)
        self.assertIn(f"mkfs.fat -F 32 -i {fat['uuid'].replace('-', '')} -n BKODATA /dev/nbd9p4", mkfs)

        # The ext4's files: every kind, and what was asked of the tools.
        e = {x[1]: (x[0], x[2]) for x in ext4["entries"]}
        self.assertEqual(e["docs/readme.symlink"], ("l", "readme.txt"))
        self.assertEqual(e["dangling.symlink"], ("l", "/nonexistent/bko-target"))
        self.assertEqual(e["docs/readme.hardlink"], e["docs/readme.txt"])
        for f in ("private/key", "shared/anyone", "group/file", "tool", "odd/file", "empty.file", "random.bin", "sparse.img",
                  "deep/a/b/leaf.txt", "dir with spaces ü/file ü.txt"):
            self.assertEqual(e[f][0], "f", f)
        self.assertEqual(e["empty-dir"], ("d", ""))
        ext4_tree = self.state / "fs" / "nbd9p3"
        self.assertEqual(entries(ext4_tree), ext4["entries"])
        self.assertEqual(os.stat(ext4_tree / "docs/readme.txt").st_ino, os.stat(ext4_tree / "docs/readme.hardlink").st_ino)
        self.assertEqual(os.stat(ext4_tree / "tool").st_mode & 0o7777, 0o4755)
        self.assertEqual(os.stat(ext4_tree / "shared").st_mode & 0o7777, 0o1777)
        self.assertEqual(os.stat(ext4_tree / "group").st_mode & 0o7777, 0o2775)
        self.assertEqual(os.stat(ext4_tree / "sparse.img").st_size, 16 * 2**20)
        self.assertEqual(os.stat(ext4_tree / "docs/readme.txt").st_mtime_ns, 1561968000_500000000)
        meta = (self.state / "meta.log").read_text()
        for want in ("setfattr -n user.bko.note -v kept with the file docs/readme.txt", "setfacl -m u:1000:rw,g:100:r docs/acl.txt",
                     "setfacl -d -m u:1000:rwx,g:100:rx shared", "chown -R 1000:1000 private", "chown -R 4242:4243 odd"):
            self.assertIn(want, meta)
        f = {x[1]: x[0] for x in fat["entries"]}
        self.assertEqual(f, {"Empty": "d", "Long Folder Name": "d", "Long Folder Name/Mixed Case File Name.txt": "f",
                             "Photos": "d", "Photos/IMG_0001.JPG": "f", "notes.txt": "f"})
        self.assertEqual(entries(self.state / "fs" / "nbd9p4"), fat["entries"])

        # The root: empty mount points, the units enabled, fstab's block.
        res = self.state / "result"
        self.assertEqual(list((res / "mnt/data").iterdir()), [])
        self.assertEqual(list((res / "media/data").iterdir()), [])
        units = res / "etc/systemd/system"
        self.assertIn(f"What=/dev/disk/by-uuid/{ext4['uuid']}\nWhere=/mnt/data\nType=ext4\n", (units / "mnt-data.mount").read_text())
        self.assertIn(f"What=/dev/disk/by-uuid/{fat['uuid']}\nWhere=/media/data\nType=vfat\nOptions=fmask=0133,dmask=0022\n",
                      (units / "media-data.mount").read_text())
        for link, unit in (("local-fs.target.wants/mnt-data.mount", "mnt-data.mount"),
                           ("local-fs.target.wants/media-data.mount", "media-data.mount"),
                           ("sysinit.target.wants/bko-unlisted-fstab.service", "bko-unlisted-fstab.service")):
            self.assertEqual(os.readlink(units / link), f"/etc/systemd/system/{unit}")
        fstab = (res / "etc/fstab").read_text()
        self.assertTrue(fstab.startswith(BASE_FSTAB))
        self.assertIn(f"UUID={ext4['uuid']} /mnt/data ext4 defaults 0 0\n", fstab)
        self.assertIn(f"UUID={fat['uuid']} /media/data vfat fmask=0133,dmask=0022 0 0\n", fstab)
        self.assertEqual(fat["options"], "fmask=0133,dmask=0022")
        # The service hides the block: the running system's fstab is the base's.
        service = (units / "bko-unlisted-fstab.service").read_text()
        self.assertIn(f'sed "{HIDE}" /etc/fstab >/run/bko-unlisted/fstab', service)
        self.assertIn("mount --bind /run/bko-unlisted/fstab /etc/fstab", service)
        hidden = subprocess.run(["sed", HIDE], input=fstab, capture_output=True, text=True, check=True).stdout
        self.assertEqual(hidden, BASE_FSTAB)
        made = (self.out / "made.txt").read_text()
        self.assertIn(ext4["uuid"], made)
        self.assertIn("uid 1000: u", made)

    def test_udisks_owner(self):
        udisks = "uid=1000,gid=1000,fmask=0133,dmask=0022"
        r = self.make("ubuntu24-unlisted", "--fat-opts", udisks)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        fat = json.loads((self.out / "data.json").read_text())["mounts"][1]
        self.assertEqual(fat["options"], udisks)
        res = self.state / "result"
        self.assertIn(f"Options={udisks}\n", (res / "etc/systemd/system/media-data.mount").read_text())
        self.assertIn(f"UUID={fat['uuid']} /media/data vfat {udisks} 0 0\n", (res / "etc/fstab").read_text())

    def test_refusals_in_the_guest(self):
        write(self.tree / "etc/fstab", BASE_FSTAB + "UUID=x /mnt/data ext4 defaults 0 2\n")
        self.refused(self.make(), "already names /mnt/data")
        write(self.tree / "etc/fstab", BASE_FSTAB)
        write(self.tree / "media/data/x", "y")
        self.refused(self.make(), "isn't an empty directory")
        (self.tree / "media/data/x").unlink()
        self.refused(self.make(ROOTDEV="/dev/mapper/vg-root"), "isn't on a partition")
        self.assertEqual((self.state / "mounted").read_text(), "")

    def test_a_failure_leaves_nothing(self):
        for env in ({"FAIL_CONVERT": "1"}, {"FAIL_SFDISK": "1"}, {"FAIL_VM_MOUNT": "1"}, {"FAIL_MKFS": "1"}):
            with self.subTest(env=env):
                r = self.make(**env)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertEqual(list(self.out.parent.iterdir()), [])
                if (self.state / "mounted").exists():
                    self.assertEqual((self.state / "mounted").read_text(), "")


class CheckFake(Fake):
    """A run of the guest: R with dst-0.qcow2 and dumps/src.json, the guest's
    data.json, and the restored disk as vm-mount shows it (TREE) and its
    root filesystem alone (ROOTVIEW)."""
    G = "ubuntu24-unlisted"

    def setUp(self):
        super().setUp()
        src = self.d / "src"
        write(src / "ext4/docs/readme.txt", "a\n")
        (src / "ext4/docs/readme.symlink").symlink_to("readme.txt")
        (src / "ext4/empty-dir").mkdir()
        write(src / "fat/notes.txt", "n\n")
        self.data = {"mounts": [
            {"path": "/mnt/data", "fstype": "ext4", "uuid": EXT4_UUID, "entries": entries(src / "ext4")},
            {"path": "/media/data", "fstype": "vfat", "uuid": FAT_UUID, "entries": entries(src / "fat")}]}
        write(self.d / "vms" / self.G / "data.json", json.dumps(self.data))
        self.run = self.d / "runs" / "r1" / self.G
        write(self.run / "dst-0.qcow2", "disk")
        write(self.run / "dumps/src.json", json.dumps({"storage": {
            "fstab": [{"spec": "UUID=x", "file": "/"}],
            "backup_sources": [{"path": "/", "from": "/", "fstype": "ext4", "source": "/dev/vda2"},
                               {"path": "/media/data", "from": "/media/data", "fstype": "vfat", "source": "/dev/vda4"},
                               {"path": "/mnt/data", "from": "/mnt/data", "fstype": "ext4", "source": "/dev/vda3"}]}}))
        write(self.state / "blk-nbd9p3", f"TYPE=ext4\nUUID={EXT4_UUID}\n")
        write(self.state / "blk-nbd9p4", f"TYPE=vfat\nUUID={FAT_UUID}\n")
        self.src = src

    def restored(self, on_their_own):
        """The restored disk: the files on their filesystems (on_their_own),
        or in the root's directories under two empty ones."""
        for view in (self.tree, self.d / "rootview"):
            (view / "mnt/data").mkdir(parents=True)
            (view / "media/data").mkdir(parents=True)
        (self.tree / "mnt/data/lost+found").mkdir()
        if on_their_own:
            shutil.copytree(self.src / "ext4", self.tree / "mnt/data", symlinks=True, dirs_exist_ok=True)
            shutil.copytree(self.src / "fat", self.tree / "media/data", dirs_exist_ok=True)
        else:
            shutil.copytree(self.src / "ext4", self.d / "rootview/mnt/data", symlinks=True, dirs_exist_ok=True)
            shutil.copytree(self.src / "fat", self.d / "rootview/media/data", dirs_exist_ok=True)

    def check(self, *args, **env):
        return self.run_script("holttest1d/check-unlisted-mount.sh", *args, **env)


@unittest.skipUnless(sys.platform.startswith("linux"), "the tool is for the farm's hosts (GNU rm and find)")
class Check(CheckFake):
    def lines(self, r, verdict):
        return [x for x in r.stdout.splitlines() if x.startswith(verdict + " ")]

    def test_files_on_their_filesystems(self):
        self.restored(True)
        r = self.check(self.run)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.lines(r, "FAIL"), [])
        self.assertEqual(len(self.lines(r, "PASS")), 8, r.stdout)
        self.assertIn("PASS /mnt/data: all 4 of its files are on its ext4, as the source had them", r.stdout)
        self.assertIn("PASS the root filesystem's own /media/data (under the mount) is empty", r.stdout)
        self.assertIn("PASS the source's dump: /mnt/data a ext4 mounted there (/dev/vda3), in no fstab line", r.stdout)
        self.assertTrue(r.stdout.rstrip().endswith("RESULT: PASS"))
        self.assertIn("--ro", (self.state / "vm-mount.args").read_text())
        self.assertEqual((self.state / "mounted").read_text(), "")
        self.assertEqual(list((self.d / "tmp").iterdir()), [])

    def test_files_in_the_roots_directories(self):
        self.restored(False)
        r = self.check(self.run)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        fails = self.lines(r, "FAIL")
        self.assertEqual(len(fails), 4, r.stdout)
        self.assertIn("FAIL /mnt/data: on its ext4, 4 of 4 missing (docs, docs/readme.symlink, docs/readme.txt and 1 more)", fails)
        self.assertIn("FAIL the root filesystem's own /mnt/data (under the mount) holds 4 entries: docs, docs/readme.symlink, "
                      "docs/readme.txt and 1 more: the ext4's files went there", fails)
        self.assertTrue(any(x.startswith("FAIL /media/data: on its vfat, 1 of 1 missing") for x in fails))
        self.assertTrue(r.stdout.rstrip().endswith("RESULT: FAIL (4)"))
        self.assertEqual((self.state / "mounted").read_text(), "")

    def test_wrong_or_no_filesystem(self):
        self.restored(True)
        write(self.state / "blk-nbd9p3", "TYPE=ext4\nUUID=00000000-0000-4000-8000-000000000000\n")
        r = self.check(self.run)
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL /mnt/data: mounted from /dev/nbd9p3, a ext4 of UUID 00000000-0000-4000-8000-000000000000, "
                      f"not the ext4 of UUID {EXT4_UUID}", r.stdout)
        r = self.check(self.run, UNMOUNTED="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL nothing mounted at /media/data", r.stdout)

    def test_the_dump_named_them_in_fstab(self):
        self.restored(True)
        dump = json.loads((self.run / "dumps/src.json").read_text())
        dump["storage"]["fstab"].append({"spec": f"UUID={EXT4_UUID}", "file": "/mnt/data"})
        write(self.run / "dumps/src.json", json.dumps(dump))
        r = self.check(self.run)
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL the source's dump has an fstab line for /mnt/data", r.stdout)

    def test_an_image(self):
        self.restored(True)
        img = self.d / "vms" / self.G / f"{self.G}.qcow2"
        write(img, "disk")
        r = self.check(img)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("dump", r.stdout)

    def test_refusals(self):
        for args, env, word in (
            ((), {}, "usage:"),
            ((self.d / "none",), {}, "no such run directory or image"),
            ((self.d / "runs" / "r1",), {}, "dst-0.qcow2: the run's restored disk was deleted"),
            (("--guest", "other", self.run), {}, "data.json"),
            ((self.run,), {"LOCKED": "1"}, "in use"),
        ):
            with self.subTest(args=args):
                r = self.check(*args, **env)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn(word, r.stderr)
        self.assertFalse((self.state / "mounted").exists())


if __name__ == "__main__":
    unittest.main()
