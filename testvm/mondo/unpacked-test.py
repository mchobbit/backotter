#!/usr/bin/env python3
"""Tests what unpacked.py knows of an ESP that systemd had mounted at /efi too, of libblkid's
cache in /dev, and of a btrfs that was unpacked onto another file system: the records of a real backup must be judged as they were, and a fault planted in
them must be found.

  unpacked-test.py DIR          DIR is what `old.sh rocky9`, `old.sh leap15.6` or
                                `old.sh debian13-sv` leaves

The records of 2026-12-27 have the FAT at /boot/efi without the options of the source's fstab,
which rescuer.sh left out then: here its modes are made what Mondo saw.

Nothing in DIR is changed.  It ends with 1 if a plant passes, or if the records themselves
aren't judged as below.
"""
import contextlib
import hashlib
import importlib.util
import io
import os
import re
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("unpacked", f"{HERE}/unpacked.py")
unpacked = importlib.util.module_from_spec(spec)
spec.loader.exec_module(unpacked)
judge = unpacked.judge
GRUB = "efi/EFI/BOOT/grub.cfg"
JOURNAL = "var/log/journal/d597603d58854897bb7c8c649db763db/system.journal"
LOG, OUT = "medium/archives/0.mondoarchive.log", "restore/unpack.out"
CACHE, CONF = "dev/.blkid.tab", "etc/blkid.conf"


def row(rows, word, says):
    return any(r[0] == word and re.search(says, " ".join(map(str, r))) for r in rows)


def path(p, side="b", **new):
    def plant(f):
        d = getattr(f, side)
        assert p in d, f"{p} isn't in the record"
        d[p] = {**d[p], **new}
    return plant


def more(p):
    """One more file in /efi, that Mondo listed and that the ESP hasn't got."""
    def plant(f):
        f.b[p], f.sets[p] = dict(f.b[GRUB]), f.sets[GRUB]
    return plant


TWICE = "files: extra 15 the ESP a second time"
PLANTS = [
    # Name, what is planted, and the row that must be there: its class and its words.
    ("the records as they are", None, "named", TWICE),
    ("... its mode", None, "named", "files: mode 1 the ESP's own.* efi$"),
    ("... its time", None, "named", r"files: mtime \(dirs\) 1 the ESP's own.* efi$"),
    ("... its label", None, judge.READ, "files: selinux 1 the label of what was mounted there.* efi: .*autofs_t:s0; restored .*autofs_t"),
    ("... a socket", None, "named", "files: missing 1 a socket.*default.sock"),
    ("... a journal's room set aside", None, judge.READ, "files: holes gained 1 room set aside.*archive 5896; restored 5896"),
    ("a journal that came back with other contents than the set's", path(JOURNAL, sha256="0" * 64), "COMPARE", "files: holes gained 1 .*system.journal"),
    ("... /dev/null", None, "named", "files: type 1 the node of the running system.*dev/null"),
    ("... the links in /dev", None, "named", "files: symlink target 3 the node of the running system"),
    ("other contents than the ESP's", path(GRUB, sha256="0"), "COMPARE", "files: extra 1 no.*grub.cfg"),
    ("another time than the ESP's", path(GRUB, mtime=1), "COMPARE", "files: extra 1 no.*grub.cfg"),
    ("another mode than at /boot/efi", path(GRUB, mode=0o644), "COMPARE", "files: extra 1 no.*grub.cfg"),
    ("both copies came back wrong", lambda f: (path(GRUB, sha256="0")(f), path("boot/" + GRUB, sha256="0")(f)), "COMPARE", "files: extra 1 no.*grub.cfg"),
    ("a file that isn't on the ESP", more("efi/planted"), "COMPARE", "files: extra 1 no.*efi/planted"),
    ("a file that Mondo didn't list", lambda f: f.sets.pop(GRUB), "COMPARE", "files: extra 1 no.*grub.cfg"),
    ("a file that /efi had itself, and that is lost", lambda f: f.a.update({"efi/own": dict(f.a["etc/hostname"])}), "COMPARE", "files: missing 1 no.*efi/own"),
    ("another mode of /efi", path("efi", mode=0o777), "COMPARE", "files: mode 1 no document.* efi$"),
    ("another time of /efi", path("efi", mtime=1), "COMPARE", r"files: mtime \(dirs\) 1 no.*efi$"),
    ("another label of /efi", path("efi", xattrs={}), "COMPARE", "files: selinux 1 .*efi$"),
]
# The log's table of mounts: each of these, and /efi isn't the ESP a second time.
MOUNTS = [
    ("no automount in the log", lambda t: re.sub(rb"(?m)^systemd-1 on /efi type autofs .*\n", b"", t)),
    ("the automount never mounted anything", lambda t: re.sub(rb"(?m)^\S+ on /efi type vfat .*\n", b"", t)),
    ("another device at /efi", lambda t: re.sub(rb"(?m)^\S+( on /efi type vfat )", rb"/dev/vdz9\1", t)),
    ("another kind of file system at /efi", lambda t: t.replace(b" on /efi type vfat ", b" on /efi type ext4 ")),
]


