#!/usr/bin/env python3
"""Tests judge.py: the records of real cells must be judged as they were, and a fault
planted in them must be found, each by itself.

  judge-test.py RECORDS [SUB] [PATTERN]    RECORDS/GUEST/SUB are kept cells; only the
                                           plants whose names match PATTERN

Nothing in RECORDS is changed: a plant works on a directory of links, in which the file
that it changes is a copy, or on the two file records in memory.  It ends with 1 if a
plant passes, or fails for another reason than its own.

The records aren't in the repository.  Those of debian13-4kn, zorin18-ext4, neon24,
elementary8, ubuntu26-uefi and rocky10-old are needed, and judged too are the others of
WANT that are there.
"""
import copy
import gzip
import importlib.util
import json
import multiprocessing
import os
import re
import shutil
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(HERE)
spec = importlib.util.spec_from_file_location("judge", f"{HERE}/judge.py")
judge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(judge)

# What the real records come to, and why those that fail do.
WANT = {
    "debian13-4kn": [], "devuan6": [], "elementary8": [], "kali": [], "mint22-ext4": [], "neon24": [], "zorin18-ext4": [],
    # A hole of a big file on ext2 and on XFS: bko-mondo's fault, mended since.
    "mx25": [("COMPARE", "holes lost.*locale-archive")],
    "rocky10-old": [("COMPARE", "holes lost.*rpmdb")],
    "ubuntu26-uefi": [],
}
# What they must say "as Mondo read it" of, and of nothing else: a file whose mode was
# changed while Mondo ran, and the labels of what was mounted on four directories, and
# of one that Mondo left out.
AS_READ = {"ubuntu26-uefi": ["files: mode .*etc/fwupd/fwupd.conf: source 0640; archive 0644; Mondo's ACL list 0644; restored 0644"],
           "rocky10-old": [f"files: selinux .*was mounted there.* {p}: .*{t}_t:s0; restored .*{t}_t:s0" for p, t in
                           (("proc", "proc"), ("sys", "sysfs"), ("dev", "device"), ("run", "var_run"))] +
                          ["files: selinux .*no label on its top directory.* mnt/work: source .*mnt_t:s0; Mondo's xattr list none; restored none"]}
BAD = judge.HARNESS, "SILENT", "COMPARE"
# What judge.py reads.  What it writes there too must not be a link to a kept file.
READS = [*(f"{w}-{x}" for w in ("src", "dst") for x in ("dump.json", "meta.json.gz", "state.txt", "changed")),
         "backup-start", "media", "medium", "restore", "fit", "layout.json", "guesses.txt"]


class Cell:
    """A copy of a kept cell that a plant can change."""

    def __init__(self, records, guest, sub):
        self.guest, self.kept = guest, f"{records}/{guest}/{sub}".rstrip("/")
        self.files, self.earlier = judge.Files(self.kept, TESTVM), True

    def copy(self, into):
        c = copy.copy(self)
        c.dir = into
        for n in READS:
            if os.path.exists(f"{self.kept}/{n}"):
                os.symlink(os.path.realpath(f"{self.kept}/{n}"), f"{into}/{n}")
        c.files = copy.copy(self.files)
        c.files.a, c.files.b, c.files.d = dict(self.files.a), dict(self.files.b), into
        return c

    def judged(self):
        return judge.judged(self.dir, TESTVM, self.guest, self.earlier, self.files)

    # What a plant does.
    def own(self, name):
        """NAME as a file of this copy's own, and each directory above it."""
        at = self.dir
        for part in name.split("/"):
            at += "/" + part
            if os.path.islink(at):
                real = os.path.realpath(at)
                os.remove(at)
                if os.path.isdir(real):
                    os.mkdir(at)
                    for n in os.listdir(real):
                        os.symlink(os.path.realpath(f"{real}/{n}"), f"{at}/{n}")
                else:
                    shutil.copy(real, at)
                    os.chmod(at, 0o600)
        return at

    def text(self, name, change):
        path = self.own(name)
        old = open(path, encoding="utf-8", errors="surrogateescape").read()
        new = change(old)
        assert new != old, f"{name} isn't changed"
        open(path, "w", encoding="utf-8", errors="surrogateescape").write(new)

    def json(self, name, change):
        def both(text):
            v = json.loads(text)
            change(v)
            return json.dumps(v)
        self.text(name, both)

    def disk(self, change, name="dst-dump.json"):
        self.json(name, lambda v: change(v["storage"]["disks"][0]["partitions"]))

    def efi(self, change):
        """CHANGE gets the firmware's part and the restored system's own entry."""
        def own(v):
            efi = v["boot"]["efi"]
            change(efi, next(e for e in efi["entries"] if (e.get("partition") or {}).get("device")))
        self.json("dst-dump.json", own)

    def path(self, p, side="b", **new):
        d = getattr(self.files, side)
        assert p in d or "type" in new, f"{p} isn't in the record"
        d[p] = {**d.get(p, {}), **new}

    def lose(self, *paths):
        for p in paths:
            del self.files.b[p]


