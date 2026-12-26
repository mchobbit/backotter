#!/usr/bin/env python3
"""zimaos-judge.py: the ZimaOS restore rehearsal's judges
(testvm/realworld/zimaos-restore-qemu.sh; docs/design/zimaos.md).

Usage: zimaos-judge.py fs FSMETA.py SRC-META.json DST-META.json [--churn SRC-AFTER.json]
       zimaos-judge.py etc FSMETA.py SRC-ETC.json DST-ETC.json [--churn A.json B.json]

Run it as python3 -I.  It lives here, not in testvm/holttest1d/judge.py,
because judge.py is a HoltTest key input (a change to it re-keys every PASS
cell) and these rules serve the rehearsal only; it reads judge.py's
load_json, _WRITTEN and snapshot_holes_why by path, read-only.

The fs form holds a restored ZimaOS's p7 and p8, recorded by fsmeta.py at
mnt/overlay and var/lib/casaos_data under a scratch root, to the source's
(ZIMAOS_SOURCE's comment).  --churn SRC-AFTER.json (a live dump): the
source recorded again after the backup; what changed between its two
records is excused, and counted.

The etc form holds a restored ZimaOS's /etc after its first boot to the
source's by content (ZIMAOS_ETC_HELD's comment).  --churn A.json B.json: two
records of /etc from two boots that rebuilt nothing; what differs between
them is a boot's own, excused and counted.

Exit 0: no difference; 1: differences (each a DIFF line); else a usage or
input error."""

import importlib.util
import os
import re
import sys


def _load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


# judge.py, read-only: its main() runs only as __main__.
judge = _load("judge", os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "holttest1d", "judge.py"))
load_json = judge.load_json


# A ZimaOS source (docs/design/zimaos.md): the records are of p7
# (casaos-overlay) and p8 (casaos-data) where ZimaOS mounts them,
# mnt/overlay and var/lib/casaos_data, the backup's own tree (no /: the
# system is two raw squashfs slots, which the rehearsal holds to the source
# by their SHA-256).  The recording mounts them read-only under a scratch
# root of its own, whose ".", mnt, var and var/lib are on neither
# partition: left out of both records (ZIMAOS_SCRATCH).  The restore may
# differ from the source in work_etc's contents only (the /etc overlay's
# work directory, overlayfs's scratch: load restores it empty, a live
# dump's p7 being files) and in what the zimaos boot stage writes by design:
# its log on p8 (/DATA/.bko-holt, decision 9) and so p8's root directory's
# times.  No boot-stage rule of judge.py's applies (nothing else is written:
# no grub-install, no initramfs, no chroot).  A live dump's source (--churn
# AFTER.json, the same tree recorded again right after the backup, as SRC
# was right before it) changes as the backup reads it: a path whose entry
# differs between the two source records, or is in one only, changed on the
# running ZimaOS while the backup read it, and the backup may hold either
# state; any difference of it is excused as such, and counted.  Beyond those
# only what no archiver keeps is excused (generic_why).  Nothing else may
# differ.
ZIMAOS_SOURCE = ("mnt/overlay/upper_etc", "var/lib/casaos_data")
ZIMAOS_SCRATCH = (".", "mnt", "var", "var/lib")
_ANY_KIND = {"missing", "extra", "type", "content", "mode", "owner", "mtime", "mtime (dirs)", "mtime (symlinks)",
             "atime", "atime (dirs)", "atime (symlinks)", "symlink target", "device number", "hard links", "selinux",
             "capability", "acl", "user-xattr", "trusted-xattr", "other-xattr", "inode flags", "project ID",
             "ZFS DOS flags", "holes lost", "holes lost (sub-block)", "holes gained", "allocation lost"}
ZIMAOS_STAGE = [
    (r"^mnt/overlay/work_etc/.", _ANY_KIND,
     "the /etc overlay's work directory's contents (overlayfs's scratch, which it wants empty at mount): load restores work_etc empty"),
    (r"^var/lib/casaos_data/\.bko-holt(/|$)", judge._WRITTEN, "load's own log on p8 (/DATA/.bko-holt), copied in by the zimaos boot stage"),
    (r"^var/lib/casaos_data$", {"mtime (dirs)", "atime (dirs)"}, "p8's /DATA/.bko-holt made by the zimaos boot stage"),
]
ZIMAOS_CHURN_WHY = "changed on the running ZimaOS while the live backup read it (it differs between the source's records before and after the backup)"


def zimaos_record(rec):
    """REC without the recording's scratch root (ZIMAOS_SCRATCH)."""
    return {p: e for p, e in rec.items() if p not in ZIMAOS_SCRATCH}


def churn_of(before, after):
    """The paths whose entries differ between records BEFORE and AFTER, or
    that are in one only."""
    return {p for p in before.keys() | after.keys() if before.get(p) != after.get(p)}


def generic_why(kind, p, before, after):
    """What judge.py fs excuses on any source and a ZimaOS tree can hold: what
    no archiver restores as it was."""
    t = before.get(p, {}).get("type")
    if kind == "missing" and t == "socket":
        return "a socket is made by whatever listens on it; no archiver restores one"
    if kind == "hard links" and t == "symlink" and not after.get(p, {}).get("links"):
        return "a hardlinked symlink restored as separate symlinks: the archivers relink regular files only"
    if kind == "hard links" and t in ("chardev", "blockdev", "fifo", "socket") and not after.get(p, {}).get("links"):
        # Overlayfs makes a whiteout (a 0:0 character device) a hard link of
        # work/work/#N; both archivers restore each name as a device of its own.
        return "a hardlinked device, FIFO or socket restored as separate ones: the archivers relink regular files only"
    return judge.snapshot_holes_why(kind, p, before, after)