# What unpack says of the second copy, since 2026-12-27.
SECOND = "/efi: a second copy of the files of the EFI system partition (/dev/vda2).  While Mondo ran, that partition was mounted at /boot/efi and also here, so the backup has its files twice."


def note(text):
    """One more note, TEXT, in unpack's report."""
    def change(t):
        n = re.search(rb"(?m)^Notes \((\d+)\):$", t)
        return t[:n.start()] + b"Notes (%d):\n  %s" % (int(n[1]) + 1, text.encode()) + t[n.end():]
    return change


SAID = "unpack.*Notes: a second copy"
REPORTS = [
    # Name, what is changed in the log's table and in the report, and the row.
    ("the report names the second copy", None, note(SECOND), "named", SAID),
    ("... of another device", None, note(SECOND.replace("vda2", "vda3")), "COMPARE", SAID),
    ("... at another place", None, note(SECOND.replace("/efi:", "/srv:")), "COMPARE", SAID),
    ("... and the ESP was mounted once", MOUNTS[1][1], note(SECOND), "COMPARE", SAID),
]


def set_has(p, change):
    """The set has other bytes of P, and so have both sides of what was restored of it."""
    def plant(f):
        real = f.member
        new = change(real(p))
        assert new != real(p)
        f.member = lambda x: new if x == p else real(x)
        for side in (f.a, f.b):
            if p in side:
                side[p] = {**side[p], "sha256": hashlib.sha256(new).hexdigest()}
    return plant


def dev_file(name):
    """One more file in /dev, that Mondo listed, just as the cache."""
    def plant(f):
        real, f.b[name], f.sets[name] = f.member, dict(f.b[CACHE]), f.sets[CACHE]
        f.member = lambda x: real(CACHE if x == name else x)
    return plant


NOT = "files: extra 1 no document.*blkid.tab"
CACHES = [
    ("the records as they are: libblkid's cache", None, "named", r"files: extra 2 the cache of libblkid.*dev/\.blkid\.tab, dev/\.blkid\.tab\.old"),
    ("... /dev/null", None, "named", "files: type 1 the node of the running system.*dev/null"),
    ("... the links in /dev", None, "named", "files: symlink target 3 the node of the running system"),
    ("a cache that came back with other contents than the set's", path(CACHE, sha256="0" * 64), "COMPARE", NOT),
    ("... with another mode", path(CACHE, mode=0o600), "COMPARE", NOT),
    ("... with another owner", path(CACHE, uid=1000), "COMPARE", NOT),
    ("a cache that isn't libblkid's", set_has(CACHE, lambda t: t + b"planted\n"), "COMPARE", NOT),
    ("an empty cache", set_has(CACHE, lambda t: b""), "COMPARE", NOT),
    ("a cache of one empty line", set_has(CACHE, lambda t: b"\n"), "COMPARE", NOT),
    ("a cache that Mondo didn't list", lambda f: f.sets.pop(CACHE), "COMPARE", NOT),
    ("another file in /dev with the same contents", dev_file("dev/planted"), "COMPARE", "files: extra 1 no document.*dev/planted"),
    ("blkid.conf puts the cache elsewhere", set_has(CONF, lambda t: t.replace(b"=/dev/", b"=/run/")), "COMPARE", "files: extra 2 no document.*blkid.tab"),
    ("blkid.conf has it in a comment", set_has(CONF, lambda t: t.replace(b"CACHE_FILE", b"#CACHE_FILE")), "COMPARE", "files: extra 2 no document.*blkid.tab"),
    ("blkid.conf didn't come back", lambda f: f.b.pop(CONF), "COMPARE", "files: extra 2 no document.*blkid.tab"),
]