def content(n, **new):
    return lambda c: c.disk(lambda p: p[n]["content"].update(new))


def features(n, gone=(), more=()):
    return lambda c: c.disk(lambda p: p[n]["content"].update(features=[x for x in p[n]["content"]["features"] if x not in gone] + list(more)))


def several(*plants):
    return lambda c: [p(c) for p in plants]


def entry(**new):
    return lambda c: c.efi(lambda efi, own: own.update(new))


def no_entry(c):
    c.efi(lambda efi, own: (efi["entries"].remove(own), efi["boot_order"].remove(own["number"])))


def path(p, side="b", **new):
    return lambda c: c.path(p, side, **new)


def lose(*paths):
    return lambda c: c.lose(*paths)


def xattr(p, name, value):
    return lambda c: c.path(p, xattrs={**{k: v for k, v in c.files.b[p]["xattrs"].items() if k != name}, **({name: value} if value else {})})


def text(name, change):
    return lambda c: c.text(name, change)


def section(name, lines):
    """That section of a state's text with LINES in it."""
    return lambda t: re.sub(rf"(^== {name}\n)(?:(?!== ).*\n)*", lambda m: m[1] + lines, t, flags=re.M)


def grub(c):
    for p in [p for p in c.files.b if re.match(r"boot/grub/(x86_64-efi|i386-pc)/.*\.mod$", p)]:
        c.lose(p)


def todays(c):
    """Both states as today's guest.sh writes them."""
    c.earlier = False
    for w in "src", "dst":
        c.text(f"{w}-state.txt", lambda t: re.sub(r"^(== (?:swaps|packages)\n)(?===)", r"\1nothing\n", t, flags=re.M) + "== end\n")


def notes(change):
    def each(v):
        v["mondo"]["notes"] = [x for n in v["mondo"]["notes"] for x in change(n)]
    return lambda c: c.json("layout.json", each)


def by_label(old, new):
    def change(p):
        p[0]["links"] = [x for x in p[0]["links"] if x != old] + ([new] if new else [])
    return lambda c: c.disk(change)


def listed(which, p, change):
    """Mondo's own list of the set that has P, with P's record changed; None: with none."""
    def plant(c):
        name = c.own(f"medium/archives/{which}_list.{c.files.one_set(p)}.gz")
        records = gzip.open(name).read().split(b"\n\n")
        i = next(i for i, r in enumerate(records) if r.strip(b"\n").split(b"\n")[0] == b"# file: " + p.encode())
        new = change(records[i].decode()) if change else None
        assert new != records[i].decode(), f"{p} isn't changed"
        records[i:i + 1] = [new.encode()] if new else []
        gzip.open(name, "wb").write(b"\n\n".join(records))
    return plant


def no_file(name):
    return lambda c: os.remove(c.own(name(c)))


def before(p):
    """As if P had last been changed before the backup began."""
    return lambda c: setattr(c.files, "changed", c.files.changed - {p})


def label(p, kind, side="b"):
    return lambda c: c.path(p, side, xattrs={"security.selinux": f"system_u:object_r:{kind}:s0\0".encode().hex()} if kind else {})


def initrd(cell):
    return next(p for p, v in cell.files.a.items() if p.startswith("boot/initrd.img-") and v["type"] == "file")


KN, ZO, NE, EL, UB, RO = "debian13-4kn", "zorin18-ext4", "neon24", "elementary8", "ubuntu26-uefi", "rocky10-old"
FW = "etc/fwupd/fwupd.conf"
BIG = "srv/awkward/a/big", "srv/awkward/zz/big2"
ACL, AN_ACL = "system.posix_acl_access", "0200000001000600ffffffff020006000100000004000400ffffffff10000600ffffffff20000400ffffffff"
ISNT, NOTHING, ENTRIES = "isn't what the layout says", "neither an open point nor a note", "firmware's entries"
CUT = "no whole record of its state"