def report(real, allowed, label):
    for kind, paths in sorted(real.items()):
        print(f"DIFF {kind}: {len(paths)}: {', '.join(paths[:5])}{' ...' if len(paths) > 5 else ''}")
    for why, paths in allowed.items():
        print(f"{label} ({why}): {len(paths)}: {', '.join(paths[:4])}{' ...' if len(paths) > 4 else ''}")


def judge_fs(fsmeta, src_path, dst_path, after_path=None):
    before, after = load_json(src_path), load_json(dst_path)
    if not all(before.get(p, {}).get("type") == "dir" for p in ZIMAOS_SOURCE):
        sys.exit(f"zimaos-judge.py fs: not a ZimaOS tree (p7 at mnt/overlay, p8 at var/lib/casaos_data): {src_path} has no "
                 + " or ".join(ZIMAOS_SOURCE) + " directory")
    before, after = zimaos_record(before), zimaos_record(after)
    churn = churn_of(before, zimaos_record(load_json(after_path))) if after_path is not None else set()
    real, allowed = {}, {}
    for kind, paths in fsmeta.differences(before, after).items():
        for p in paths:
            why = next((w for r, kinds, w in ZIMAOS_STAGE if kind in kinds and re.search(r, p)), None)
            if not why and p in churn:
                why = ZIMAOS_CHURN_WHY
            if not why:
                why = generic_why(kind, p, before, after)
            (allowed.setdefault(why, []) if why else real.setdefault(kind, [])).append(p)
    report(real, allowed, "allowed")
    print(f"ZimaOS: nothing excused but work_etc's contents and load's log on p8: {len(before)} paths of p7 (mnt/overlay) and p8 "
          f"(var/lib/casaos_data) held to the source's"
          + (f"; {len(churn)} paths changed on the running source during the live backup (--churn)" if after_path is not None else ""))
    n = sum(len(v) for v in real.values())
    print(f"{n} differences, {sum(len(v) for v in allowed.values())} allowed")
    sys.exit(1 if n else 0)


# The etc form: the restored ZimaOS's /etc (the merged overlay, read through
# a read-only bind) after its first boot held to the source's, by content
# only: a live dump's p7 comes back as files, so that boot adopts the upper
# as a legacy generation and builds /etc once more (zimaos-etc-overlay;
# decision 1), whose copies may carry new times.  ZIMAOS_ETC_HELD are the
# kinds held; the others are counted, not judged.  --churn A B: two records
# of /etc from two boots that rebuilt nothing (the offline restore's boot,
# the live source's), whose differing paths are what a boot itself writes
# in /etc; those are excused, and counted.
ZIMAOS_ETC_HELD = ("missing", "extra", "type", "content", "mode", "owner", "symlink target", "device number")


def judge_etc(fsmeta, src_path, dst_path, churn_paths=None):
    before, after = load_json(src_path), load_json(dst_path)
    churn = churn_of(load_json(churn_paths[0]), load_json(churn_paths[1])) if churn_paths else set()
    real, excused, other = {}, {}, {}
    for kind, paths in fsmeta.differences(before, after).items():
        for p in paths:
            if kind not in ZIMAOS_ETC_HELD:
                other.setdefault(kind, []).append(p)
            elif p in churn:
                excused.setdefault(kind, []).append(p)
            else:
                real.setdefault(kind, []).append(p)
    for kind, paths in sorted(real.items()):
        print(f"DIFF {kind}: {len(paths)}: {', '.join(paths[:5])}{' ...' if len(paths) > 5 else ''}")
    for kind, paths in sorted(excused.items()):
        print(f"a boot's own (--churn) {kind}: {len(paths)}: {', '.join(paths[:4])}{' ...' if len(paths) > 4 else ''}")
    for kind, paths in sorted(other.items()):
        print(f"not judged ({kind}): {len(paths)}: {', '.join(paths[:4])}{' ...' if len(paths) > 4 else ''}")
    n = sum(len(v) for v in real.values())
    print(f"{n} differences in /etc's content, {sum(len(v) for v in excused.values())} a boot's own, of {len(before)} paths")
    sys.exit(1 if n else 0)


USAGE = ("usage: zimaos-judge.py fs FSMETA.py SRC-META.json DST-META.json [--churn SRC-AFTER.json]\n"
         "       zimaos-judge.py etc FSMETA.py SRC-ETC.json DST-ETC.json [--churn A.json B.json]")


def main(argv):
    form, args = (argv[0], argv[1:]) if argv else (None, [])
    nchurn = {"fs": 1, "etc": 2}.get(form)
    if nchurn is None or len(args) not in (3, 4 + nchurn) or (len(args) > 3 and args[3] != "--churn"):
        sys.exit(USAGE)
    fsmeta = _load("fsmeta", args[0])
    churn = args[4:] or None
    if form == "fs":
        judge_fs(fsmeta, args[1], args[2], churn[0] if churn else None)
    judge_etc(fsmeta, args[1], args[2], churn)


if __name__ == "__main__":
    main(sys.argv[1:])
