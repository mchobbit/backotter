#!/usr/bin/env python3
"""Tests stick-judge.py on a btrfs: the records of a real restore must be judged as they were,
and a fault planted in them must be found, each by itself.

  stick-judge-test.py DIR       DIR is what stick.sh leaves of the backup of debian13-sv by
                                Mondo 3.3 (with its --volumes, --changed, --truth and --key)

The restore of 2026-12-27 in the rescue image is a PASS, since repack.py proves of each file that
isn't compressed any more that the image's kernel leaves it so (docs/design/mondo-testing.md,
"lzop and btrfs in the image").

What it plants with is judge-test.py's.  Nothing in DIR is changed: a plant works on a
directory of links, in which the file that it changes is a copy, or on the records in memory.
It ends with 1 if a plant passes, or if the records themselves aren't judged as below.
"""
import contextlib
import copy
import importlib.util
import io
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
repack = module("repack")
test.READS += ["src-truth.txt", "dst-truth.txt", "repack.json.gz", "writes.tsv", "image-facts.tsv"]
BAD = "HARNESS", "COMPARE"
several, path, xattr, text = test.several, test.path, test.xattr, test.text


class Restore(test.Cell):
    def __init__(self, d):
        super().__init__(os.path.dirname(d), os.path.basename(d), "")
        self.kept = d

    def copy(self, into):
        c = super().copy(into)
        c.files.proof = copy.deepcopy(self.files.proof)
        return c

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
        gone = {p for p in set(now) & set(c.files.volumes[0]["packed"]) if p in c.files.a and p in c.files.b and c.files.a[p]["size"] > 8192}
        assert len(gone) >= n
        gone = set(sorted(gone)[:n])
        c.files.volumes[1]["packed"] = [p for p in now if p not in gone]
    return plant


def marked(c):
    """Those that came back unpacked have the mark that they were tried, as by kernel 6.12, and
    so nothing was written anew."""
    c.files.proof = None
    now = set(c.files.volumes[1]["packed"])
    for p in c.files.volumes[0]["packed"]:
        if p in c.files.b and p not in now:
            c.path(p, flags=c.files.b[p]["flags"] | c.files.fsmeta.FS_NOCOMP_FL)


def proof(change):
    """CHANGE gets repack.py's record."""
    return lambda c: change(c.files.proof)


def lost(change):
    """CHANGE gets the line there of the first file that isn't compressed any more, by its path."""
    def plant(c):
        now = set(c.files.volumes[1]["packed"])
        p = next(p for p in c.files.volumes[0]["packed"] if p in c.files.b and p not in now)
        change(c, p, c.files.proof["files"])
    return plant


def loses(n):
    """N more small files came back unpacked, and stayed so in the proof."""
    def plant(c):
        gone = [p for p in c.files.volumes[1]["packed"] if c.files.proof["files"].get(p, {}).get("packed")][:n]
        assert len(gone) == n
        for p in gone:
            c.files.proof["files"][p] = {**c.files.proof["files"][p], "packed": False}
        c.files.volumes[1]["packed"] = sorted(set(c.files.volumes[1]["packed"]) - set(gone))
    return plant


def tried(**new):
    """All files that did come back packed have something else in the proof."""
    def plant(c):
        for p in c.files.volumes[1]["packed"]:
            c.files.proof["files"].get(p, {}).update(new)
    return plant


def options(old, new):
    """The btrfs that the files were written anew to was mounted with NEW for OLD."""
    return proof(lambda r: r["scratch"].update(options=[x for x in (new if x == old else x for x in r["scratch"]["options"]) if x]))


def restore(change, both=True, log=False):
    """The restore had its btrfs mounted with other options, by CHANGE of a mount's options as
    text: by findmnt then, and if BOTH in the proof too, which is mounted in the same way.  If LOG
    the source had them too."""
    def plant(c):
        c.text("restore/mounted", lambda t: re.sub(r"(?m)( btrfs +)(\S+)$", lambda m: m[1] + change(m[2]), t))
        if both:
            for r in c.files.proof, c.files.proof["scratch"]:
                r["options"] = sorted(change(",".join(r["options"])).split(","))
        if log:
            c.files.btrfs_options = {k: {change(x) for x in v} for k, v in c.files.btrfs_options.items()}
    return plant