# The name, the cell, what is planted, the class it must get, and what its row must say.
# The class None is for what must pass as the kept cell does, and "as Mondo read it" for
# what must pass by a row of that class.
PLANTS = [
    # The restored machine against the layout, whatever a point says of the source.
    ("ext4: another block size, inode size, features, FAT16, 64 sectors a cluster", KN, several(
        content(2, block_size=1024, inode_size=128), features(2, ("has_journal", "extent")),
        content(0, fat_bits=16, version="FAT16", sectors_per_cluster=64)), "SILENT", ISNT),
    ("ext4: block size 1024", KN, content(2, block_size=1024), "SILENT", ISNT + ".*block_size: 1024"),
    ("ext4: inode size 128", KN, content(2, inode_size=128), "SILENT", ISNT + ".*inode_size: 128"),
    ("ext4: no journal", KN, features(2, ("has_journal",)), "SILENT", ISNT + ".*features"),
    ("ext4: no extents", KN, features(2, ("extent",)), "SILENT", ISNT + ".*features"),
    ("ext4: the source's feature that the layout hasn't", KN, features(2, (), ("metadata_csum_seed",)), "SILENT", ISNT + ".*features"),
    ("FAT16", KN, content(0, fat_bits=16, version="FAT16"), "SILENT", ISNT + ".*fat_bits: 16"),
    ("FAT: 64 sectors a cluster", KN, content(0, sectors_per_cluster=64, cluster_size=64 * 4096), "SILENT", ISNT + ".*cluster_size: 262144"),
    ("/boot: three values of ext4", ZO, several(content(0, inode_size=128, reserved_blocks=1), features(0, ("metadata_csum",))),
     "SILENT", ISNT + "(?=.*features)(?=.*inode_size)(?=.*reserved_blocks)"),
    ("/boot: inode size", ZO, content(0, inode_size=128), "SILENT", ISNT + ".*inode_size"),
    ("/boot: reserved blocks", ZO, content(0, reserved_blocks=1), "SILENT", ISNT + ".*reserved_blocks"),
    ("/boot: features", ZO, features(0, ("metadata_csum",)), "SILENT", ISNT + ".*features"),
    ("/boot: a value that the layout doesn't have", ZO, content(0, inodes_per_group=999), "SILENT", NOTHING + ".*inodes_per_group"),
    ("swap: another UUID", KN, content(1, uuid="00000000-0000-4000-8000-000000000000"), "SILENT", ISNT + ".*uuid"),
    ("a partition that is smaller", KN, lambda c: c.disk(lambda p: p[2].update(sectors=p[2]["sectors"] - 256)), "SILENT", ISNT + ".*sectors"),
    ("a partition more", KN, lambda c: c.disk(lambda p: p.append({**p[2], "name": "vda4", "number": 4})), "SILENT", ISNT + ".*4 of them"),
    ("LVM: a volume that didn't grow as far as it should", EL, lambda c: c.json("dst-dump.json", lambda v: v["storage"]["dm_devices"][0].update(
        size_bytes=v["storage"]["dm_devices"][0]["size_bytes"] - (4 << 20))), "SILENT", r"dm_devices\.0\.size_bytes"),
    ("LVM: a larger disk that nothing says is one", EL, text("fit", lambda t: "\n"), "SILENT", ISNT + ".*size_bytes"),
    # The firmware's entry, where the source had none and where it had one.
    *((f"{name}: {what}", cell, plant, "SILENT", ENTRIES + ".*" + word) for name, cell in (("no entry on the source", KN), ("an entry on the source", NE)) for what, plant, word in (
        ("deleted", no_entry, "no entry"),
        ("GRUB without shim, and inactive", lambda c: c.efi(lambda efi, own: own.update(file=own["file"].replace("shim", "grub"), active=False)), "no entry"),
        ("GRUB without shim", lambda c: c.efi(lambda efi, own: own.update(file=own["file"].replace("shim", "grub"))), "no entry"),
        ("inactive", entry(active=False), "no entry.*inactive"),
        ("another description", entry(description="Linux"), "no entry"),
        ("not in the boot order", lambda c: c.efi(lambda efi, own: efi["boot_order"].remove(own["number"])), "boot order"),
        ("hidden", entry(hidden=True), "hidden"),
        ("of another partition", lambda c: c.efi(lambda efi, own: own["partition"].update(start_lba=4096)), "no entry"),
        ("one more", lambda c: c.efi(lambda efi, own: efi["entries"].append({**own, "number": "00AA", "description": "more"})), "an entry more"),
        ("started by the firmware's own", lambda c: c.efi(lambda efi, own: efi.update(boot_current="0001")), "started by"))),
    # Mount points, and what the ctime excuses.
    ("/tmp, which was a mount point: mode and owner", KN, path("tmp", mode=0o755, uid=1000), "COMPARE", "files: (mode|owner).*tmp"),
    ("/tmp, a plain directory: mode", ZO, path("tmp", mode=0o755), "COMPARE", "files: mode.*tmp"),
    ("/tmp, a plain directory: missing", ZO, lose("tmp"), "COMPARE", "files: missing.*tmp"),
    ("/tmp, a plain directory: owner", ZO, path("tmp", uid=1000), "COMPARE", "files: owner.*tmp"),
    *((f"/{p} is missing", KN, lose(p), "COMPARE", f"files: missing.*{p}") for p in ("run", "proc", "sys", "dev", "tmp")),
    ("/sys: a mode that sysfs doesn't have", KN, path("sys", mode=0o700), "COMPARE", "files: mode.*sys"),
    ("/run: mode", KN, path("run", mode=0o700), "COMPARE", "files: mode.*run"),
    ("/dev: owner", KN, path("dev", uid=5), "COMPARE", "files: owner.*dev"),
    ("a file below /run", KN, path("run/planted", type="file", mode=0o644, uid=0, gid=0, mtime=0, size=1, blocks=8, sha256="0", holes=False, xattrs={}),
     "COMPARE", "files: extra.*run/planted"),
    *((f"changed since, by the ctime: {what}", ZO, plant, "COMPARE", f"files: {kind}.*{p}") for what, plant, kind, p in (
        ("/var/tmp 0755", path("var/tmp", mode=0o755), "mode", "var/tmp"),
        ("/var/log, owner", path("var/log", uid=5), "owner", "var/log"),
        ("/etc/cups 0777", path("etc/cups", mode=0o777), "mode", "etc/cups"),
        ("/var/log/syslog, mode", path("var/log/syslog", mode=0o666), "mode", "var/log/syslog"),
        ("/var/log/syslog, owner", path("var/log/syslog", uid=1000), "owner", "var/log/syslog"),
        ("/var/log/syslog, an attribute", xattr("var/log/syslog", "user.x", "00"), "user-xattr", "var/log/syslog"),
        ("/var/log/syslog, an ACL", xattr("var/log/syslog", ACL, "0200000001000600ffffffff"), "acl", "var/log/syslog"),
        ("/var/log/syslog is a directory", path("var/log/syslog", type="dir"), "type", "var/log/syslog"),
        ("/var/log/syslog is missing", lose("var/log/syslog"), "missing", "var/log/syslog"))),
    # Evidence that isn't there.
    *((f"{w}-state.txt {what}", ZO, text(f"{w}-state.txt", change), judge.HARNESS, CUT + word) for w in ("src", "dst") for what, change, word in (
        ("is empty", lambda t: "", ".*is cut"),
        ("is cut", lambda t: t[:t.index("== firmware")], ".*is cut"),
        ("is cut in its last section", lambda t: t[:-30], ".*is cut"),
        ("has nothing of the units", section("system", ""), ".*system is empty"),
        ("has nothing of the mounts", section("mounts", ""), ".*mounts is empty"),
        ("has nothing of SELinux", section("selinux", ""), ".*selinux is empty"),
        ("has no kernel", section("note", ""), ""))),
    ("dst-state.txt: nothing of the packages", ZO, text("dst-state.txt", section("packages", "")), "COMPARE", "packages: - "),
    ("dst-state.txt: nothing of the swaps", KN, text("dst-state.txt", section("swaps", "")), "COMPARE", "swaps: - "),
    ("today's guest.sh", KN, todays, None, ""),
    ("today's guest.sh: an empty section", KN, several(todays, text("dst-state.txt", section("packages", ""))), judge.HARNESS, CUT + ".*packages is empty"),
    ("today's guest.sh: the same section empty on both sides", KN, several(todays, *(text(f"{w}-state.txt", section("packages", "")) for w in ("src", "dst"))),
     judge.HARNESS, CUT + ".*packages is empty"),
    ("today's guest.sh: no end", KN, several(todays, text("dst-state.txt", lambda t: t.replace("== end\n", ""))), judge.HARNESS, CUT + ".*is cut"),
    ("an earlier guest.sh's state in a cell of today", KN, lambda c: setattr(c, "earlier", False), judge.HARNESS, CUT),
    ("guesses.txt: 0 passed", KN, text("guesses.txt", lambda t: "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 559 filtered out\n"),
     judge.HARNESS, "has not judged this guest"),
    ("guesses.txt: 0 passed, with the row", KN, text("guesses.txt", lambda t: t.replace("1 passed", "0 passed")), "SILENT", "judge_these"),
    ("guesses.txt: of another guest", KN, text("guesses.txt", lambda t: t.replace(KN, "devuan6")), judge.HARNESS, "has not judged this guest"),
    ("guesses.txt is empty", KN, text("guesses.txt", lambda t: ""), judge.HARNESS, "has not judged this guest"),
    ("backup-start is of another day", KN, lambda c: setattr(c.files, "start", 0), judge.HARNESS, "backup-start"),
    ("check of the backup: cut short", KN, lambda c: c.json("restore/check-media.out", lambda v: v["counts"].update(sets=12)), judge.HARNESS, "didn't read the whole"),
    ("check of the backup: another exit status", KN, text("restore/steps.tsv", lambda t: re.sub(r"(?m)^check-media\t4", "check-media\t1", t)), judge.HARNESS, "didn't read the whole"),
    ("unpack.out is cut", KN, text("restore/unpack.out", lambda t: t[:300]), judge.HARNESS, "isn't whole"),
    ("unpack.out is of another backup", KN, text("restore/unpack.out", lambda t: t.replace("51 file sets", "66 file sets")), judge.HARNESS, "isn't whole"),
    # Labels.
    ("another label", KN, content(0, label="OTHER"), "SILENT", NOTHING + ".*content.label"),
    ("another label in the boot sector", KN, content(0, boot_sector_label="OTHER"), "SILENT", NOTHING + ".*boot_sector_label"),
    ("another label: its link", KN, by_label("", "/dev/disk/by-label/OTHER"), "SILENT", NOTHING + ".*by-label/OTHER"),
    ("a lost label that no note names", KN, notes(lambda n: [{**n, "text": n["text"].replace("vda1, vda2, vda3", "vda1, vda2")}]), "SILENT", NOTHING + r".*partitions\.2\.content\.label"),
    ("lost labels in two notes", KN, notes(lambda n: [n] if n["code"] != "no_label" else [
        {**n, "text": n["text"].replace("vda1, vda2, vda3", x)} for x in ("vda3", "vda1, vda2")]), None, ""),
    ("a new name of a partition", KN, lambda c: c.disk(lambda p: p[0].update(partlabel="OTHER")), "SILENT", NOTHING + ".*partlabel"),
    # Files.
    ("a big file's link is lost", KN, several(*(path(p, links=None) for p in BIG)), "COMPARE", "files: hard links.*big"),
    ("a link within a set is lost", KN, several(path("srv/awkward/a/hard1", links=None), path("srv/awkward/a/hard2", links=None)), "COMPARE", "files: hard links.*hard1"),
    ("a file in /dev", KN, lambda c: c.path("dev/planted", **{**c.files.b["etc/hostname"]}), "COMPARE", "files: extra.*dev/planted"),
    ("a file in /dev in the place of a node", KN, lambda c: c.path("dev/autofs", **{**c.files.b["etc/hostname"]}), "COMPARE", "files: extra.*dev/autofs"),
    ("a node in /dev that Mondo didn't list", KN, lambda c: c.path("dev/planted", **{**c.files.b["dev/null"]}), "COMPARE", "files: extra.*dev/planted"),
    ("an empty initrd", KN, lambda c: c.path(initrd(c), size=0, sha256="0"), "COMPARE", "files: content.*initrd"),
    ("half an initrd", KN, lambda c: c.path(initrd(c), size=c.files.a[initrd(c)]["size"] // 2, sha256="0"), "COMPARE", "files: content.*initrd"),
    ("no initrd", KN, lambda c: c.lose(initrd(c)), "COMPARE", "files: missing.*initrd"),
    ("no grub.cfg", KN, lose("boot/grub/grub.cfg"), "COMPARE", "files: missing.*grub.cfg"),
    ("an empty grub.cfg", KN, path("boot/grub/grub.cfg", size=0, sha256="0"), "COMPARE", "files: content.*grub.cfg"),
    ("no GRUB modules (UEFI)", KN, grub, "COMPARE", "files: missing.*x86_64-efi"),
    ("no GRUB modules (BIOS)", ZO, grub, "COMPARE", "files: missing.*i386-pc"),
    ("other contents", KN, path("etc/passwd", sha256="0"), "COMPARE", "files: content.*etc/passwd"),
    ("a missing file", KN, lose("etc/hostname"), "COMPARE", "files: missing.*etc/hostname"),
    ("a file more", KN, lambda c: c.path("etc/planted", **{**c.files.b["etc/hostname"]}), "COMPARE", "files: extra.*etc/planted"),
    ("no setuid", KN, path("srv/awkward/a/suid", mode=0o750), "COMPARE", "files: mode.*suid"),
    ("another owner", KN, path("srv/awkward/a/owner", uid=0), "COMPARE", "files: owner.*a/owner"),
    ("a second later", KN, lambda c: c.path("etc/hostname", mtime=c.files.b["etc/hostname"]["mtime"] + 10**9), "COMPARE", "files: mtime.*etc/hostname"),
    ("written on the source since, and with a later time", KN, lambda c: c.path("var/log/mondoarchive.log", mtime=c.files.a["var/log/mondoarchive.log"]["mtime"] + 10**9),
     "COMPARE", "files: mtime.*mondoarchive.log"),
    # What Mondo read: a file that was changed while it ran.
    ("Mondo read it: the ctime is from before the start", UB, before(FW), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: restored with another mode", UB, path(FW, mode=0o600), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: the ACL list has another mode", UB, listed("acl", FW, lambda t: t.replace("group::r--", "group::---")), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: the ACL list and the restored mode are another", UB, several(
        path(FW, mode=0o640), path(FW, "a", mode=0o600), listed("acl", FW, lambda t: t.replace("other::r--", "other::---"))), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: the ACL list doesn't have it", UB, listed("acl", FW, None), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: no ACL list", UB, no_file(lambda c: f"medium/archives/acl_list.{c.files.one_set(FW)}.gz"), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: no archive", UB, no_file(lambda c: "medium/archives/" + os.path.basename(c.files.archive(FW))), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: evidence is missing", UB, text("guesses.txt", lambda t: ""), "COMPARE", "files: mode.*fwupd.conf"),
    ("Mondo read it: a directory", UB, several(path("etc/fwupd", "a", mode=0o700), lambda c: setattr(c.files, "changed", c.files.changed | {"etc/fwupd"})),
     "COMPARE", "files: mode.*etc/fwupd"),
    ("Mondo read it: an attribute", UB, path(FW, "a", xattrs={"user.x": "00"}), "COMPARE", "files: user-xattr.*fwupd.conf"),
    ("Mondo read it: the owner", UB, path(FW, "a", uid=1), judge.READ, "files: owner.*source 1:0; archive 0:0; Mondo's ACL list 0:0; restored 0:0"),
    ("Mondo read it: restored with another owner", UB, path(FW, uid=1), "COMPARE", "files: owner.*fwupd.conf"),
    ("Mondo read it: the ACL list has another owner", UB, several(path(FW, "a", uid=1), listed("acl", FW, lambda t: t.replace("owner: root", "owner: daemon"))),
     "COMPARE", "files: owner.*fwupd.conf"),
    ("Mondo read it: an ACL that the source got since", UB, path(FW, "a", xattrs={ACL: AN_ACL}),
     judge.READ, "files: acl.*source .*user:1:6.*; Mondo's xattr list none; Mondo's ACL list none; restored none"),
    ("Mondo read it: an ACL that the list has and that isn't restored", UB, several(path(FW, "a", xattrs={ACL: AN_ACL}),
        listed("acl", FW, lambda t: t.replace("group::r--", "user:1:rw-\ngroup::r--\nmask::r--"))), "COMPARE", "files: acl.*fwupd.conf"),
    # The label of a mount point, and of nothing else.
    ("the label of a plain directory", RO, label("home", "var_run_t"), "COMPARE", "files: selinux.* home"),
    ("no label on a plain directory", RO, label("mnt", None), "COMPARE", "files: selinux.* mnt"),
    ("/tmp, on which nothing was mounted: another label", RO, label("tmp", "proc_t"), "COMPARE", "files: selinux.* tmp"),
    ("/tmp, on which nothing was mounted: no label", RO, label("tmp", None), "COMPARE", "files: selinux.* tmp"),
    ("/tmp, on which nothing was mounted: the list's label, and the source has another", RO, label("tmp", "proc_t", "a"), "COMPARE", "files: selinux.* tmp"),
    ("/run: a label that isn't the list's", RO, label("run", "proc_t"), "COMPARE", "files: selinux.* run"),
    ("/run: no label, though the list has one", RO, label("run", None), "COMPARE", "files: selinux.* run"),
    ("/run: the list has another", RO, listed("xattr", "run", lambda t: re.sub("=0x.*", "=0x" + b"system_u:object_r:tmpfs_t:s0\0".hex(), t)), "COMPARE", "files: selinux.* run"),
    ("/mnt/work: a label that the backup doesn't have", RO, label("mnt/work", "tmp_t"), "COMPARE", "files: selinux.* mnt/work"),
    ("/mnt/work: a list with nothing in it", RO, lambda c: gzip.open(c.own(f"medium/archives/xattr_list.{c.files.one_set('mnt/work')}.gz"), "wb").close(), "COMPARE", "files: selinux.* mnt/work"),
    ("/mnt/work: nothing was mounted there", RO, several(lambda c: setattr(c.files, "mounted", [x for x in c.files.mounted if x != "mnt/work"]),
        lambda c: setattr(c.files, "disks", [])), "COMPARE", "files: selinux.* mnt/work"),
    ("/mnt/work: the disk there has a label on its top directory", RO, lambda c: setattr(c.files, "disk_label", True), "COMPARE", "files: selinux.* mnt/work"),
    ("/mnt/work: in a cell of today nobody looked at the disk", RO, several(todays, lambda c: setattr(c.files, "changed", {"etc"})), "COMPARE", "files: selinux.* mnt/work"),
    ("/run: no label, and the list has none", RO, several(label("run", None), listed("xattr", "run", None)), "COMPARE", "files: selinux.* run"),
    ("an open point that says the backup is of a part of the system", RO, lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "part_saved", "kind": "possible", "paths": [], "what": "it isn't certain that the whole system is in the backup"})), "COMPARE", "open point part_saved"),
    ("a label below a mount point", RO, several(lambda c: [c.path("run/planted", s, **{**c.files.b["etc/hostname"]}) for s in "ab"], label("run/planted", "var_run_t"),
        lambda c: setattr(c.files, "sets", {**c.files.sets, "run/planted": c.files.sets["run"]})), "COMPARE", "files: selinux.* run/planted"),
    ("a file more below a mounted snap", UB, lambda c: c.path(sorted(c.files.snaps)[0] + "/planted", **{**c.files.b["etc/hostname"]}), "COMPARE", "files: extra.*snap/.*planted"),
    ("no capability", KN, xattr("srv/awkward/a/cap", "security.capability", None), "COMPARE", "files: capability.*cap"),
    ("no ACL", KN, xattr("srv/awkward/a/acl", ACL, None), "COMPARE", "files: acl.*acl"),
    ("a link to elsewhere", KN, path("srv/awkward/zz/link", target="elsewhere"), "COMPARE", "files: symlink target.*zz/link"),
    ("a big file's holes are lost", KN, path("srv/awkward/a/sparse", holes=False, hole_blocks=0), "COMPARE", "files: holes lost.*sparse"),
    # The running system, and what the programs say.
    ("a failed unit", KN, text("dst-state.txt", section("system", "degraded\nfailed cron.service\n")), "COMPARE", "failed cron"),
    ("other mount options", KN, text("dst-state.txt", lambda t: t.replace("/dev/vda3 ext4 rw", "/dev/vda3 ext4 ro")), "COMPARE", "mounts: "),
    ("unpack.out: a note of a kind that no document has", KN, text("restore/unpack.out", lambda t: t.replace("Notes (11):\n", "Notes (12):\n  /etc/passwd: something else was wrong\n")),
     "COMPARE", "Notes: something else was wrong"),
    ("unpack.out: a note on a path that it can't be of", KN, text("restore/unpack.out", lambda t: t.replace("  /dev/disk/by-diskseq/5: a device", "  /etc/passwd: a device")),
     "COMPARE", "a device that was gone.*etc/passwd"),
    ("unpack.out: a file that wasn't restored", KN, text("restore/unpack.out", lambda t: t.replace("backup (2):\n", "backup (3):\n  /etc/passwd: it is listed, and isn't in the set: gone or unreadable at the time (set 3)\n")),
     "COMPARE", "it is listed.*etc/passwd"),
    ("unpack.out: damage", KN, text("restore/unpack.out", lambda t: t.replace("backup (2):\n", "backup (3):\n  /etc/passwd: its checksum is wrong (set 3)\n")),
     "COMPARE", "its checksum is wrong"),
    ("unpack.out: more than it lists", KN, text("restore/unpack.out", lambda t: t.replace("Notes (11):", "Notes (99):")), "COMPARE", "doesn't list all"),
    ("unpack.out: a point that isn't the layout's", KN, text("restore/unpack.out", lambda t: t.replace("  FAT32 on vda1", "  FAT16 on vda1")), "COMPARE", "no open point"),
    ("unpack.out: another end", KN, text("restore/unpack.out", lambda t: t.replace("Finished, but", "Stopped, and")), "COMPARE", "its last line"),
]


