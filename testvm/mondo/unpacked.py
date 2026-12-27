#!/usr/bin/env python3
"""Sorts what differs between a system and its Mondo backup, unpacked onto one empty file
system, by the reasons of judge.py.

  unpacked.py compare DIR TESTVM       DIR is what old.sh leaves.  One line for each kind of
                                       difference and its reason, the worst first
  unpacked.py sets DIR TESTVM          the numbers of the sets that `compare` wants to look into

There is no layout here and no boot stage, so that what these bring about is no reason.
What Mondo left out goes by its own log.  What no mount of the source showed is in neither
tree: each such subvolume is a line of its own, a `known gap`.  judge.py asks for a dump and a layout: they are
written here, with only the mounts in the one and nothing but Mondo's list in the other.

Ends with 0, with 4 if a difference has no reason, and with 5 if the records prove nothing.
"""
import gzip
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import judge  # noqa: E402

SETUP = "test set-up"
PROPERTY = "btrfs.compression: Not supported (os error 95)"
TWICE = "mondo-unpack.md, The ESP twice"
# Right only where the records show the second copy.  judge.py has no rule for this note.
judge.SAYS += [(
    r"a second copy of the files of the EFI system partition \((/dev/\S+)\)\.  While Mondo ran, that partition was mounted at /boot/efi and also here, .*",
    lambda f, p, m: p == "efi" and m[1].encode() in f.twice and any(x.startswith("efi/") for x in f.sets), TWICE),
    (re.escape(PROPERTY), lambda f, p, m: f.no_btrfs(p), SETUP)]


def mondo_log(d):
    log = open(f"{d}/medium/archives/0.mondoarchive.log", "rb").read()
    return gzip.decompress(log) if log[:2] == b"\x1f\x8b" else log


def stand_ins(d):
    line = re.search(rb"Excluding paths = '(.*)'", mondo_log(d))
    note = {"code": "left_out", "text": " ".join(line[1].decode().split("|")) if line else ""}
    mounts = [{"target": m["target"], "device": m["source"], "fstype": m["fstype"], "devno": m["maj:min"]}
              for m in json.load(open(f"{d}/mounts.json"))["filesystems"]]
    for name, what in (("layout", {"mondo": {"notes": [note], "open": []}, "storage": {}}), ("src-dump", {"storage": {"mounts": mounts}})):
        with open(f"{d}/{name}.json", "w") as f:
            json.dump({"note": "no real one: unpacked.py made it for judge.py", **what}, f)


def no_property(d):
    """The paths, as bko-mondo shows them, that `unpack` says it couldn't give PROPERTY."""
    text = open(f"{d}/restore/unpack.out", encoding="utf-8", errors="surrogateescape").read()
    part = re.search(r"^Not as in the backup \(\d+\):\n((?:  .*\n)*)", text, re.M)
    return set(re.findall(rf"^  /(.*): {re.escape(PROPERTY)}(?: \(set \d+\))?$", part[1], re.M)) if part else set()


