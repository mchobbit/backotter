"""bko-store scan --mondo and release --mondo: the search for old Mondo Rescue
backups (docs/design/mondo-guided.md, section 2; mondo-guided-interfaces.md,
section 2, has the document).

No disk, no root: World stands in for lsblk, blkid, pvs, lvs, mount and
umount.  It has a folder for the content of each file system and ISO file,
copies it to where it is "mounted", keeps a mountinfo of its own, and, as the
kernel does, lets go of no file system while an ISO file on it is mounted."""

import contextlib
import errno
import gzip
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
STOREPY = TESTS.parent.parent.parent / "stick" / "layer" / "usr" / "local" / "bin" / "bko-store"

loader = importlib.machinery.SourceFileLoader("bko_store_mondo", str(STOREPY))
spec = importlib.util.spec_from_loader("bko_store_mondo", loader)
store = importlib.util.module_from_spec(spec)
loader.exec_module(store)

SAFE = ",nodev,nosuid,noexec"
MADE = "Sun Dec 27 11:35:28 UTC 2026"


def records(cfg="datestamp %s\n" % MADE, name="./tmp/mondorestore.cfg", before=0):
    """images/all.tar.gz, with BEFORE bytes of something else first."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as t:
        for n, b in (("./etc/fstab", bytes(before)), (name, cfg.encode())):
            i = tarfile.TarInfo(n)
            i.size = len(b)
            t.addfile(i, io.BytesIO(b))
    return out.getvalue()


def medium(number=1, last=True, serial="aaaa...word.\n", **more):
    """The content of a medium: {path: bytes}."""
    f = {"archives/THIS-CD-NUMBER": b"%d" % number, "archives/0.afio.gz": b"x", "HOSTNAME": b"deb13\n"}
    if serial:
        f["archives/SERIAL-STRING"] = serial.encode()
    if not last:
        f["archives/NOT-THE-LAST"] = b""
    if number == 1:
        f["images/all.tar.gz"] = records()
    f.update(more)
    return f


def part(kname, fstype=None, *children, **more):
    n = {"name": kname, "kname": kname, "maj:min": "8:%d" % (sum(kname.encode()) % 250), "type": "part", "fstype": fstype,
         "label": None, "uuid": None, "size": 1000, "model": None, "serial": None, "tran": None, "mountpoints": [None]}
    n.update(more)
    if children:
        n["children"] = list(children)
    return n


def disk(name, *children, **more):
    return part(name, more.pop("fstype", None), *children,
                **{"type": "disk", "model": "Disk " + name[-1], "serial": "S" + name[-1], "tran": "usb", **more})


class World:
    def __init__(self, t):
        self.t = t
        self.tops, self.fs, self.isos, self.subs = [], {}, {}, {}
        self.mounts, self.calls, self.loops = [], [], 0
        self.fail = {}      # device or path: what mount says
        self.stays_rw = False   # a remount that says yes and does nothing
        self.held = set()   # mount points that umount finds in use
        self.pvs, self.lvs = [], []     # LVM's records, a line each
        self.no_lvm = False             # the programs aren't there
        (t / "sys").mkdir()
        (t / "btrfs").mkdir()
        self.write_mounts()

    def put(self, dev, files):
        """FILES, {path: bytes, a dict (an ISO file with that content), or
        ("link", to)}, is what the file system on DEV has."""
        top = self.t / "content" / str(len(self.fs))
        top.mkdir(parents=True)
        self.fs[dev] = top
        self.fill(top, files)
        return top

    def fill(self, top, files):
        for p, b in files.items():
            f = os.path.join(os.fsencode(top), os.fsencode(p))
            os.makedirs(os.path.dirname(f), exist_ok=True)
            if isinstance(b, tuple):
                os.symlink(b[1], f)
                continue
            if isinstance(b, dict):
                key = "ISO %d\n" % len(self.isos)
                self.isos[key] = b
                b = key.encode()
            with open(f, "wb") as o:
                o.write(b)
            os.utime(f, ns=(5, 1766836200000000000))

    def real(self, *names):
        for n in names:
            (self.t / "sys" / n / "device").mkdir(parents=True)

    def slaves(self, name, *of):
        for x in of:
            (self.t / "sys" / name / "slaves" / x).mkdir(parents=True)

    def mounted(self, dev, target, root="/", opts="rw,relatime", majmin=None):
        """Somebody else has mounted DEV at TARGET, a real folder."""
        self.mounts.append({"dev": dev, "at": str(target), "root": root, "opts": opts, "majmin": majmin or "8:%d" % len(self.mounts)})
        self.write_mounts()

    def write_mounts(self):
        def esc(s):
            return "".join("\\%03o" % ord(c) if c in " \t\n\\" else c for c in s)
        with open(self.t / "mountinfo", "w", errors="surrogateescape") as f:
            for i, m in enumerate(self.mounts):
                f.write("%d 1 %s %s %s %s shared:1 - ext4 %s rw\n" % (i + 30, m["majmin"], esc(m["root"]), esc(m["at"]), m["opts"], esc(m["dev"])))

    def ours(self):
        return [m for m in self.mounts if m["at"].startswith(str(self.t / "base"))]

    def run(self, argv, **kw):
        out, rc = "", 0
        if argv[0] in ("mount", "umount"):
            self.calls.append(argv)
            assert kw["env"]["LC_ALL"] == "C", "the reasons are read, so they have to be in English"
            out = getattr(self, argv[0])(argv[1:])
            rc = 32 if out else 0
            self.write_mounts()
        elif argv[0] == "lsblk":
            out = json.dumps({"blockdevices": self.tops})
        elif argv[0] == "blkid":
            out = self.subs.get(argv[-1], "")
        elif argv[0] in ("pvs", "lvs"):
            assert argv[1:-1] == ["--readonly", "--noheadings", "--separator", "\t", "-o"], argv
            if self.no_lvm:
                raise FileNotFoundError(2, "No such file or directory", argv[0])
            want = {"pvs": "pv_name,vg_uuid", "lvs": "vg_uuid,lv_dm_path,lv_layout"}[argv[0]]
            assert argv[-1] == want, argv
            # As the real ones: an indent, and a failure where a disk of a group is gone.
            out, rc = "".join("  %s\n" % x for x in getattr(self, argv[0])), 5
        else:
            raise AssertionError("the search ran %s" % argv)
        return subprocess.CompletedProcess(argv, rc, out, out)

    def show(self, src, at):
        fifos = []      # copytree doesn't take them

        def ignore(d, names):
            here = [n for n in names if stat.S_ISFIFO(os.lstat(os.path.join(d, n)).st_mode)]
            fifos.extend(os.path.relpath(os.path.join(d, n), src) for n in here)
            return here
        shutil.copytree(src, at, symlinks=True, dirs_exist_ok=True, ignore=ignore)
        for f in fifos:
            os.mkfifo(os.path.join(at, f))

    def mount(self, a):
        at = a[-1]
        if a[0] == "--bind":
            src = [m for m in self.mounts if m["at"] == a[1]][-1]
            self.show(a[1], at)
            self.mounts.append(dict(src, at=at))
            return ""
        if a[:2] == ["-o", "remount,bind,ro" + SAFE]:
            if not self.stays_rw:
                self.mounts[-1]["opts"] = "ro,nosuid,nodev,noexec"
            return self.fail.get("remount", "")
        assert (a[0], a[2], len(a)) == ("-t", "-o", 6), a
        fs, opts, dev = a[1], a[3], a[4]
        if dev in self.fail:
            return "mount: %s: %s\n       dmesg(1) may have more information.\n" % (at, self.fail[dev])
        if dev in self.fs:
            self.show(self.fs[dev], at)
        else:
            files = self.isos.get(Path(dev).read_text())
            if files is None or files.get("fs", "iso9660") != fs:
                return ("mount: %s: wrong fs type, bad option, bad superblock on /dev/loop9, missing codepage or "
                        "helper program, or other error.\n" % at)
            self.fill(at, {k: v for k, v in files.items() if k != "fs"})
        back = dev
        if "loop" in opts.split(","):
            d = self.t / "sys" / ("loop%d" % self.loops) / "loop"
            d.mkdir(parents=True)
            (d / "backing_file").write_text(dev + "\n", errors="surrogateescape")
            dev = "/dev/loop%d" % self.loops
            self.loops += 1
        self.mounts.append({"dev": dev, "back": back, "at": at, "root": "/", "opts": opts, "majmin": "7:%d" % len(self.calls)})
        return ""

    def umount(self, a):
        assert len(a) == 1 and a[0].startswith(str(self.t / "base") + "/"), "only what the search mounted: %s" % a
        if a[0] in self.held or any(m.get("back", "").startswith(a[0] + "/") for m in self.mounts):
            return "umount: %s: target is busy.\n" % a[0]
        i = max(i for i, m in enumerate(self.mounts) if m["at"] == a[0])
        del self.mounts[i]
        for n in os.listdir(a[0]):
            p = os.path.join(a[0], n)
            shutil.rmtree(p) if os.path.isdir(p) and not os.path.islink(p) else os.unlink(p)
        return ""


class Base(unittest.TestCase):
    def setUp(self):
        self.t = Path(os.path.realpath(tempfile.mkdtemp(prefix="bko-mondo-scan-")))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = World(self.t)
        self.base = str(self.t / "base")
        for k, v in (("SYS_BLOCK", self.t / "sys"), ("SYS_BTRFS", self.t / "btrfs"), ("MOUNTINFO", self.t / "mountinfo"),
                     ("UDEV_DATA", self.t / "udev")):
            p = mock.patch.object(store, k, str(v))
            p.start()
            self.addCleanup(p.stop)
        p = mock.patch.object(store.subprocess, "run", self.w.run)
        p.start()
        self.addCleanup(p.stop)

    def main(self, *args):
        """(exit status, stdout, stderr)"""
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                rc = store.main(list(args))
            except SystemExit as e:
                rc = e.code
        return rc, out.getvalue(), err.getvalue()

    def scan(self, *args):
        rc, out, self.err = self.main("scan", "--mondo", "--base", self.base, *args)
        self.assertEqual(rc, 0, self.err)
        for a in self.w.calls:
            if a[0] == "mount" and a[1] != "--bind":
                o = a[a.index("-o") + 1].split(",")
                self.assertTrue({"ro", "nodev", "nosuid", "noexec"} <= set(o) and "rw" not in o, a)
        for m in self.w.ours():
            self.assertIn("ro", m["opts"].split(","), "nothing is left mounted writable")
        doc = json.loads(out)
        self.assertEqual((doc["format"], doc["schema"], doc["base"]), ("bko-store-mondo", 1, self.base))
        self.assertEqual([m["id"] for m in doc["media"]], list(range(len(doc["media"]))))
        named = {d for x in doc["looked_at"] + doc["not_looked_at"] + doc["media"] for d in x["disks"]}
        self.assertEqual({d["name"] for d in doc["disks"]}, named, "each disk that is named, and no other")
        return doc

    def release(self, *keep):
        rc, out, _ = self.main("release", "--mondo", "--base", self.base, *(x for k in keep for x in ("--keep", k)))
        return rc, [l.replace(self.base + "/", "") for l in out.splitlines()]

    def one(self, files, fstype="ext4", **more):
        """/dev/sdb with a file system on /dev/sdb1 that has FILES."""
        self.w.real("sdb")
        self.w.tops.append(disk("/dev/sdb", part("/dev/sdb1", fstype, **more)))
        return self.w.put("/dev/sdb1", files)

    def names(self, doc):
        return [(m["folder"], m["name"]) for m in doc["media"]]

    def codes(self, doc):
        return {x["device"]: x["code"] for x in doc["not_looked_at"]}


class Media(Base):
    def test_the_whole_document(self):
        self.one({"backups/mondorescue-1.iso": medium()}, label="backups", uuid="u-1", size=2000)
        doc = self.scan("--json")
        self.assertEqual(doc, {
            "format": "bko-store-mondo", "schema": 1, "base": self.base, "drives": 0,
            "disks": [{"name": "/dev/sdb", "type": "disk", "model": "Disk b", "serial": "Sb", "size_bytes": 1000, "tran": "usb"}],
            "looked_at": [{"device": "/dev/sdb1", "fstype": "ext4", "label": "backups", "uuid": "u-1", "size_bytes": 2000,
                           "disks": ["/dev/sdb"], "how": "mount", "iso_files": 1, "media": 1}],
            "not_looked_at": [], "limits": [], "bad_isos": [],
            "media": [{"id": 0, "kind": "iso_file", "device": "/dev/sdb1", "fstype": "ext4", "label": "backups",
                       "disks": ["/dev/sdb"], "folder": "/backups", "name": "mondorescue-1.iso", "size_bytes": 6,
                       "mtime_ns": 1766836200000000000, "mounted_at": self.base + "/iso/0",
                       "fs_mounted_at": self.base + "/fs/sdb1", "loop": "/dev/loop1", "number": 1, "last": True,
                       "serial": "aaaa...word.", "hostname": "deb13", "made": MADE, "records": True}]})
        self.assertEqual(self.err, "bko-store: looking at /dev/sdb1\n")
        self.assertEqual([m["at"] for m in self.w.ours()], [self.base + "/fs/sdb1", self.base + "/iso/0"], "they stay mounted")

    def test_four_folders_down_and_no_deeper(self):
        self.one({"a/b/c/d/x.iso": medium(), "a/b/c/d/e/y.iso": medium(), "top.iso": medium(),
                  "m/n/o/p/archives/THIS-CD-NUMBER": b"2", "m/n/o/q/r/archives/THIS-CD-NUMBER": b"3"})
        doc = self.scan()
        self.assertEqual(self.names(doc), [("/", "top.iso"), ("/a/b/c/d", "x.iso"), ("/m/n/o", "p")], "the higher ones first")
        self.assertEqual(doc["limits"], [{"device": "/dev/sdb1", "what": "folders", "max": 4}])

    def test_folders_that_are_too_far_down_are_told(self):
        """It won't pass over a backup that is too far down as if there were nothing."""
        self.one({"home/ann/old/pc/mondo/2019/x.iso": medium()})
        doc = self.scan()
        self.assertEqual((doc["media"], doc["limits"]), ([], [{"device": "/dev/sdb1", "what": "folders", "max": 4}]))

    def test_nothing_further_down_is_no_limit(self):
        """Files in the last folder, a medium's own folders, a link and another file system aren't folders to look into."""
        top = self.one({"a/b/c/d/x.txt": b"", "a/b/c/m/archives/THIS-CD-NUMBER": b"1", "a/b/c/m/deep/er/x": b"", "a/b/c/d/l": ("link", "/")})
        self.assertEqual(self.scan()["limits"], [])
        (top / "a/b/c/d/other").mkdir()
        self.assertEqual(len(self.scan()["limits"]), 1)
        for mounts, deeper in (((), True), ((str(top / "a/b/c/d/other"),), False)):
            self.assertEqual("deeper" in [x[0] for x in store.mondo_look(str(top), set(mounts))], deeper)

    def test_both_limits(self):
        self.one({**{"%03d.iso" % i: {"x": b""} for i in range(201)}, "a/b/c/d/e/x": b""})
        self.assertEqual([x["what"] for x in self.scan()["limits"]], ["iso_files", "folders"])

    def test_the_name_doesnt_matter_but_its_end(self):
        self.one({"holiday photos.ISO": medium(1, False), "Копия.iso": medium(2), "disc.img": medium(), "notiso": medium()})
        doc = self.scan()
        self.assertEqual([(m["name"], m["number"], m["last"]) for m in doc["media"]],
                         [("holiday photos.ISO", 1, False), ("Копия.iso", 2, True)])

    def test_a_name_that_isnt_utf8(self):
        self.one({b"caf\xe9/b\xfcp-1.iso": medium()})
        rc, out, _ = self.main("scan", "--mondo", "--base", self.base)
        self.assertTrue(rc == 0 and out.isascii())
        m = json.loads(out)["media"][0]
        self.assertEqual(os.fsencode(m["folder"] + "/" + m["name"]), b"/caf\xe9/b\xfcp-1.iso")

    def test_an_iso_file_that_isnt_mondos_is_let_go_of_at_once(self):
        self.one({"1.iso": {"install/linux": b"x"}, "2.iso": medium(), "3.iso": {"x": b""}, "4.iso": medium(2)})
        doc = self.scan()
        self.assertEqual([(m["name"], m["mounted_at"]) for m in doc["media"]],
                         [("2.iso", self.base + "/iso/0"), ("4.iso", self.base + "/iso/1")], "its place is used again")
        self.assertEqual((doc["looked_at"][0]["iso_files"], doc["bad_isos"]), (4, []))
        first = self.base + "/iso/0"
        self.assertEqual([a[0] for a in self.w.calls if a[-1] == first], ["mount", "umount", "mount"])

    def test_an_iso_file_that_cant_be_mounted_is_named(self):
        self.one({"empty.iso": b"", "old/half.iso": b"cut", "good.iso": medium()})
        doc = self.scan()
        why = "wrong fs type, bad option, bad superblock"
        self.assertEqual(doc["bad_isos"], [{"device": "/dev/sdb1", "path": "/empty.iso", "why": why, "size_bytes": 0},
                                           {"device": "/dev/sdb1", "path": "/old/half.iso", "why": why, "size_bytes": 3}])
        self.assertEqual(self.names(doc), [("/", "good.iso")])
        self.assertEqual([a[2] for a in self.w.calls if a[-2].endswith("half.iso")], ["iso9660", "udf"])

    def test_a_udf_iso_file(self):
        self.one({"a.iso": medium(fs="udf")})
        self.assertEqual(len(self.scan()["media"]), 1)

    def test_what_counts_as_a_medium(self):
        good = {"g1": b"1", "g2": b" 12\n", "g3": b"4294967295"}
        bad = {"b0": b"", "b1": b"0", "b2": b"x", "b3": b"1 2", "b4": b"-1", "b5": b"4294967296", "b6": b"1" + b" " * 4096,
               "b7": "\u0661".encode(), "b8": ("link", "../../g1/archives/THIS-CD-NUMBER")}
        self.one({**{"%s/archives/THIS-CD-NUMBER" % k: v for k, v in {**good, **bad}.items()},
                  "b9/archives/THIS-CD-NUMBER/x": b"1", "c0/archives": ("link", "../g1/archives")})
        os.mkdir(self.w.fs["/dev/sdb1"] / "c1")
        os.mkdir(self.w.fs["/dev/sdb1"] / "c1/archives")
        os.mkfifo(self.w.fs["/dev/sdb1"] / "c1/archives/THIS-CD-NUMBER")
        doc = self.scan()
        self.assertEqual([(m["name"], m["number"]) for m in doc["media"]], [("g1", 1), ("g2", 12), ("g3", 4294967295)])
        self.assertEqual(doc["not_looked_at"], [], "what is no medium is no fault either")

    def test_no_symbolic_link_is_followed(self):
        outside = self.t / "outside"
        self.w.fill(outside, medium())
        self.one({"real/x.iso": medium(), "a.iso": ("link", "real/x.iso"), "b": ("link", "real"), "c": ("link", str(outside))})
        self.assertEqual(self.names(self.scan()), [("/real", "x.iso")])

    def test_no_other_mount_is_entered(self):
        self.one({"here/x.iso": medium(), "other/y.iso": medium()})
        with mock.patch.object(store, "mountinfo_targets", lambda: [self.base + "/fs/sdb1/other"]):
            self.assertEqual(self.names(self.scan()), [("/here", "x.iso")])

    def test_kinds_and_places(self):
        self.w.real("sdb", "sdc", "sdd", "sr0", "sr1")
        self.w.tops += [disk("/dev/sdb", part("/dev/sdb1", "ext4")), disk("/dev/sdc", part("/dev/sdc1", "vfat")),
                        disk("/dev/sdd", part("/dev/sdd1", "iso9660", uuid="i"), part("/dev/sdd2", "vfat", uuid="e"),
                             fstype="iso9660", uuid="i"),
                        disk("/dev/sr0", type="rom", fstype="iso9660"), disk("/dev/sr1", type="rom")]
        self.w.put("/dev/sdb1", {"old/disc/" + k: v for k, v in medium(serial=None).items()})
        # What is in a medium, or beside its folders, isn't looked at.
        self.w.put("/dev/sdc1", {**medium(2, False), "sub/x.iso": medium()})
        self.w.put("/dev/sdd", medium(3))
        self.w.put("/dev/sdd2", {"efi/boot": b""})
        self.w.put("/dev/sr0", medium(4))
        doc = self.scan()
        fs = self.base + "/fs/"
        self.assertEqual([(m["kind"], m["device"], m["folder"], m["name"], m["mounted_at"], m["fs_mounted_at"], m["loop"], m["size_bytes"],
                           m["mtime_ns"], m["number"]) for m in doc["media"]],
                         [("folder", "/dev/sdb1", "/old", "disc", fs + "sdb1/old/disc", fs + "sdb1", None, None, None, 1),
                          ("folder", "/dev/sdc1", None, None, fs + "sdc1", fs + "sdc1", None, None, None, 2),
                          ("written", "/dev/sdd", None, None, fs + "sdd", fs + "sdd", None, None, None, 3),
                          ("disc", "/dev/sr0", None, None, fs + "sr0", fs + "sr0", None, None, None, 4)])
        self.assertEqual([x["device"] for x in doc["looked_at"]], ["/dev/sdb1", "/dev/sdc1", "/dev/sdd", "/dev/sdd2", "/dev/sr0"],
                         "the ISO's own partition is the disk once more")
        self.assertIsNone(doc["media"][0]["serial"])
        self.assertEqual(doc["drives"], 2, "with a disc or without")
        self.assertEqual({d["name"]: d["type"] for d in doc["disks"]}["/dev/sr0"], "rom")

    def test_an_iso_file_on_a_disk_whose_partition_someone_has_mounted(self):
        # The kernel then refuses the whole disk: their mount shows the same.
        self.w.real("sdb")
        self.w.tops.append(disk("/dev/sdb", part("/dev/sdb1", "iso9660", uuid="i"), fstype="iso9660", uuid="i"))
        self.w.fill(self.t / "theirs", medium())
        self.w.mounted("/dev/sdb1", self.t / "theirs", opts="ro")
        doc = self.scan()
        self.assertEqual([(x["device"], x["how"]) for x in doc["looked_at"]], [("/dev/sdb", "bind")])
        self.assertEqual([(m["kind"], m["device"]) for m in doc["media"]], [("written", "/dev/sdb")])

    def test_iso_files_on_a_disc(self):
        self.w.real("sr0")
        self.w.tops.append(disk("/dev/sr0", type="rom", fstype="udf"))
        self.w.put("/dev/sr0", {"m-1.iso": medium()})
        self.assertEqual([(m["kind"], m["folder"], m["disks"]) for m in self.scan()["media"]], [("iso_file", "/", ["/dev/sr0"])])

    def test_a_drive_that_lsblk_doesnt_list_counts(self):
        self.w.real("sr0")
        self.assertEqual(self.scan()["drives"], 1)

    def test_all_media_are_told_and_none_is_judged(self):
        # Two backups in one folder; one that is on two disks; a second copy; a number twice; one
        # missing; no last one.  Which of these can be restored is bko-mondo-guide's to say.
        self.one({"two/a-1.iso": medium(serial="A"), "two/b-1.iso": medium(serial="B"),
                  "split/c-1.iso": medium(1, False, "C"),
                  "twice/d-1.iso": medium(1, False, "D"), "twice/d-2.iso": medium(2, True, "D"), "twice/e-2.iso": medium(2, True, "D"),
                  "gap/f-1.iso": medium(1, False, "F"), "gap/f-3.iso": medium(3, False, "F")})
        self.w.real("sdc")
        self.w.tops.append(disk("/dev/sdc", part("/dev/sdc1", "ntfs")))
        self.w.put("/dev/sdc1", {"c-2.iso": medium(2, True, "C"), "copy/a-1.iso": medium(serial="A")})
        doc = self.scan()
        self.assertEqual([(m["device"][-4:], m["folder"], m["serial"], m["number"], m["last"]) for m in doc["media"]], [
            ("sdb1", "/gap", "F", 1, False), ("sdb1", "/gap", "F", 3, False), ("sdb1", "/split", "C", 1, False),
            ("sdb1", "/twice", "D", 1, False), ("sdb1", "/twice", "D", 2, True), ("sdb1", "/twice", "D", 2, True),
            ("sdb1", "/two", "A", 1, True), ("sdb1", "/two", "B", 1, True),
            ("sdc1", "/", "C", 2, True), ("sdc1", "/copy", "A", 1, True)])
        self.assertEqual([m["mounted_at"] for m in doc["media"]], ["%s/iso/%d" % (self.base, i) for i in range(10)])

    def test_the_disk_of_an_incomplete_backup_is_named(self):
        # No target may be a disk with any Mondo medium (mondo-guided.md, rule 3).
        self.one({"m-2.iso": medium(2, False, None)})
        doc = self.scan()
        self.assertEqual([(m["number"], m["records"], m["made"], m["disks"]) for m in doc["media"]], [(2, False, None, ["/dev/sdb"])])
        self.assertIn(self.base + "/fs/sdb1", [m["at"] for m in self.w.ours()])

    def test_two_hundred_iso_files_and_no_more(self):
        self.one({**{"%03d.iso" % i: {"x": b""} for i in range(300)}, "disc/archives/THIS-CD-NUMBER": b"1"})
        doc = self.scan()
        self.assertEqual(doc["limits"], [{"device": "/dev/sdb1", "what": "iso_files", "max": 200}])
        self.assertEqual(doc["looked_at"][0]["iso_files"], 200)
        self.assertEqual(self.names(doc), [("/", "disc")], "a folder costs no mount: they are looked at all the same")
        self.assertFalse([a for a in self.w.calls if a[-2].endswith("/200.iso")])

    def test_exactly_two_hundred_is_no_limit(self):
        self.one({"%03d.iso" % i: {"x": b""} for i in range(200)})
        self.assertEqual(self.scan()["limits"], [])

    def test_when_it_was_made(self):
        def made(**kw):
            f = self.t / "all.tar.gz"
            f.write_bytes(kw.pop("raw", None) or records(**kw))
            return store.mondo_made(os.open(f, os.O_RDONLY))
        self.assertEqual(made(), MADE)
        self.assertEqual(made(name="tmp/mondorestore.cfg", cfg="acl true\ndatestamp  x y \nz 1\n"), "x y")
        self.assertIsNone(made(cfg="datestamp \n"))
        self.assertIsNone(made(cfg="acl true\n"))
        self.assertIsNone(made(name="./tmp/other"))
        self.assertIsNone(made(raw=b"not gzip"))
        self.assertIsNone(made(raw=gzip.compress(b"not tar" * 500)))
        self.assertIsNone(made(raw=records(before=1 << 20)[:600]), "cut off")
        with mock.patch.object(store, "MONDO_RECORDS_MAX", 1 << 20):
            self.assertIsNone(made(before=2 << 20))
            self.assertEqual(made(before=1 << 19), MADE)

    def test_what_is_unpacked_has_a_limit(self):
        """However it is asked for: a small file can unpack to more than the memory."""
        def of(n, left):
            return store.Capped(io.BytesIO(bytes(n)), left)
        self.assertEqual((len(of(10, 10).read()), len(of(10, 10).read(99))), (10, 10))
        for sizes in ((), (99,), (6, 6), (6, -1)):
            f = of(100, 10)
            with self.assertRaises(ValueError, msg=sizes):
                for n in sizes or (-1,):
                    f.read(n)
            self.assertLessEqual(f.f.tell(), 11, "no more than that was read")
        self.one({"m.iso": medium()})
        with mock.patch.object(store, "MONDO_RECORDS_MAX", 600):
            m = self.scan()["media"][0]
        self.assertEqual((m["records"], m["made"]), (True, None))

    def test_records_that_are_no_file(self):
        top = self.one({"archives/THIS-CD-NUMBER": b"1", "images/x": b""})
        os.mkdir(top / "images/all.tar.gz")
        self.assertEqual((lambda m: (m["records"], m["made"]))(self.scan()["media"][0]), (False, None))

    def test_damaged_records_cost_the_date_alone(self):
        self.one({"m.iso": medium(**{"images/all.tar.gz": b"junk", "HOSTNAME": b"h" * 300 + b"\nsecond\n"})})
        m = self.scan()["media"][0]
        self.assertEqual((m["records"], m["made"], m["hostname"], m["number"]), (True, None, "h" * 255, 1))


