#!/usr/bin/env python3
"""Tests stick-judge.py on a btrfs: the records of a real restore must be judged as they were,
and a fault planted in them must be found, each by itself.

  stick-judge-test.py DIR       DIR is what stick.sh leaves of the backup of debian13-sv by
                                Mondo 3.3 (with its --volumes, --changed, --truth and --key)

The restore of 2026-12-27 in the rescue image is COMPARE for one reason alone, KNOWN, and so it
has to be here (docs/design/mondo-testing.md, "lzop and btrfs in the image").

What it plants with is judge-test.py's.  Nothing in DIR is changed: a plant works on a
directory of links, in which the file that it changes is a copy, or on the records in memory.
It ends with 1 if a plant passes, or if the records themselves aren't judged as below.
"""
import importlib.util
import os
import re
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))


def module(name):
    spec = importlib.util.spec_from_file_location(name.replace("-", "_"), f"{HERE}/{name}.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


test, stick = module("judge-test"), module("stick-judge")
test.READS += ["src-truth.txt", "dst-truth.txt"]
BAD = "HARNESS", "COMPARE"
several, path, xattr, text = test.several, test.path, test.xattr, test.text


class Restore(test.Cell):
    def __init__(self, d):
        super().__init__(os.path.dirname(d), os.path.basename(d), "")
        self.kept = d

    def judged(self):
        return stick.judged(self.dir, test.judge, self.files, False)


def tree(v):
    return next(iter(v["btrfs"].values()))


def read(side, change):
    """CHANGE gets what volumes.py read of that SIDE."""
    return lambda c: change(c.files.volumes[side == "dst"])


def dump(change):
    """CHANGE gets the restored machine's dump of the btrfs."""
    return lambda c: c.json("dst-dump.json", lambda v: change(v["storage"]["btrfs"][0]))


def layout(change):
    return lambda c: c.json("layout.json", lambda v: change(v["storage"]["btrfs"][0]))


def drop(name):
    """Subvolume NAME isn't there on the restored machine."""
    return several(dump(lambda b: b.update(subvolumes=[x for x in b["subvolumes"] if x["path"].removeprefix("<FS_TREE>/") != name])),
                   read("dst", lambda v: tree(v)["subvolumes"].pop(name)))


def restored(name, **new):
    """Subvolume NAME has something else on the restored machine, by both records of it."""
    def one(b):
        x = next(x for x in b["subvolumes"] if x["path"].removeprefix("<FS_TREE>/") == name)
        x.update({"parent_uuid" if k == "snapshot_of" else k: v for k, v in new.items()})
    return several(dump(one), read("dst", lambda v: tree(v)["subvolumes"][name].update(new)))


def no_point(code):
    return lambda c: c.json("layout.json", lambda v: v["mondo"].update(open=[o for o in v["mondo"]["open"] if o["code"] != code]))


def without(n, *more):
    """No record by volumes.py of the source (0) or of what was restored (1)."""
    def plant(c):
        c.files.volumes[n] = None
        for name in more:
            os.remove(f"{c.dir}/{name}")
    return plant


def unpacked(n):
    """N files, as many bytes as they may have, aren't compressed any more."""
    def plant(c):
        now = c.files.volumes[1]["packed"]
        gone = {p for p in now if p in c.files.a and p in c.files.b and c.files.a[p]["size"] > 8192}
        assert len(gone) >= n
        gone = set(sorted(gone)[:n])
        c.files.volumes[1]["packed"] = [p for p in now if p not in gone]
    return plant


def marked(c):
    """Those that came back unpacked have the mark that they were tried, as by kernel 6.12."""
    now = set(c.files.volumes[1]["packed"])
    for p in c.files.volumes[0]["packed"]:
        if p in c.files.b and p not in now:
            c.path(p, flags=c.files.b[p]["flags"] | c.files.fsmeta.FS_NOCOMP_FL)


def logged(line):
    """Mondo's log has LINE too."""
    def plant(c):
        old = stick.mondo_log(c.dir)
        with open(c.own("medium/archives/0.mondoarchive.log"), "wb") as f:
            f.write(old + line)
    return plant


# The image's kernel, 7.3, leaves a small file unpacked that gets no smaller, and doesn't mark it.
KNOWN = r"^COMPARE files: compression lost 49\d\d of 38242 "
LOST = "guessed wrong", "open point btrfs_lost.*@byhand is lost, and 3 files in it.*@old is lost, and 3 files in it.*srv/nested is lost"
NOPOINT, OFF = "no open point names what became of these subvolumes", "restored subvolumes aren't what the layout says"
NORECORD = "a btrfs, and there is no record by volumes.py"
PLANTS = [
    # Name, what is planted, and the row that must be there: its class and its words.
    ("... the lost subvolumes", None, *LOST),
    ("... the default one", None, "guessed wrong", "open point btrfs_default.*@rootfs -> the top"),
    ("... the subvolumes that came back", None, "same", "^same machine 2 subvolumes"),
    ("... the btrfs's own number of its device", None, "named", "the UUID that a btrfs gives its only device.*UUID_SUB"),
    # The records.
    ("no volumes.py record of the source", without(0), "HARNESS", NORECORD),
    ("no volumes.py record of the source, and no key", without(0, "dst-dump.json"), "HARNESS", NORECORD),
    ("no volumes.py record of either side", several(without(0), without(1)), "HARNESS", NORECORD),
    ("no volumes.py record of what was restored", without(1), "HARNESS", "no record by volumes.py of what was restored"),
    ("the source's record is another machine's", read("src", lambda v: tree(v).update(uuid="0")), "HARNESS", "another machine's"),
    ("the source has one more btrfs", read("src", lambda v: v["btrfs"].update({"/more": {**tree(v), "uuid": "0"}})), "COMPARE", "a btrfs of the source that the layout hasn't"),
    ("another btrfs was restored", read("dst", lambda v: tree(v).update(uuid="0")), "COMPARE", "a btrfs that only the layout has"),
    ("the dump and the disk have other subvolumes", read("dst", lambda v: tree(v)["subvolumes"]["@home"].update(id=300)), "HARNESS", "the restored system: @home"),
    ("no word of GRUB's own block", read("dst", lambda v: v.pop("grubenv")), "HARNESS", "nothing of GRUB's grubenv"),
    # The subvolumes.
    ("@home is lost", drop("@home"), "COMPARE", f"{OFF}.*@home: the layout has it"),
    ("@home is lost, and the layout hasn't it either", several(drop("@home"), layout(lambda b: b["subvolumes"].pop(1))), "COMPARE", f"{NOPOINT}.*@home is lost"),
    ("no point says that the others are lost", no_point("btrfs_lost"), "COMPARE", f"{NOPOINT}.*@byhand is lost, and 3 files.*@old is lost.*snapshot, a snapshot, is lost"),
    ("@old was in the source's fstab", read("src", lambda v: v["mounts"].update({"/old": {"type": "btrfs", "subvolume": "@old"}})), "COMPARE", f"{NOPOINT}.*@old is lost"),
    ("@old was mounted, by Mondo's log", logged(b"/dev/vda3 on /mnt/x type btrfs (rw,relatime,subvolid=259,subvol=/@old)\n"), "COMPARE", f"{NOPOINT}.*@old is lost"),
    ("@home can't be written", restored("@home", readonly=True), "COMPARE", f"{NOPOINT}.*@home: readonly False -> True"),
    ("@home is a snapshot", restored("@home", snapshot_of="@rootfs"), "COMPARE", f"{NOPOINT}.*@home: snapshot False -> True"),
    ("@home has another number", restored("@home", id=300), "COMPARE", f"{OFF}.*@home: id 300 and not 257"),
    ("@home has another number, without a key", several(restored("@home", id=300), lambda c: os.remove(f"{c.dir}/dst-dump.json")), "COMPARE", f"{OFF}.*@home: id 300 and not 257"),
    ("a subvolume more", several(dump(lambda b: b["subvolumes"].append({"id": 270, "path": "<FS_TREE>/@more", "readonly": False, "parent_uuid": None})),
                                 read("dst", lambda v: tree(v)["subvolumes"].update({"@more": {"id": 270, "readonly": False, "snapshot_of": None, "place": None}}))), "COMPARE", f"{OFF}.*@more: it is there"),
    ("another default one than the layout's", several(dump(lambda b: b["default_subvolume"].update(id=257)), read("dst", lambda v: tree(v).update(default="@home"))), "COMPARE", f"{OFF}.*default subvolume is @home and not the top"),
    ("no point names the default one", no_point("btrfs_default"), "COMPARE", f"{NOPOINT}.*the default subvolume: @rootfs -> the top"),
    ("/home shows a directory of /", several(read("dst", lambda v: v["mounts"].pop("/home")), read("dst", lambda v: tree(v)["subvolumes"]["@home"].update(place=None))), "COMPARE", f"{OFF}.*/home: no mount or subvolume and not btrfs @home"),
    ("/home shows another subvolume", read("dst", lambda v: v["mounts"]["/home"].update(subvolume="@rootfs")), "COMPARE", f"{OFF}.*/home: btrfs @rootfs and not btrfs @home"),
    ("GRUB's own block says something", read("dst", lambda v: v["grubenv"]["blocks"].update({"/": "# GRUB Environment Block\nsaved_entry=1\n"})), "COMPARE", "GRUB's own block in the btrfs isn't what the layout says.*saved_entry=1"),
    # The files.
    ("a file below the mount point of /home", read("dst", lambda v: v["beneath"]["/home"].append("file")), "COMPARE", "restored below a mount point.*/home file"),
    ("a file at the top, which nothing mounts", read("dst", lambda v: tree(v)["files"].update({"stray": {**tree(v)["files"]["."], "type": "file", "size": 1, "sha256": "0"}})), "COMPARE", "files: extra 1 no document.*btrfs:/stray"),
    ("a file of the snapshot is lost", lambda c: c.lose(".snapshots/1/snapshot/srv/packed/numbers"), "COMPARE", "files: missing 1 no document.*snapshot/srv/packed/numbers"),
    ("a file of the nested subvolume has other contents", path("srv/nested/file", sha256="0"), "COMPARE", "files: content 1 no document.*srv/nested/file"),
    ("a directory of the nested subvolume has another mode", path("srv/nested/dir", mode=0o755), "COMPARE", "files: mode 1 no document.*srv/nested/dir"),
    ("a lost compression property", xattr("srv/packed", "btrfs.compression", None), "COMPARE", "files: other-xattr 1 no document.*srv/packed"),
    ("another compression property", xattr("srv/packed/fewer", "btrfs.compression", b"lzo".hex()), "COMPARE", "files: other-xattr 1 no document.*srv/packed/fewer"),
    ("nothing is compressed", read("dst", lambda v: v["packed"].clear()), "COMPARE", "files: compression lost 38242 of 38242 "),
    ("1200 files more aren't compressed", unpacked(1200), "COMPARE", r"files: compression lost 61\d\d of 38242 "),
    ("the small ones have btrfs's mark", marked, "named", r"files: compression lost 49\d\d of 38242 .*btrfs's own mark"),
    # What blkid says.
    ("another UUID by blkid", text("dst-truth.txt", lambda t: re.sub(r'(TYPE="btrfs".*)', r'\1 LABEL="x"', t)), "COMPARE", "truth.txt says something else.*/dev/vda3, content"),
    ("no number of the device", text("dst-truth.txt", lambda t: re.sub(r' UUID_SUB="[^"]*"', "", t)), "COMPARE", "truth.txt says something else.*/dev/vda3, UUID_SUB"),
]


def main(d):
    d, wrong = os.path.abspath(d), 0
    kept, line = Restore(d), lambda r: " ".join(map(str, r))
    has = lambda rows, word, says: any(r[0] == word and re.search(says, line(r)) for r in rows)

    def judged(plant):
        with tempfile.TemporaryDirectory() as t:
            c = kept.copy(t)
            if plant:
                plant(c)
            return c.judged()
    real = judged(None)
    bad = [line(r) for r in real if r[0] in BAD]
    first = len(bad) == 1 and bool(re.search(KNOWN, bad[0]))
    print("ok   " if first else "WRONG", "the records as they are: " + (" | ".join(x[:150] for x in bad) or "PASS"), flush=True)
    for name, plant, word, says in PLANTS:
        rows = judged(plant) if plant else real
        # The records as they are must not have it, or the plant proves nothing.
        assert not plant or not has(real, word, says), name
        ok = has(rows, word, says)
        wrong += not ok
        print("ok   " if ok else "WRONG", name, "" if ok else " | ".join(line(r)[:300] for r in rows if r[0] in BAD), flush=True)
    print(f"{len(PLANTS) + 1} tests, {wrong + (not first)} wrong")
    return 1 if wrong or not first else 0


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