def packs(new):
    """A change for `restore`: NEW for compress=zstd:1."""
    return lambda line: line.replace("compress=zstd:1", new)


def flags(restored, scratch):
    """The features of the restored btrfs and of the one that the files were written anew to."""
    return proof(lambda r: (r["made"].update(incompat_flags=restored), r["scratch"]["made"].update(incompat_flags=scratch)))


def by_log(change):
    """CHANGE gets what `mount` said of the btrfs in Mondo's log: place -> its options."""
    def plant(c):
        c.files.btrfs_options = copy.deepcopy(c.files.btrfs_options)
        change(c.files.btrfs_options)
    return plant


def written(name):
    """The restored disk had more sectors written to it when NAME."""
    return text("writes.tsv", lambda t: re.sub(rf"(?m)^({name}\t\w+\tmondo-vda\t\d+\t)(\d+)", r"\g<1>1\2", t))


def logged(line):
    """Mondo's log has LINE too."""
    def plant(c):
        old = stick.mondo_log(c.dir)
        with open(c.own("medium/archives/0.mondoarchive.log"), "wb") as f:
            f.write(old + line)
    return plant


def truth(old, new):
    """The source's truth.txt has NEW for OLD, for each mount point."""
    return text("src-truth.txt", lambda t: re.sub(old, new, t))


def mounts(old, new):
    return text("dst-state.txt", lambda t: re.sub(old, new, t))


def fewer_options(c):
    """Nothing is mounted with compress= any more, by both records of the restored system."""
    mounts(r"compress=zstd:1,", "")(c)
    text("dst-dump.json", lambda t: t.replace("compress=zstd:1,", ""))(c)


def by_fstab(c):
    """The layout has /home from fstab, and not from what `mount` said in Mondo's log."""
    def change(v):
        i = next(i for i, m in enumerate(v["storage"]["mounts"]) if m["target"] == "/home")
        next(x for x in v["mondo"]["values"] if x["path"] == f"/storage/mounts/{i}").update({"from": "file"})
    c.json("layout.json", change)