# A backup of a btrfs, unpacked onto ext4: btrfs's own property can't be set there.
PACKED, FEWER = "srv/packed", "srv/packed/fewer"
PROPERTY, LOST = "btrfs.compression", "files: other-xattr 1 no document.*srv/packed/fewer$"
SAYS_IT = "unpack 1 Not as in the backup: btrfs.compression: Not supported.*nothing names it.*srv/packed/fewer$"


def attributes(side, **new):
    return path(FEWER, side, xattrs={k.replace("_", "."): v for k, v in new.items()})


def unsaid(*paths):
    """`unpack` is silent of the property of PATHS: no line, and the count goes with it."""
    def change(t):
        for p in paths:
            t, n = re.subn(rb"(?m)^  /%s: btrfs\.compression: .*\n" % re.escape(p.encode()), b"", t)
            assert n == 1, f"{p} isn't in the report"
        return re.sub(rb"(?m)^Not as in the backup \((\d+)\):$", lambda m: b"Not as in the backup (%d):" % (int(m[1]) - len(paths)), t)
    return change


def as_note(t):
    """The line of FEWER is among the notes, not among what isn't as in the backup."""
    line = re.search(rb"(?m)^  (/%s: btrfs\.compression: .*)$" % FEWER.encode(), t)[1].decode()
    return note(line)(unsaid(FEWER)(t))


def instead(t):
    """The line of FEWER names another file."""
    return t.replace(b"  /%s: btrfs" % FEWER.encode(), b"  /%s-not: btrfs" % FEWER.encode())


# Name, what is changed in the report, and the row.
UNSAID = [
    ("the property is lost, and unpack says nothing of it", unsaid(FEWER), "COMPARE", LOST),
    ("... of two", unsaid(PACKED, FEWER), "COMPARE", "files: other-xattr 2 no document.*srv/packed, srv/packed/fewer$"),
    ("... but of another file", instead, "COMPARE", LOST),
    ("... but as a note only", as_note, "COMPARE", LOST),
    ("... but of another fault", lambda t: t.replace(b"/%s: btrfs.compression: Not supported (os error 95)" % FEWER.encode(), b"/%s: btrfs.compression: No space left on device (os error 28)" % FEWER.encode()), "COMPARE", LOST),
]
# Name, what is planted, and the row.
PROPERTIES = [
    ("the records as they are: a btrfs on ext4", None, "named", "files: other-xattr 4 btrfs's own property.*the target here is no btrfs"),
    ("... and unpack's report", None, "named", "unpack 4 Not as in the backup: btrfs.compression: Not supported.*test set-up"),
    ("... and a subvolume that the log lists", None, "known gap", "files: not in the backup 2 subvolume @old .*the log on the medium lists it"),
    ("the target is a btrfs", path(FEWER, btrfs=True), "COMPARE", LOST),
    ("... and unpack's report", path(FEWER, btrfs=True), "COMPARE", SAYS_IT),
    ("the source is no btrfs", path(FEWER, "a", btrfs=False), "COMPARE", LOST),
    ("another attribute is lost with it", attributes("a", btrfs_compression="7a737464", user_x="31"), "COMPARE", LOST.replace("other", "(other|user)")),
    ("another attribute of btrfs's is lost", attributes("a", btrfs_other="31"), "COMPARE", LOST),
    ("the property came back with another value", attributes("b", btrfs_compression="6c7a6f"), "COMPARE", LOST),
    ("unpack says it of a file that hadn't the property", attributes("a"), "COMPARE", SAYS_IT),
]