class Reading(Base):
    def test_the_options_of_every_file_system(self):
        want = {"ext2": "ro,loop", "ext3": "ro,noload,loop", "ext4": "ro,noload,loop", "xfs": "ro,norecovery,loop",
                "f2fs": "ro,norecovery,loop", "btrfs": "ro,rescue=nologreplay,subvolid=5", "exfat": "ro", "iso9660": "ro", "udf": "ro",
                "vfat": "ro,utf8", "ntfs": "ro,loop", "ntfs3": "ro,loop"}
        self.assertEqual(store.MONDO_OPTS, want)
        names = sorted(want)
        for i, fs in enumerate(names):
            d = "sd" + "bcdefghijklmno"[i]
            self.w.real(d)
            self.w.tops.append(disk("/dev/" + d, part("/dev/%s1" % d, fs)))
            self.w.put("/dev/%s1" % d, {"x": b""})
        self.scan()
        self.assertEqual({a[2]: a[4] for a in self.w.calls if a[0] == "mount"}, {fs: o + SAFE for fs, o in want.items()})
        self.assertEqual(self.w.ours(), [], "none has a medium, so none stays")
        self.assertEqual(os.listdir(self.base + "/fs"), [])

    def test_an_iso_file_is_mounted_read_only(self):
        self.one({"m.iso": medium()})
        self.scan()
        self.assertIn(["mount", "-t", "iso9660", "-o", "ro,loop" + SAFE, self.base + "/fs/sdb1/m.iso", self.base + "/iso/0"], self.w.calls)

    def test_the_other_scan_keeps_its_options(self):
        self.assertEqual((store.RO_OPTS["vfat"], store.RO_OPTS["ntfs"]), ("ro", "ro"))
        self.assertFalse({"iso9660", "udf"} & set(store.RO_OPTS) or "rom" in store.KINDS)

    def test_what_someone_else_has_mounted_for_writing(self):
        self.one({"never": b"read"})
        at = self.t / "media" / "my disk"
        self.w.fill(at, {"m-1.iso": medium()})
        self.w.mounted("/dev/sdb1", at)
        doc = self.scan()
        fs = self.base + "/fs/sdb1"
        self.assertEqual(self.w.calls[:2], [["mount", "--bind", str(at), fs], ["mount", "-o", "remount,bind,ro" + SAFE, fs]])
        self.assertEqual((doc["looked_at"][0]["how"], doc["media"][0]["fs_mounted_at"]), ("bind", fs))
        self.assertEqual(self.release(), (0, ["released iso/0", "released fs/sdb1"]))
        self.assertEqual([(m["at"], m["opts"]) for m in self.w.mounts], [(str(at), "rw,relatime")], "theirs is as it was")

    def test_a_mount_through_a_loop_device_is_found_too(self):
        self.one({"never": b"read"})
        d = self.t / "sys" / "loop7" / "loop"
        d.mkdir(parents=True)
        (d / "offset").write_text("0\n")
        (d / "backing_file").write_text("/dev/sdb1\n")
        self.w.tops.append(part("/dev/loop7", "ext4", type="loop"))
        at = self.t / "theirs"
        self.w.fill(at, {"m-1.iso": medium()})
        self.w.mounted("/dev/loop7", at)
        doc = self.scan()
        self.assertEqual([(x["device"], x["how"], x["media"]) for x in doc["looked_at"]], [("/dev/sdb1", "bind", 1)])

    def test_the_mount_that_shows_all_of_it_is_taken(self):
        self.one({}, "btrfs", uuid="b")
        for n, root in (("home", "/@home"), ("all", "/")):
            self.w.fill(self.t / n, {n + ".iso": medium()})
            self.w.mounted("/dev/sdb1", self.t / n, root, majmin="0:44")
        self.assertEqual(self.names(self.scan()), [("/", "all.iso")])

    def test_all_of_a_btrfs_is_searched_when_one_subvolume_is_mounted(self):
        """It will search the whole of a btrfs of which only one subvolume is mounted, and leave that mount as it is."""
        self.one({"@home/a.iso": medium(), "@backups/m.iso": medium()}, "btrfs", uuid="b")
        self.w.fill(self.t / "home", {"a.iso": medium()})
        self.w.mounted("/dev/sdb1", self.t / "home", "/@home", majmin="0:44")
        doc = self.scan()
        self.assertEqual(self.names(doc), [("/@backups", "m.iso"), ("/@home", "a.iso")])
        self.assertEqual((doc["not_looked_at"], doc["looked_at"][0]["how"]), ([], "mount"))
        self.assertIn(["mount", "-t", "btrfs", "-o", "ro,subvolid=5" + SAFE, "/dev/sdb1", self.base + "/fs/sdb1"], self.w.calls)
        self.release()
        self.assertEqual([(m["at"], m["root"]) for m in self.w.mounts], [(str(self.t / "home"), "/@home")])

    def test_a_part_of_a_file_system_is_said_to_be_one(self):
        """It will say so where only the mounted part of a file system could be searched."""
        for fs in ("btrfs", "ext4"):
            with self.subTest(fs):
                self.w.tops, self.w.mounts = [], []
                self.one({"m.iso": medium()}, fs, uuid="b") if fs == "btrfs" else self.w.tops.append(disk("/dev/sdb", part("/dev/sdb1", fs)))
                shutil.rmtree(self.t / "home", True)
                self.w.fill(self.t / "home", {"a.iso": medium(), "bad/x": b""})
                self.w.mounted("/dev/sdb1", self.t / "home", "/@home", majmin="0:44")
                self.w.fail["/dev/sdb1"] = "device is busy"
                real = os.scandir

                def scandir(p):
                    if str(p).endswith("/bad"):
                        raise OSError(5, "Input/output error")
                    return real(p)
                with mock.patch.object(store.os, "scandir", scandir):
                    doc = self.scan()
                self.assertEqual((self.names(doc), doc["looked_at"][0]["how"]), ([("/", "a.iso")], "bind"))
                self.assertEqual([(x["device"], x["code"], x["disks"], x["why"]) for x in doc["not_looked_at"]],
                                 [("/dev/sdb1", "partial", ["/dev/sdb"], "only the part of it that is mounted (/@home) was searched"),
                                  ("/dev/sdb1", "read_failed", ["/dev/sdb"], "/bad can't be read: Input/output error")])
                self.release()

    def test_a_mount_that_another_one_hides(self):
        self.one({"never": b"read"})
        at = self.t / "mnt"
        self.w.fill(at, {"m.iso": medium()})
        self.w.mounted("/dev/sdb1", at)
        self.w.mounted("/dev/sdz9", at)
        doc = self.scan()
        self.assertEqual([(x["code"], x["why"]) for x in doc["not_looked_at"]],
                         [("mount_failed", "it is mounted, but another mount hides it")])
        self.assertEqual((doc["media"], self.w.ours()), ([], []))

    def test_a_bind_that_cant_be_made_read_only_is_let_go(self):
        self.one({})
        self.w.fill(self.t / "mnt", {"m.iso": medium()})
        self.w.mounted("/dev/sdb1", self.t / "mnt")
        self.w.fail["remount"] = "mount: no"
        for self.w.stays_rw in (False, True):
            doc = self.scan()
            self.assertEqual((self.codes(doc), doc["media"], self.w.ours()), ({"/dev/sdb1": "mount_failed"}, [], []))
            self.w.fail.clear()

    def test_another_searchs_mounts_are_passed_over(self):
        self.one({"m.iso": medium()})
        self.w.mounted("/dev/sdb1", "/run/bko-store/tty1/sdb1", opts="ro")
        self.assertEqual(self.scan()["looked_at"][0]["how"], "mount")
        self.assertTrue(store.foreign(store.MONDO_ROOT + "/fs/sdb1", store.SCAN_ROOT), "and they pass over these")
        self.assertTrue(store.foreign(store.MONDO_ROOT + "/fs/sdb1", store.SCAN_ROOT + "/tty1"))

    def test_scans_release_leaves_these_mounts_alone(self):
        self.one({"m.iso": medium()})
        self.scan()
        self.assertEqual(store.release(str(self.t)), [])
        self.assertEqual(store.release(self.base), [])