PASS = "PASS"       # for a plant: no row is HARNESS or COMPARE
PACKED = r"^COMPARE files: compression lost %s of 38242 that btrfs had compressed: .*%s"
ALL, NOT = r"49\d\d", "the proof doesn't count: its btrfs was "
WEAKER = "^COMPARE files 1 they were unpacked with another compression.*: %s and not compress=zstd:1$"
HAD = "the proof doesn't count: the restore had its btrfs mounted with another compression than the source"
UNSAID = "the proof doesn't count: nothing says with which compression"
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
    ("1200 files more aren't compressed", unpacked(1200), "COMPARE", PACKED % (1200, "1200 not in the proof")),
    ("one file more isn't compressed", unpacked(1), "COMPARE", PACKED % (1, "1 not in the proof")),
    # What repack.py proves of those that aren't.
    ("... the files that btrfs leaves unpacked", None, "named", r"files: compression lost 49\d\d of 38242 .*each of them stayed unpacked too"),
    ("no proof", lambda c: setattr(c.files, "proof", None), "COMPARE", PACKED % (ALL, "nothing proves that btrfs leaves them so")),
    ("a path without proof", lost(lambda c, p, files: files.pop(p)), "COMPARE", PACKED % (1, "1 not in the proof")),
    ("a proof with another checksum", lost(lambda c, p, files: files[p].update(sha256="0" * 64)), "COMPARE", PACKED % (1, "1 with other contents in the proof")),
    ("a proof that says that it packed", lost(lambda c, p, files: files[p].update(packed=True)), "COMPARE", PACKED % (1, "1 packed when written anew")),
    ("a proof that doesn't say whether it packed", lost(lambda c, p, files: files[p].pop("packed")), "COMPARE", PACKED % (1, "1 packed when written anew")),
    ("a proof for a file with btrfs's flag for compression", lost(lambda c, p, files: c.path(p, flags=0x4)), "COMPARE", PACKED % (1, "1 with settings of their own")),
    ("a proof for a file with btrfs's property", lost(lambda c, p, files: c.path(p, xattrs={**c.files.b[p]["xattrs"], "btrfs.compression": b"zstd".hex()})), "COMPARE", PACKED % (1, "1 with settings of their own")),
    ("a proof made with another level", options("compress=zstd:1", "compress=zstd:3"), "COMPARE", PACKED % (ALL, NOT + "mounted with other options")),
    ("a proof made with another algorithm", options("compress=zstd:1", "compress=lzo"), "COMPARE", PACKED % (ALL, NOT + "mounted with other options")),
    ("a proof made without compression", options("compress=zstd:1", None), "COMPARE", PACKED % (ALL, NOT + "mounted with other options")),
    ("a proof made with larger nodes", proof(lambda r: r["scratch"]["made"].update(nodesize="65536")), "COMPARE", PACKED % (ALL, NOT + "made in another way")),
    ("a proof that doesn't say how it was made", proof(lambda r: (r["made"].clear(), r["scratch"]["made"].clear())), "COMPARE", PACKED % (ALL, NOT + "made in another way")),
    ("a proof by another kernel", proof(lambda r: r["kernel"].__setitem__(0, "6.12.118+deb13-amd64")), "COMPARE", PACKED % (ALL, "it was made by another kernel")),
    ("nothing says which kernel restored it", lambda c: os.remove(f"{c.dir}/image-facts.tsv"), "COMPARE", PACKED % (ALL, "it was made by another kernel")),
    ("a proof of another btrfs", proof(lambda r: r.update(uuid="0")), "COMPARE", PACKED % (ALL, "it is of another btrfs")),
    ("a proof on a btrfs that packs nothing", tried(packed=False), "COMPARE", PACKED % (ALL, "didn't get packed there")),
    ("a proof without files that come back packed", proof(lambda r: [r["files"].pop(p) for p in [p for p, x in r["files"].items() if x["packed"]]]), "COMPARE", PACKED % (ALL, "didn't get packed there, or weren't tried")),
    # With which compression the restore wrote them.  The proof is made in the same way, so that a
    # weaker one leaves the same files unpacked there.
    ("... the compression while they were unpacked", None, "same", "with the source's compression while the files were unpacked.*: compress=zstd:1$"),
    *((f"restored with {new or 'no compression'}, and proven so", restore(packs(new)), "COMPARE", PACKED % (ALL, HAD))
      for new in ("compress=lzo", "compress=zlib:9", "compress=zstd:3", "compress-force=zstd:1", "nodatasum,nodatacow", "compress=zstd:1,max_inline=0")),
    ("restored with lzo, though all came back packed", several(marked, restore(packs("compress=lzo"), both=False)), "COMPARE", WEAKER % "compress=lzo"),
    ("restored without compression, though all came back packed", several(marked, restore(lambda x: x.replace("compress=zstd:1,", ""), both=False)), "COMPARE", WEAKER % "none"),
    ("restored with lzo, and 9000 more lost and proven", several(restore(packs("compress=lzo")), loses(9000)), "COMPARE", PACKED % (r"139\d\d", HAD)),
    ("the log doesn't have the btrfs's options", by_log(lambda v: v.clear()), "COMPARE", PACKED % (ALL, UNSAID)),
    ("... and that is said", by_log(lambda v: v.clear()), "not checked", "files 1 whether they were unpacked with the compression"),
    ("the log has two kinds of options", by_log(lambda v: v["/home"].add("rw,compress=lzo")), "COMPARE", PACKED % (ALL, UNSAID)),
    ("nothing says how the restore had it mounted", lambda c: os.remove(c.own("restore/mounted")), "HARNESS", "nothing says how each btrfs was mounted"),
    # What a sound restore can have, and has no say in what is packed.
    ("the source and the restore had force", restore(packs("compress-force=zstd:1"), log=True), PASS, None),
    ("a default subvolume was set", flags("0x373", "0x371"), PASS, None),
    ("something was packed with lzo by its own property", flags("0x379", "0x371"), PASS, None),
    ("/home is noatime, and / isn't", text("restore/mounted", lambda t: re.sub(r"(/home .* btrfs +rw,)relatime", r"\1noatime,nodev,nosuid", t)), PASS, None),
    ("all of it is noatime", restore(lambda x: x.replace("relatime", "noatime"), both=False), PASS, None),
    ("the list of free space is kept in another way", restore(lambda x: x.replace("space_cache=v2", "nospace_cache"), both=False), PASS, None),
    ("holes are kept in another way", flags("0x171", "0x371"), "COMPARE", PACKED % (ALL, NOT + "made in another way")),
    ("the restored disk was written to meanwhile", written("after-proof"), "HARNESS", "the restored disk was written to"),
    ("its cache was only emptied", text("writes.tsv", lambda t: re.sub(r"(?m)^(after-proof\t\w+\tmondo-vda\t)(\d+)", r"\g<1>1\2", t)), PASS, None),
    ("nothing says that it wasn't", text("writes.tsv", lambda t: re.sub(r"(?m)^\w+-proof\t.*\n", "", t)), "HARNESS", "or nothing says that it wasn't"),
    ("the small ones have btrfs's mark", marked, "named", r"files: compression lost 49\d\d of 38242 .*btrfs's own mark"),
    # How it is mounted.
    ("new files aren't compressed", fewer_options, "COMPARE", r"the running system.*mounts: /: -compress=zstd:1 \| mounts: /home: -compress=zstd:1$"),
    ("/home can't be written to", mounts(r"(?m)^(/home .* btrfs )rw,", r"\1ro,"), "COMPARE", "mounts: /home: -rw \\+ro$"),
    ("/boot has an option more", mounts(r"(?m)^(/boot .*)$", r"\1,sync"), "COMPARE", "mounts: /boot: \\+sync$"),
    ("/boot isn't mounted", mounts(r"(?m)^/boot .*\n", ""), "COMPARE", "mounts: /boot: nothing is mounted there and not ext4"),
    ("something more is mounted", mounts(r"(?m)^(/boot (.*))$", r"\1\n/more \2"), "COMPARE", "mounts: /more: a mount that the layout hasn't"),
    ("Mondo's log doesn't have the options of /home", by_fstab, "not checked", "the running system 1 with which options.* /home$"),
    # How it was made.
    ("... its profiles", None, "same", "a btrfs with the profiles that truth.txt says"),
    ("... what nothing recorded of it", None, "not checked", r"how the source's btrfs was made \(features, node size, checksum type\).* vda3$"),
    ("the source kept its data twice", truth("Data, single", "Data, DUP"), "COMPARE", "in another way than the source's truth.txt says vda3: data: single and not dup$"),
    ("the source kept its metadata once", truth("Metadata, DUP", "Metadata, single"), "COMPARE", "truth.txt says vda3: metadata: dup and not single$"),
    ("the source was between two profiles", truth("(Data, )single(.*)", r"\1single\2\n\1RAID1\2"), "COMPARE", "truth.txt says vda3: data: single and not raid1\\+single$"),
    ("the source had data and metadata in the same blocks", truth("Data, single(.*\n.*\n)Metadata, DUP.*\n", r"Data+Metadata, single\1"), "COMPARE", "truth.txt says vda3: data: single and not none; metadata: dup and not none$"),
    ("truth.txt has no profiles", truth("== btrfs filesystem df", "== btrfs"), "not checked", r"made \(the profiles of its data and metadata, features, node size"),
    ("no truth.txt", lambda c: os.remove(f"{c.dir}/src-truth.txt"), "not checked", r"made \(the profiles of its data and metadata, features, node size"),
    # What blkid says.
    ("another UUID by blkid", text("dst-truth.txt", lambda t: re.sub(r'(TYPE="btrfs".*)', r'\1 LABEL="x"', t)), "COMPARE", "truth.txt says something else.*/dev/vda3, content"),
    ("no number of the device", text("dst-truth.txt", lambda t: re.sub(r' UUID_SUB="[^"]*"', "", t)), "COMPARE", "truth.txt says something else.*/dev/vda3, UUID_SUB"),
]


