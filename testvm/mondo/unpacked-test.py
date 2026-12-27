#!/usr/bin/env python3
"""Tests what unpacked.py knows of an ESP that systemd had mounted at /efi too: the records
of a real backup must be judged as they were, and a fault planted in them must be found.

  unpacked-test.py DIR          DIR is what `old.sh rocky9` leaves

The records of 2026-12-27 have the FAT at /boot/efi without the options of the source's fstab,
which rescuer.sh left out then: here its modes are made what Mondo saw.

Nothing in DIR is changed.  It ends with 1 if a plant passes, or if the records themselves
aren't judged as below.
"""
import contextlib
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
LOG = "medium/archives/0.mondoarchive.log"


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


def judged(d, plant=None, log=None):
    """The rows of `compare` for a directory of links to DIR."""
    with tempfile.TemporaryDirectory() as t:
        for n in os.listdir(d):
            if n not in ("layout.json", "src-dump.json", "medium"):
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
    plants = [*PLANTS, *((name, change, "COMPARE", "files: extra 15 no document") for name, change in MOUNTS)]
    for i, (name, plant, word, says) in enumerate(plants):
        if plant is None:
            rows = kept = kept or judged(d)
        else:
            rows = judged(d, log=plant) if i >= len(PLANTS) else judged(d, plant)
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