def judged(d, plant=None, log=None, out=None):
    """The rows of `compare` for a directory of links to DIR."""
    with tempfile.TemporaryDirectory() as t:
        for n in os.listdir(d):
            if n not in ("layout.json", "src-dump.json", "medium", "restore"):
                os.symlink(f"{d}/{n}", f"{t}/{n}")
        os.makedirs(f"{t}/medium/archives")
        for n in os.listdir(f"{d}/medium"):
            if n != "archives":
                os.symlink(f"{d}/medium/{n}", f"{t}/medium/{n}")
        for n in os.listdir(f"{d}/medium/archives"):
            if f"medium/archives/{n}" != LOG:
                os.symlink(f"{d}/medium/archives/{n}", f"{t}/medium/archives/{n}")
        old = unpacked.mondo_log(d)
        new = log(old) if log else old
        assert not log or new != old, "the log isn't changed"
        with open(f"{t}/{LOG}", "wb") as f:
            f.write(new)
        os.mkdir(f"{t}/restore")
        for n in os.listdir(f"{d}/restore"):
            if not out or f"restore/{n}" != OUT:
                os.symlink(f"{d}/restore/{n}", f"{t}/restore/{n}")
        if out:
            with open(f"{d}/{OUT}", "rb") as old, open(f"{t}/{OUT}", "wb") as f:
                f.write(out(old.read()))
        unpacked.stand_ins(t)

        class Planted(unpacked.Files):
            def __init__(self, *args):
                super().__init__(*args)
                for p in self.a.keys() & self.b.keys():
                    if p == "boot/efi" or p.startswith("boot/efi/"):
                        self.a[p] = {**self.a[p], "mode": self.b[p]["mode"]}
                if plant:
                    plant(self)
        real, unpacked.Files, said = unpacked.Files, Planted, io.StringIO()
        try:
            with contextlib.redirect_stdout(said):
                unpacked.compare(t, os.path.dirname(HERE))
        finally:
            unpacked.Files = real
    return [line.split("\t") for line in said.getvalue().splitlines()]


def main(d):
    d, wrong, kept = os.path.abspath(d), 0, None
    judge.Files = unpacked.Files
    # Name, what is planted in the records, the log and the report, and the row.
    if CACHE in judge.listed(d)[0]:
        plants = [(name, plant, None, None, word, says) for name, plant, word, says in CACHES]
        plants.append(("a disk's /dev", None, lambda t: t.replace(b"devtmpfs on /dev type devtmpfs ", b"/dev/vda9 on /dev type ext4 "), None, "COMPARE", "files: extra 2 no document.*blkid.tab"))
    elif PACKED in judge.listed(d)[0]:
        plants = [(name, plant, None, None, word, says) for name, plant, word, says in PROPERTIES]
        plants += [(name, None, None, out, word, says) for name, out, word, says in UNSAID]
        plants.append(("the log doesn't list the subvolume", None, lambda t: re.sub(rb"(?m)^ID \d+ gen \d+ top level 5 path <FS_TREE>/@old\n", b"", t), None, "known gap", "subvolume @old .*does not list it"))
    else:
        plants = [*((name, plant, None, None, word, says) for name, plant, word, says in PLANTS),
                  *((name, None, log, None, "COMPARE", "files: extra 15 no document") for name, log in MOUNTS),
                  *((name, None, log, out, word, says) for name, log, out, word, says in REPORTS)]
    for name, plant, log, out, word, says in plants:
        if not (plant or log or out):
            rows = kept = kept or judged(d)
        else:
            rows = judged(d, plant, log, out)
            # The records as they are must not have it, or the plant proves nothing.
            assert not row(kept, word, says), name
        ok = row(rows, word, says)
        wrong += not ok
        print("ok   " if ok else "WRONG", name, flush=True)
    print(f"{len(plants)} tests, {wrong} wrong")
    return 1 if wrong else 0


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