# What bko-holt says of a mount that fails, and the kernel; and what doesn't tell why.
MOUNT = """bko-holt load: mount: mount failed (exit status: 32):
    mount: /mnt/bko-target/boot: mount() failed: Structure needs cleaning.
           dmesg(1) may have more information after failed mount system call.
bko-holt load: the log is /run/bko-holt/log/load.log
bko-holt: if this looks like a bug in BackOtter, `bko-holt report-bug` gathers what a report
needs into one redacted file; attach it to an issue at https://example.org/issues
"""
KERNEL = """[    1.000000] EXT4-fs (vdb6): mounted filesystem 0 r/w with ordered data mode. Quota mode: none.
[    2.000000] EXT4-fs (vdb1): orphan file too big: 1024000
"""


def words():
    """Name -> whether a failed step and its report say why."""
    def put(name, some):
        with open(f"{t}/restore/{name}", "w") as f:
            f.write(some)

    def said(what, *args):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            what(t, *args)
        return out.getvalue()
    ok = {}
    with tempfile.TemporaryDirectory() as t:
        os.mkdir(f"{t}/restore")
        put("steps.tsv", "plan\t0\t1\nmount\t1\t4\n")
        put("mount.out", "# ---- mount ----\n")
        put("mount.err", MOUNT)
        put("dmesg", KERNEL)
        ok["the last words of a failed mount"] = said(stick.step) == (
            "mount ended with 1: bko-holt load: mount: mount failed (exit status: 32): mount: /mnt/bko-target/boot: "
            "mount() failed: Structure needs cleaning. dmesg(1) may have more information after failed mount system call.\n")
        kernel = said(stick.report, "x", "LOAD", "LOAD", "", "host").partition("warnings and errors:\n")[2]
        ok["the kernel refuses a file system"] = "orphan file too big" in kernel and "mounted filesystem" not in kernel
        put("mount.err", "bko-holt load: one\nbko-holt load: two\n")
        ok["a last line alone"] = said(stick.step) == "mount ended with 1: bko-holt load: two\n"
        put("mount.err", MOUNT[MOUNT.index("bko-holt load: the log"):])
        ok["nothing but the closing lines"] = said(stick.step) == "mount ended with 1: # ---- mount ----\n"
    return ok