class Disks(Base):
    def lvm(self, *disks):
        """A volume on the first partition of each of DISKS."""
        lv = part("/dev/dm-0", "xfs", name="/dev/mapper/vg-lv", type="lvm", uuid="x")
        for d in disks:
            self.w.real(d)
            self.w.tops.append(disk("/dev/" + d, part("/dev/%s1" % d, "LVM2_member", lv)))
        self.w.put("/dev/dm-0", {"m.iso": medium()})
        self.w.slaves("dm-0", *(d + "1" for d in disks))

        self.w.pvs = ["/dev/%s1\tid-1" % d for d in disks]
        self.w.lvs = ["id-1\t/dev/mapper/vg-lv\tlinear"]

    def test_a_group_of_which_a_volume_isnt_active(self):
        """It won't count a group as searched because one of its volumes is active."""
        some = "some volumes of its LVM group aren't active, not looked at"
        unknown = "part of an LVM group of which it can't be told whether all volumes are active"
        self.lvm("sdb", "sdc")
        self.assertEqual(self.scan()["not_looked_at"], [])
        good, pvs = self.w.lvs, self.w.pvs
        for lvs, why in ((good + ["id-1\t/dev/mapper/vg-old\tlinear"], some), (good + ["id-1\t/dev/mapper/vg-t1\tthin,sparse"], some),
                         (good + ["id-1\t/dev/mapper/vg-pool\tthin,pool", "id-2\t/dev/mapper/other-x\tlinear"], None),
                         ([], unknown), (["id-2\t/dev/mapper/other-x\tlinear"], unknown)):
            self.w.lvs = lvs
            doc = self.scan()
            self.assertEqual([(x["device"], x["disks"], x["code"], x["why"]) for x in doc["not_looked_at"]],
                             [("/dev/%s1" % d, ["/dev/" + d], "lvm", why) for d in ("sdb", "sdc") if why], lvs)
            self.assertEqual(len(doc["media"]), 1, "the active one is searched all the same")
        self.w.lvs, self.w.pvs = good, pvs[:1]
        self.assertEqual([(x["device"], x["why"]) for x in self.scan()["not_looked_at"]], [("/dev/sdc1", unknown)])
        self.w.pvs, self.w.no_lvm = pvs, True
        self.assertEqual([x["why"] for x in self.scan()["not_looked_at"]], [unknown] * 2)

    def test_the_stick_isnt_looked_at(self):
        for i, name in enumerate(("sdb", "/dev/sdb", "/dev/sdb1")):
            if not i:
                self.one({"m.iso": medium()})
            doc = self.scan("--exclude-disk", name)
            self.assertEqual((doc["media"], doc["looked_at"], doc["not_looked_at"], self.w.calls), ([], [], [], []))

    def test_more_than_one_disk_can_be_left_out(self):
        self.one({"m.iso": medium()})
        self.w.real("sdc", "sdd")
        self.w.tops += [disk("/dev/sdc", fstype="ext4"), disk("/dev/sdd", fstype="ext4")]
        self.w.put("/dev/sdd", {"m.iso": medium()})
        doc = self.scan("--exclude-disk", "sdb", "--exclude-disk", "/dev/sdc")
        self.assertEqual([x["device"] for x in doc["looked_at"]], ["/dev/sdd"])

    def test_a_stick_that_was_pulled(self):
        self.one({"m.iso": medium()})
        self.assertEqual(len(self.scan("--exclude-disk", "/dev/sdq")["media"]), 1)
        self.assertIn("--exclude-disk /dev/sdq: there is no such disk now", self.err)

    def test_a_volume_partly_on_the_stick_isnt_looked_at(self):
        self.lvm("sdb", "sdc")
        doc = self.scan("--exclude-disk", "sdc")
        self.assertEqual((doc["looked_at"], self.w.calls), ([], []))

    def test_a_btrfs_partly_on_the_stick_isnt_looked_at_and_is_named(self):
        self.w.real("sdb", "sdc")
        self.w.tops += [disk("/dev/" + d, part("/dev/%s1" % d, "btrfs", uuid="b")) for d in ("sdb", "sdc")]
        doc = self.scan("--exclude-disk", "sdc")
        self.assertEqual((self.codes(doc), self.w.calls), ({"/dev/sdb1": "copy"}, []))
        self.assertEqual(doc["not_looked_at"][0]["why"], "the same file system as on /dev/sdc1, which isn't looked at")

    def test_what_isnt_a_real_disk_is_passed_over(self):
        self.w.tops += [disk("/dev/zram0", fstype="ext4"), disk("/dev/nbd0", part("/dev/nbd0p1", "ext4")),
                        part("/dev/loop0", "iso9660", type="loop")]
        self.w.real("loop0")
        doc = self.scan()
        self.assertEqual((doc["looked_at"], doc["not_looked_at"], doc["disks"], self.w.calls), ([], [], [], []))

    def test_every_disk_under_a_volume_is_named(self):
        self.lvm("sdb", "sdc")
        doc = self.scan()
        self.assertEqual([(m["device"], m["disks"], m["fs_mounted_at"]) for m in doc["media"]],
                         [("/dev/dm-0", ["/dev/sdb", "/dev/sdc"], self.base + "/fs/dm-0")])
        self.assertEqual(doc["not_looked_at"], [], "the members are in use by a volume that was looked at")

    def test_every_disk_under_an_array_is_named_if_lsblk_shows_it_once(self):
        self.w.real("sdb", "sdc")
        md = part("/dev/md0", "ext4", type="raid1")
        self.w.tops += [disk("/dev/sdb", part("/dev/sdb1", "linux_raid_member", md)),
                        disk("/dev/sdc", part("/dev/sdc1", "linux_raid_member"))]
        self.w.slaves("md0", "sdb1", "sdc1")
        self.w.put("/dev/md0", {"m.iso": medium()})
        doc = self.scan()
        self.assertEqual(doc["media"][0]["disks"], ["/dev/sdb", "/dev/sdc"])
        self.assertEqual(doc["not_looked_at"], [])

    def test_a_btrfs_on_several_disks_is_looked_at_once(self):
        self.w.real("sdb", "sdc", "sdd")
        self.w.tops += [disk("/dev/" + d, part("/dev/%s1" % d, "btrfs", uuid=u)) for d, u in
                        (("sdb", "b"), ("sdc", "b"), ("sdd", "seed"))]
        # The kernel's list has a seed that it is built on, which has another UUID.
        for x in ("sdb1", "sdc1", "sdd1"):
            (self.t / "btrfs" / "b" / "devices" / x).mkdir(parents=True)
        self.w.subs.update({"/dev/sdb1": "one", "/dev/sdc1": "two"})
        self.w.put("/dev/sdb1", {"m.iso": medium()})
        doc = self.scan()
        self.assertEqual([(x["device"], x["disks"]) for x in doc["looked_at"]], [("/dev/sdb1", ["/dev/sdb", "/dev/sdc", "/dev/sdd"])])
        self.assertEqual(doc["not_looked_at"], [])

    def test_a_copy_of_a_btrfs_is_named_and_its_disk_held(self):
        self.w.real("sdb", "sdc")
        self.w.tops += [disk("/dev/" + d, part("/dev/%s1" % d, "btrfs", uuid="b")) for d in ("sdb", "sdc")]
        self.w.subs.update({"/dev/sdb1": "one", "/dev/sdc1": "one"})
        self.w.put("/dev/sdb1", {"m.iso": medium()})
        doc = self.scan()
        self.assertEqual((self.codes(doc), doc["media"][0]["disks"]), ({"/dev/sdc1": "copy"}, ["/dev/sdb", "/dev/sdc"]))

    def test_what_isnt_looked_at_is_named_with_the_reason(self):
        self.w.real("sdb")
        kinds = ["crypto_LUKS", "BitLocker", "LVM2_member", "linux_raid_member", "isw_raid_member", "zfs_member", "nilfs2",
                 "ntfs", "xfs", "swap", None]
        self.w.tops.append(disk("/dev/sdb", *(part("/dev/sdb%d" % i, fs) for i, fs in enumerate(kinds, 1)),
                                part("/dev/dm-9", "ext4", type="mpath"), part("/dev/sdb20", "LVM1_member")))
        self.w.fail = {"/dev/sdb8": "unknown filesystem type 'ntfs'.", "/dev/sdb9": "can't read superblock on /dev/loop3."}
        self.assertEqual(store.mount_said("mount: /m: failed to setup loop device for /m/x.iso.\n", "/m"), "failed to setup loop device")
        doc = self.scan()
        self.assertEqual({x["fstype"]: x["code"] for x in doc["not_looked_at"]},
                         {"crypto_LUKS": "encrypted", "BitLocker": "encrypted", "LVM2_member": "lvm", "LVM1_member": "lvm",
                          "linux_raid_member": "raid", "isw_raid_member": "raid", "zfs_member": "zfs", "nilfs2": "type",
                          "ext4": "type", "ntfs": "no_driver", "xfs": "mount_failed"})
        why = {x["device"]: x["why"] for x in doc["not_looked_at"]}
        self.assertEqual((why["/dev/sdb1"], why["/dev/sdb8"], why["/dev/sdb9"]),
                         ("encrypted, not looked at", "BackOtter can't read this kind of file system", "can't read superblock"))
        self.assertEqual(doc["looked_at"], [])
        self.assertEqual(os.listdir(self.base + "/fs"), [])

    def test_an_opened_luks_container_is_looked_into(self):
        self.w.real("sdb")
        self.w.tops.append(disk("/dev/sdb", part("/dev/sdb1", "crypto_LUKS", part("/dev/dm-1", "ext4", type="crypt"))))
        self.w.put("/dev/dm-1", {"m.iso": medium()})
        doc = self.scan()
        self.assertEqual((doc["media"][0]["disks"], doc["not_looked_at"]), (["/dev/sdb"], []))

    def test_a_folder_that_cant_be_read_is_told_and_the_rest_is_looked_at(self):
        self.one({"bad/x.iso": medium(), "good/y.iso": medium()})
        real = os.scandir

        def scandir(p):
            if str(p).endswith("/bad"):
                raise OSError(5, "Input/output error")
            return real(p)
        with mock.patch.object(store.os, "scandir", scandir):
            doc = self.scan()
        self.assertEqual([(x["device"], x["code"], x["why"]) for x in doc["not_looked_at"]],
                         [("/dev/sdb1", "read_failed", "/bad can't be read: Input/output error")])
        self.assertEqual((self.names(doc), doc["looked_at"][0]["media"]), ([("/good", "y.iso")], 1))

    @contextlib.contextmanager
    def opens_that_fail(self, which, number, text):
        """Only the search's own opens beneath a folder: WHICH(the folder, the name)."""
        beneath, real, top = store.open_beneath, os.open, []

        def opened(path, *a, **kw):
            if top and kw.get("dir_fd") is not None and which(top[-1], path):
                raise OSError(number, text)
            return real(path, *a, **kw)

        def within(at, rel):
            top.append(at)
            try:
                return beneath(at, rel)
            finally:
                top.pop()
        with mock.patch.object(store.os, "open", opened), mock.patch.object(store, "open_beneath", within):
            yield

    def test_a_medium_that_cant_be_opened(self):
        """An open that fails is no "there is nothing": a folder is named as one that can't be read, and an ISO file as a bad one."""
        self.one({"disc/archives/THIS-CD-NUMBER": b"1", "m.iso": medium(), "good/archives/THIS-CD-NUMBER": b"2"})
        for number, text in ((errno.EIO, "Input/output error"), (errno.EACCES, "Permission denied")):
            for part_ in ("archives", "THIS-CD-NUMBER"):
                with self.opens_that_fail(lambda top, name: name == part_ and (top.endswith("/disc") or "/iso/" in top), number, text):
                    doc = self.scan()
                self.assertEqual([(x["code"], x["why"]) for x in doc["not_looked_at"]], [("read_failed", "/disc can't be read: " + text)])
                self.assertEqual([(x["path"], x["why"]) for x in doc["bad_isos"]], [("/m.iso", "archives/THIS-CD-NUMBER can't be read: " + text)])
                self.assertEqual([m["name"] for m in doc["media"]], ["good"])

    def test_records_that_cant_be_opened(self):
        """The medium counts all the same: no disk with it may be erased."""
        self.one({"archives/THIS-CD-NUMBER": b"1", "images/all.tar.gz": records()})
        with self.opens_that_fail(lambda top, name: name == "all.tar.gz", errno.EIO, "Input/output error"):
            (m,) = self.scan()["media"]
        self.assertEqual((m["number"], m["records"], m["made"]), (1, True, None))

    def test_an_iso_file_whose_number_cant_be_read(self):
        self.one({"m.iso": medium()})
        real = store.mondo_medium

        def says(top):
            if "/iso/" in top:
                raise OSError(5, "Input/output error")
            return real(top)
        with mock.patch.object(store, "mondo_medium", says):
            doc = self.scan()
        self.assertEqual(doc["bad_isos"], [{"device": "/dev/sdb1", "path": "/m.iso",
                                            "why": "archives/THIS-CD-NUMBER can't be read: Input/output error",
                                            "size_bytes": os.lstat(self.t / "content/0/m.iso").st_size}])
        self.assertEqual(self.w.ours(), [])