class Files(judge.Files):
    def __init__(self, d, testvm):
        super().__init__(d, testvm)
        self.holt.BOOT_STAGE, self.esp, self.earlier = (), (), False
        # Whether systemd had mounted the ESP at /efi too when Mondo, or its find, looked there:
        # the log's table has its automount and the one device at both places.  That device.
        at = set(re.findall(rb"^(\S+) on (/efi|/boot/efi) type (autofs|vfat) \(", mondo_log(d), re.M))
        self.twice = {x for x, where, kind in at if (where, kind) == (b"/efi", b"vfat") and (x, b"/boot/efi", b"vfat") in at
                      and (b"systemd-1", b"/efi", b"autofs") in at}
        if self.twice:
            self.mounted.append("efi")
        self.refused_property = no_property(d)

    def rule(self, kind, p):
        if kind == "extra" and p == "lost+found":
            return "of the new ext4", SETUP
        if kind == "selinux" and self.on_fat(p) and not self.label(p, self.a):
            return "the label that the kernel shows on a FAT, which isn't one here", SETUP
        if kind == "other-xattr" and self.no_btrfs(p) and judge.shown(p) in self.refused_property:
            return "btrfs's own property btrfs.compression: the target here is no btrfs", SETUP
        if self.twice and (p == "efi" or p.startswith("efi/")):
            return self.second(kind, p)
        return super().rule(kind, p)

    def no_btrfs(self, p):
        """Whether P lost btrfs.compression and no other attribute because it was on a btrfs, and
        what it was restored onto is none, as fsmeta.py says of each file."""
        a, b, name = self.a.get(p, {}), self.b.get(p, {}), "btrfs.compression"
        return bool(a.get("btrfs")) and bool(b) and not b.get("btrfs") and name in a["xattrs"] and \
            {k: v for k, v in a["xattrs"].items() if k != name} == b["xattrs"]

    def second(self, kind, p):
        """What is in /efi must be what was restored at /boot/efi, and what the source has there."""
        first = "boot/" + p
        a, b, there = self.a.get(first), self.b.get(p), self.b.get(first)
        same = lambda x, y, *keys: x and y and all(x.get(k) == y.get(k) for k in ("type", *keys))
        if p == "efi":
            if kind in ("mode", "mtime (dirs)") and same(b, there, "mode", "mtime"):
                return "the ESP's own, which systemd had mounted there too", TWICE
        elif kind == "extra" and p in self.sets and same(b, there, "size", "sha256", "mode", "uid", "gid", "mtime") and same(a, b, "size", "sha256", "mtime"):
            return "the ESP a second time: systemd had mounted it there too", TWICE
        return super().rule(kind, p) if kind.startswith("atime") else None


def unseen(d, f, out):
    """The files of the source that no mount of its fstab shows (volumes.py), so that Mondo
    never saw them: by subvolume, and those below a mount point."""
    if not f.volumes[0]:
        out.append((judge.HARNESS, "files", 1, "no record of what the source's mounts don't show", ""))
        return
    for at, fs in f.volumes[0]["btrfs"].items():
        lost = {p: [] for p, v in fs["subvolumes"].items() if not v["place"]}
        for p in fs["files"]:
            of = max((x for x in fs["subvolumes"] if p == x or p.startswith(x + "/")), key=len, default="")
            if p not in (of, "."):
                lost.setdefault(of, []).append(p)
        for v, names in sorted(lost.items()):
            out.append(("known gap", "files: not in the backup", len(names), f"{'subvolume ' + v if v else 'the top level'} of the btrfs of {at}: no mount of fstab shows it, so Mondo never saw it"
                        + (f"; the log on the medium {'lists' if v in f.log_lists else 'does not list'} it" if v else ""), ", ".join(repr(p)[1:-1] for p in sorted(names)[:6])))
    for at, names in f.volumes[0]["beneath"].items():
        if names:
            out.append(("known gap", "files: not in the backup", len(names), f"below the mount point {at}, so Mondo never saw it", ", ".join(repr(p)[1:-1] for p in names[:6])))


def compare(d, testvm):
    f, out = Files(d, testvm), []
    if not f.changed - {""}:
        out.append((judge.HARNESS, "files", 1, "no list of what changed on the source since the backup began", ""))
    judge.unpacked(d, f, f.read_layout(), out)
    judge.files(d, f, out)
    unseen(d, f, out)
    order = [judge.HARNESS, "COMPARE", "known gap", judge.READ, "named", "same"]
    out.sort(key=lambda r: order.index(r[0]))
    for row in out:
        print("\t".join(str(x).replace("\t", " ").replace("\n", " ") for x in row).encode("utf-8", "backslashreplace").decode())
    return {judge.HARNESS: 5, "COMPARE": 4}.get(out[0][0], 0)


if __name__ == "__main__":
    if len(sys.argv) != 4 or sys.argv[1] not in ("compare", "sets"):
        sys.exit(__doc__)
    judge.Files = Files
    stand_ins(sys.argv[2])
    sys.exit({"compare": compare, "sets": judge.sets}[sys.argv[1]](*sys.argv[2:]))