def settings():
    """Name -> whether repack.py makes and mounts its btrfs as the restored one: what it takes
    from that one's superblock and mount."""
    made = lambda flags, ro="0x3": repack.features({"incompat_flags": flags, "compat_ro_flags": ro})
    now = "extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,^block-group-tree"
    mount = "/mnt/bko-target /dev/vdb3[/@] btrfs  rw,relatime,compress=zstd:1,subvolid=256,subvol=/@\n└─/mnt/bko-target/home /dev/vdb3[/@home] btrfs  ro,noatime,nodev,compress=zstd:1,subvolid=257,subvol=/@home\n"
    return {
        "mkfs.btrfs gets the features of the restored btrfs": made("0x371") == ["-O", now],
        "... and no default subvolume": made("0x373") == ["-O", now],
        "... without no-holes": made("0x171") == ["-O", now.replace("no-holes", "^no-holes")],
        "... with a tree of block groups, and none of free space": made("0x371", "0x8") == ["-O", now.replace("free-space-tree,^", "^free-space-tree,")],
        "... with data and metadata in the same blocks": made("0x375") == ["-O", now, "--mixed"],
        "two mounts of a btrfs differ in their own options alone": repack.restored_with(mount) == [["compress=zstd:1"]] * 2,
        "... and not if one has another compression": len(set(map(tuple, repack.restored_with(mount.replace("compress=zstd:1,subvolid=257", "compress=lzo,subvolid=257"))))) == 2,
    }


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
    first = not bad
    print("ok   " if first else "WRONG", "the records as they are: " + (" | ".join(x[:150] for x in bad) or "PASS"), flush=True)
    for name, plant, word, says in PLANTS:
        rows = judged(plant) if plant else real
        # The records as they are must not have it, or the plant proves nothing.
        assert not plant or word == PASS or not has(real, word, says), name
        ok = has(rows, word, says) if word != PASS else not any(r[0] in BAD for r in rows)
        wrong += not ok
        print("ok   " if ok else "WRONG", name, "" if ok else " | ".join(line(r)[:300] for r in rows if r[0] in BAD), flush=True)
    more = {**words(), **settings()}
    for name, ok in more.items():
        wrong += not ok
        print("ok   " if ok else "WRONG", name)
    print(f"{len(PLANTS) + len(more) + 1} tests, {wrong + (not first)} wrong")
    return 1 if wrong or not first else 0


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