def tests(job):
    """One kept cell and some of its plants: whether each did what it should, and a line."""
    (records, guest, sub), first, plants = job
    kept, out, read = Cell(records, guest, sub), [], []
    row = lambda r: " ".join(map(str, r))

    def run(plant):
        with tempfile.TemporaryDirectory() as d:
            c = kept.copy(d)
            if plant:
                plant(c)
            rows = c.judged()
            read[:] = [row(r) for r in rows if r[0] == judge.READ]
            return [r for r in rows if r[0] in BAD]

    def told(ok, name, bad):
        out.append((ok, f"{'ok   ' if ok else 'WRONG'} {guest}: {name}" + ("" if ok else ": " + (" | ".join(row(r)[:300] for r in bad[:3]) or "it passes"))))

    if first:
        # Each row that fails must be one that is known, and each that is known must be there.
        want, bad = WANT[guest], run(None)
        told(len(bad) == len(want) and all(any(r[0] == w and re.search(s, row(r)) for r in bad) for w, s in want),
             "the kept cell: " + (", ".join(s for _, s in want) if want else "PASS"), bad)
        want = AS_READ.get(guest, [])
        told(len(read) == len(want) and all(any(re.search(s, r) for r in read) for s in want), f"the kept cell: {len(want)} as Mondo read it", [read])
    for name, _, plant, word, says in (PLANTS[i] for i in plants):
        bad = run(plant)
        if word == judge.READ:
            told(not bad and any(re.search(says, r) for r in read), name, bad or [["passes, but not as Mondo read it", *read]])
            continue
        told(not bad if word is None else any(r[0] == word and re.search(says, row(r)) for r in bad), name, bad)
    return out