class Closing(Base):
    def two(self):
        self.one({"a-1.iso": medium(serial="A"), "b-1.iso": medium(serial="B")})
        self.w.real("sdc")
        self.w.tops.append(disk("/dev/sdc", part("/dev/sdc1", "vfat")))
        self.w.put("/dev/sdc1", {"old/" + k: v for k, v in medium(serial="C").items()})
        return self.scan()["media"]

    def test_the_iso_files_go_before_their_file_systems(self):
        self.two()
        n = len(self.w.calls)
        self.assertEqual(self.release(), (0, ["released iso/1", "released iso/0", "released fs/sdc1", "released fs/sdb1"]))
        self.assertEqual([a[0] for a in self.w.calls[n:]], ["umount"] * 4)
        self.assertEqual(self.w.mounts, [])
        self.assertFalse(os.path.exists(self.base), "and the empty folders with them")

    def test_the_chosen_media_stay_and_what_they_are_on(self):
        a, _, _ = self.two()
        self.assertEqual(self.release(a["mounted_at"]), (0, ["released iso/1", "kept iso/0", "released fs/sdc1", "kept fs/sdb1"]))
        self.assertTrue(os.path.exists(a["mounted_at"] + "/archives/THIS-CD-NUMBER"))
        self.assertEqual(self.release(), (0, ["released iso/0", "released fs/sdb1"]))
        c = self.scan()["media"][2]
        self.assertEqual(self.release(c["mounted_at"]), (0, ["released iso/1", "released iso/0", "kept fs/sdc1", "released fs/sdb1"]),
                         "a medium that is a folder keeps its file system")

    def test_several_media_are_kept(self):
        a, b, c = self.two()
        rc, said = self.release(*(m["mounted_at"] for m in (a, b, c)))
        self.assertEqual((rc, {l.split()[0] for l in said}, len(said)), (0, {"kept"}, 4))

    def test_one_that_is_in_use(self):
        self.two()
        self.w.held.add(self.base + "/iso/1")
        rc, said = self.release()
        self.assertEqual((rc, [l.split(":")[0] for l in said]),
                         (1, ["busy iso/1", "released iso/0", "released fs/sdc1", "busy fs/sdb1"]))
        self.assertIn("target is busy", said[0])

    def test_nothing_to_close(self):
        self.assertEqual(self.release(), (0, []))

    def test_a_new_search_closes_the_last_ones_first(self):
        self.two()
        n = len(self.w.calls)
        media = self.scan()["media"]
        self.assertEqual([a[0] for a in self.w.calls[n:n + 4]], ["umount"] * 4)
        self.assertEqual(len(media), 3)
        self.assertEqual(len(self.w.ours()), 4, "none is mounted twice")

    def test_a_search_that_finds_the_last_ones_in_use(self):
        self.two()
        self.w.held.add(self.base + "/iso/0")
        rc, out, err = self.main("scan", "--mondo", "--base", self.base)
        self.assertEqual((rc, out), (1, ""))
        self.assertIn("still in use", err)

    def test_a_search_that_breaks_off_closes_what_it_opened(self):
        self.two()
        self.release()
        self.w.fail["/dev/sdc1"] = "no"
        # sdb1 and its ISO files are open when this goes wrong.
        with mock.patch.object(store, "mount_said", side_effect=KeyError), self.assertRaises(KeyError):
            self.main("scan", "--mondo", "--base", self.base)
        self.assertEqual(self.w.mounts, [])

    def test_the_place_of_one_that_cant_be_let_go_isnt_used_again(self):
        self.one({"1.iso": {"x": b""}, "2.iso": medium()})
        self.w.held.add(self.base + "/iso/0")
        doc = self.scan()
        self.assertEqual([(m["name"], m["mounted_at"]) for m in doc["media"]], [("2.iso", self.base + "/iso/1")])
        self.assertIn("iso/0 stays mounted: umount: ", self.err)

    def test_no_lsblk(self):
        with mock.patch.object(store.subprocess, "run", lambda *a, **k: subprocess.CompletedProcess(a, 1, "", "lsblk: no")):
            rc, out, err = self.main("scan", "--mondo", "--base", self.base)
        self.assertEqual((rc, out, err), (1, "", "bko-store: lsblk failed: lsblk: no\n"))

    def test_usage(self):
        for args in (["scan", "--mondo", "--no-mount"], ["scan", "--mondo", "--exclude-disk", ""], ["scan", "--mondo", "x"],
                     ["scan", "--mondo", "--keep", "/x"], ["release", "--mondo", "--exclude-disk", "sdb"]):
            rc, out, _ = self.main(*args, "--base", self.base)
            self.assertEqual((rc, out), (2, ""), args)
        self.assertEqual(self.w.calls, [])

    def test_without_mondo_nothing_of_this_is_done(self):
        self.one({"m.iso": medium()})
        rc, out, _ = self.main("scan", "--no-mount", "--base", self.base)
        self.assertEqual((rc, json.loads(out)), (0, {"format": "bko-store-scan", "schema": 1, "stores": [], "skipped": []}))
        self.assertEqual(self.w.calls, [])
        self.assertTrue(re.search(r"^  scan --mondo ", store.__doc__, re.M))


if __name__ == "__main__":
    unittest.main()