def stamps(records):
    return {p: (s.st_mtime_ns, s.st_size) for guest in WANT for d, _, names in os.walk(f"{records}/{guest}") for p in (f"{d}/{n}" for n in names) for s in [os.lstat(p)]}


def main(records, sub="", pattern=""):
    jobs, t0, before = [], time.time(), stamps(records)
    assert len({p[0] for p in PLANTS}) == len(PLANTS)
    for guest in WANT:
        plants = [i for i, p in enumerate(PLANTS) if p[1] == guest and re.search(pattern, p[0])]
        if plants or not pattern and os.path.exists(f"{records}/{guest}/{sub}"):
            jobs += [((records, guest, sub), not i, plants[i:i + 12]) for i in range(0, len(plants) or 1, 12)]
    done = []
    with multiprocessing.Pool(min(4, os.cpu_count())) as pool:      # up to 2 GiB each
        for some in pool.imap(tests, jobs):
            done += some
            print("\n".join(line for _, line in some), flush=True)
    wrong = sum(not ok for ok, _ in done)
    print(f"{len(done)} tests, {wrong} wrong, {time.time() - t0:.0f} s")
    if stamps(records) != before:
        print("WRONG: the kept records were changed")
        return 1
    return 1 if wrong or not done else 0


if __name__ == "__main__":
    if not 2 <= len(sys.argv) <= 4 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    sys.exit(main(*sys.argv[1:]))
