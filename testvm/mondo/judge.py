#!/usr/bin/env python3
"""Sorts what differs after a restore from a Mondo backup into the classes of
docs/design/mondo-testing.md ("Judging a guess", "What counts as proven").

  judge.py cell DIR TESTVM GUEST [earlier]    DIR is what cell.sh leaves; `earlier` if
                                       its guest.sh had no word for "nothing" yet
  judge.py sets DIR TESTVM             the numbers of the sets that `cell` wants to look
                                       into and that DIR/medium hasn't
  judge.py result DIR GUEST RESULT STAGE ERROR HOST OPTIONS CODE   writes DIR/result.json

It finds no difference itself.  Of the machine they are the DIFF lines of
testvm/holttest1d/judge.py, of the files those of compare/fsmeta.py, and both
are run as they are.  Each difference must be named by a document or by an open
point or a note of the accepted layout; the reason is printed with it.  One
that isn't is SILENT if it is of the machine, COMPARE if it is of the files.
What only the test brought about is no fault and no known gap: "test set-up".  And
where Mondo's own record shows that it read just what was restored, though the source
has something else, that is "as Mondo read it", each with what every side has.

An open point excuses only what the layout has otherwise than the source.  What was
restored is held against the layout itself: wherever that has a value, the restored
machine must have the same.  Records that aren't there, are cut or are of another
guest prove nothing: HARNESS.  judge-test.py plants each kind of fault.

`cell` ends with 0, with 3 for SILENT, with 4 for COMPARE and with 5 for HARNESS.
"""
import collections
import datetime
import glob
import gzip
import hashlib
import importlib.util
import json
import os
import re
import struct
import subprocess
import sys
import unicodedata
import zlib

# What bko-mondo shows by its bytes, as nobody sees it (entry.rs, unseen).
UNSEEN = re.compile("[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufffb\U000e0000-\U000e0fff]")
UNPACK, LAYOUT, OPTIONS = "mondo-unpack.md", "mondo-layout.md", "mondo-options.md, What can't come back"


def module(path):
    spec = importlib.util.spec_from_file_location(os.path.basename(path)[:-3], path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


# ---- The files.

def listed(d):
    """Path -> the sets that have it, and the big files, which are in no set."""
    sets, big = collections.defaultdict(set), set()
    for f in glob.glob(f"{glob.escape(d)}/medium/archives/filelist.*"):
        n = f.rpartition(".")[2]
        if n.isdigit():
            for line in open(f, encoding="utf-8", errors="surrogateescape", newline="\n"):
                sets[line.rstrip("\n").lstrip("/")].add(int(n))
    for f in glob.glob(f"{glob.escape(d)}/medium/archives/slice-*.00000.dat*"):
        with open(f, "rb") as h:
            name = h.read(512).split(b"\0")[0].decode("utf-8", "surrogateescape").lstrip("/")
        big.add(name)
    return sets, big


def split_links(d):
    """How many files with several names come back as more than one file, since the
    names are in different sets, and what that takes."""
    meta = json.load(gzip.open(f"{d}/src-meta.json.gz"))
    sets, big = listed(d)
    r = collections.Counter()
    for p, v in meta.items():
        names = v.get("links") if v["type"] == "file" else None
        if not names or p != min(names):
            continue
        # (Of a big file every further name comes back as a link: mondo-unpack.md.)
        copies = len({n for x in names if x not in big for n in sets.get(x, ())}) + any(x in big for x in names)
        r["files"] += 1
        r["names"] += len(names)
        if copies > 1:
            r["split"] += 1
            r["copies"] += copies
            r["more_bytes"] += (copies - 1) * v["blocks"] * 512
    return dict(r)


class Files:
    """The two records, what Mondo listed, and when it began."""

    TOPS = "proc", "sys", "dev", "run", "tmp", "mnt/work"       # each has to come back

    def __init__(self, d, testvm):
        self.fsmeta = module(f"{testvm}/compare/fsmeta.py")
        self.stage = module(f"{testvm}/holttest1d/judge.py").BOOT_STAGE
        self.a, self.b = (json.load(gzip.open(f"{d}/{w}-meta.json.gz")) for w in ("src", "dst"))
        self.start = int(open(f"{d}/backup-start").read().split()[0]) * 10**9
        self.sets, self.big = listed(d)
        self.star = bool(glob.glob(f"{glob.escape(d)}/medium/archives/*.star*"))
        # What was changed since then, by its ctime: `rescuer.sh record` asks for it.
        self.changed = set()
        if os.path.exists(f"{d}/src-changed"):
            self.changed = set(open(f"{d}/src-changed", encoding="utf-8", errors="surrogateescape").read().split("\0"))
        log = open(f"{d}/medium/archives/0.mondoarchive.log", "rb").read()
        log = gzip.decompress(log) if log[:2] == b"\x1f\x8b" else log
        # Where a snap was mounted whose image is in the backup and came back whole.
        self.snaps = set()
        for image, at_ in set(re.findall(rb"^/?(var/lib/snapd/snaps/\S+\.snap) on /(snap/\S+) type squashfs ", log, re.M)):
            image, at_ = image.decode(), at_.decode()
            whole = self.a.get(image, {}).get("sha256")
            if at_ == "snap/" + "/".join(image[len("var/lib/snapd/snaps/"):-len(".snap")].rsplit("_", 1)) and whole and whole == self.b.get(image, {}).get("sha256"):
                self.snaps.add(at_)
        # What Mondo's log says it left out, if the page has it too.  These it doesn't
        # name (mondo-layout.md).
        unnamed = "/selinux", "/proc", "/sys", "/dev/shm", "/var/cache/mondo", "/var/cache/mindi"
        self.d = d
        note = " ".join(n["text"] for n in json.load(open(f"{d}/layout.json"))["mondo"]["notes"] if n["code"] == "left_out")
        line = re.search(rb"Excluding paths = '(.*)'", log)
        self.left_out = [e[1:] for e in (line[1].decode() if line else "").split("|") if e.startswith("/") and note and (
            e in unnamed or re.search(re.escape(e) + r"(?![\w/.-])", note))]
        dump = json.load(open(f"{d}/src-dump.json"))
        self.types = {m["target"].strip("/"): m["fstype"] for m in dump["storage"]["mounts"]}
        self.swaps = {x["file"].lstrip("/") for x in dump["storage"].get("swaps") or [] if x.get("type") == "file"}
        # Where something was mounted during the backup that isn't in it: by Mondo's log,
        # which has the table of the mounts.  The backup has such a directory as it was
        # with that on it.
        table = {at_.decode(): what.decode() for what, at_ in re.findall(rb"^(\S+) on /(\S*) type \S+ \(", log, re.M)}
        self.mounted = [t for t in self.TOPS if t in table]
        self.disks = [t for t in self.mounted if table[t].startswith("/dev/")]
        # Whether the disk for the backup, which was at /mnt/work, has a label on its top
        # directory: `rescuer.sh media` says so.  The cells of before 2026-12-24, 6:00,
        # don't have that, and None is all that is known.
        self.disk_label = None
        if os.path.exists(f"{d}/media"):
            top = re.search(r"^xattrs of the top of the disk for the backup:(.*)$", open(f"{d}/media", errors="replace").read(), re.M)
            self.disk_label = "security.selinux" in top[1].split() if top else None

    def under(self, p, tops=None):
        """Whether P is below one of TOPS.  A mount point itself isn't."""
        return any(p.startswith(t + "/") for t in self.mounted if tops is None or t in tops)

    def busy(self, p):
        """Whether P, or the next directory above it, was written after Mondo began."""
        up = os.path.dirname(p)
        while up and up not in self.a:
            up = os.path.dirname(up)
        return any(self.a.get(x, {}).get("mtime", 0) >= self.start for x in (p, up or "."))

    def caught(self, p):
        """Whether the time of the restored P is one that Mondo can have caught it with:
        from before the backup, or no later than the source has now."""
        return self.b[p]["mtime"] <= max(self.start, self.a[p]["mtime"])

    def half(self, p):
        """Whether P is what Mondo makes of a line of a name with a newline in it."""
        return p not in self.a and any(p in q.split("\n") for q in self.a if "\n" in q)

    def gone(self, p):
        """Whether P can have been gone when Mondo came to it, or not one that it reads."""
        return p not in self.a or self.busy(p) or p in self.mounted or self.under(p)

    def renamed(self, p):
        """Whether P is on the source what another name in its directory is in the
        backup, as cups makes X.O of X."""
        a, up = self.a[p], os.path.dirname(p)
        return self.busy(p) and any(
            os.path.dirname(q) == up and b.get("sha256") == a.get("sha256") and b["mtime"] // 10**9 == a["mtime"] // 10**9
            for q, b in self.b.items() if q != p and b["type"] == "file" and b.get("size") == a.get("size"))

    def copied(self, p):
        """Whether P is, by contents and time, a copy that `cp -p` made of another file
        while Mondo ran: APT keeps its list so.  P's own time is then the other's."""
        a, up = self.a[p], os.path.dirname(p)
        return a["type"] == "file" and a["size"] and self.a[up]["mtime"] >= self.start and any(
            b.get("sha256") == a["sha256"] and b["mtime"] == a["mtime"] for q, b in self.a.items() if q != p and b["type"] == "file")

    def named_late(self, p):
        """Whether P got its name after Mondo began, as a log does that is turned over: P
        was changed since then, and so was the directory that has the name."""
        up = os.path.dirname(p)
        return p in self.changed and (self.a.get(up or ".", {}).get("mtime", 0) >= self.start or up not in self.b and self.named_late(up))

    def whole(self, p):
        """Whether what the boot stage wrote can be what it should be: no initrd and no
        grub.cfg is empty or a stump of what it was."""
        return self.b[p]["size"] >= self.a[p]["size"] * 3 / 4

    def fonts(self, p):
        """Whether P is such a cache, which has the directory's time in it and is named
        after the MD5 of its path; or the directory of the caches, last changed by one."""
        top, a, b = "var/cache/fontconfig", self.a[p], self.b[p]
        if p == top:
            return any(self.fonts(q) and abs(b["mtime"] - v["mtime"]) < 10**9 for q, v in self.b.items() if q.startswith(top + "/") and q in self.a)
        if not p.startswith(top + "/") or b["mtime"] < self.start or a["type"] != "file":
            return False
        lost = (q for q, v in self.a.items() if v["type"] == "dir" and v["mtime"] % 10**9 and self.b.get(q, {}).get("mtime") == v["mtime"] // 10**9 * 10**9)
        return any(hashlib.md5(b"/" + os.fsencode(q)).hexdigest() == p[len(top) + 1:].split("-")[0] for q in lost)

    def hidden(self, p):
        """Whether P was on ext4 and had as many blocks as its length needs, so that its
        holes, all there were, took no more than what ext4 had to say where its data are:
        a block for up to 340 pieces, those above them, and one for attributes."""
        a = self.a[p]
        up = p
        while up not in self.types:
            up = os.path.dirname(up)
        need = -(-a["size"] // 4096) * 8
        own = a["blocks"] - (need - a["hole_blocks"])
        data = (need - a["hole_blocks"]) // 8
        return self.types[up] == "ext4" and a["blocks"] >= need and a["hole_blocks"] <= own <= 8 * (data // 340 + data // 340**2 + 3)

    # What the backup itself has of a path.  That excuses two things and no more: a file's
    # mode, owner or ACL that was changed while Mondo ran, and a mount point's label.

    def one_set(self, p):
        """The number of the one set that has P, or None."""
        sets = self.sets.get(p, ())
        return next(iter(sets)) if len(sets) == 1 and p not in self.big else None

    def records(self, which, n):
        """Mondo's `acl` or `xattr` list of set N: path -> its lines."""
        try:
            text = gzip.open(f"{self.d}/medium/archives/{which}_list.{n}.gz").read()
        except (OSError, EOFError, zlib.error):
            return {}
        r = {}
        for record in text.split(b"\n\n"):
            first, *lines = record.strip(b"\n").split(b"\n")
            if first.startswith(b"# file: "):
                name = re.sub(rb"\\([0-7]{3}|\\)", lambda m: b"\\" if m[1] == b"\\" else bytes([int(m[1], 8) & 255]), first[8:])
                name = name.decode("utf-8", "surrogateescape").lstrip("/")
                # Twice is once too often to tell which.
                r[name] = None if name in r else [x.decode("utf-8", "surrogateescape") for x in lines]
        return r

    def archive(self, p):
        """The file of the set that has P."""
        n = self.one_set(p)
        some = [x for x in glob.glob(f"{glob.escape(self.d)}/medium/archives/{n}.*") if re.search(r"/\d+\.(afio|star)\b[^/]*$", x)]
        return some[0] if len(some) == 1 else None

    def header(self, p):
        """Mode, owner and group in the header that the archive has for the file P."""
        archive = self.archive(p)
        # (afio packs each file by itself, and calls it .z.)
        for inside in ("/" + p, p, "/" + p + ".z", p + ".z") if archive else ():
            rows = subprocess.run(["bsdtar", "--numeric-owner", "-tvf", archive, re.sub(r"([\\*?\[\]])", r"\\\1", inside)],
                                  capture_output=True, text=True, errors="replace").stdout.splitlines()
            if rows:
                word, _, uid, gid = rows[0].split()[:4]
                if len(rows) > 1 or word[0] != "-":
                    return None
                mode = sum(1 << 8 - i for i, x in enumerate(word[1:10]) if x in "rwxst")
                mode += sum(bit for i, bit in ((3, 0o4000), (6, 0o2000), (9, 0o1000)) if word[i] in "sStT")
                return mode, int(uid), int(gid)
        return None

    def number(self, name, field, n):
        """The number of an owner or group NAME, by the source's other files."""
        if name.isdigit():
            return int(name)
        for m in [n, *sorted({x for s in self.sets.values() for x in s} - {n})]:
            found = {self.a[q]["uid" if field == "owner" else "gid"] for q, lines in self.records("acl", m).items()
                     if lines and f"# {field}: {name}" in lines and q in self.a and q not in self.changed}
            if found:
                return found.pop() if len(found) == 1 else None
        return None

    def acl(self, p):
        """What Mondo's ACL list has of P: mode, owner and group, and the ACL if it says
        more than the mode."""
        n = self.one_set(p)
        lines = self.records("acl", n).get(p)
        if not lines:
            return None
        said = dict(re.findall(r"^# (owner|group|flags): (.*)$", "\n".join(lines), re.M))
        entries = {}
        for kind, name, perm in re.findall(r"^(user|group|mask|other):([^:]*):([r-][w-][x-])", "\n".join(lines), re.M):
            who = self.number(name, {"user": "owner"}.get(kind, kind), n) if name else None
            if name and who is None:
                return None
            entries[ACL_TAGS[kind, bool(name)], who] = sum(1 << 2 - i for i, x in enumerate(perm) if x != "-")
        if not {(1, None), (4, None), (32, None)} <= entries.keys():
            return None
        mode = entries[1, None] << 6 | entries.get((16, None), entries[4, None]) << 3 | entries[32, None]
        mode += sum(bit for x, bit in zip(said.get("flags", "---"), (0o4000, 0o2000, 0o1000)) if x != "-")
        return mode, *(self.number(said.get(x, ""), x, n) for x in ("owner", "group")), entries if len(entries) > 3 else None

    def as_read(self, kind, p):
        """Whether the backup has just what was restored and the source has something
        else: why that is, and what each has; or None."""
        a, b, n = self.a.get(p), self.b.get(p), self.one_set(p)
        if not a or not b or n is None or a["type"] != b["type"]:
            return None
        if kind == "selinux" and a["type"] == "dir" and p in self.mounted:
            # A mount point itself, never what is below it.
            of = self.records("xattr", n)
            lines = of.get(p, [])
            if lines is None or not of:
                return None
            name = "security.selinux"
            theirs = next((x.partition("=0x")[2].lower() for x in lines if x.startswith(name + "=0x")), None)
            source, restored = a["xattrs"].get(name), b["xattrs"].get(name)
            sides = "; ".join(f"{who} {bytes.fromhex(x).decode(errors='replace').rstrip(chr(0)) if x else 'none'}" for who, x in
                              (("source", source), ("Mondo's xattr list", theirs), ("restored", restored)))
            if restored and restored == theirs:
                return "the label of what was mounted there while Mondo ran", sides
            # What the kernel mounts for itself always has one.
            if not restored and not theirs and p in self.disks and (self.disk_label is False or self.disk_label is None and self.earlier):
                return "the disk that was mounted there while Mondo ran has no label on its top directory, so Mondo's list has none", sides
            return None
        if kind not in ("mode", "owner", "acl") or a["type"] != "file" or p not in self.changed:
            return None
        listed_, header = self.acl(p), self.header(p)
        if not listed_ or not header:
            return None
        if kind == "mode":
            sides = [f"{x:04o}" for x in (a["mode"], header[0], listed_[0], b["mode"])]
        elif kind == "owner":
            sides = [f"{x}:{y}" for x, y in ((a["uid"], a["gid"]), header[1:], listed_[1:3], (b["uid"], b["gid"]))]
        else:
            # An ACL isn't in afio's header.  (star's has one: such a set isn't read here.)
            # unpack goes by the xattr list, and without one there by the ACL list.
            name = "system.posix_acl_access"
            lines = self.records("xattr", n).get(p, [])
            if lines is None or ".afio" not in os.path.basename(self.archive(p)):
                return None
            theirs = next((x.partition("=0x")[2] for x in lines if x.startswith(name + "=0x")), None)
            of = [unpacked_acl(x) for x in (a["xattrs"].get(name), theirs, b["xattrs"].get(name))]
            sides = [shown_acl(x) for x in (of[0], of[1] if theirs else listed_[3], listed_[3], of[2])]
        if not sides[0] != sides[1] == sides[2] == sides[3]:
            return None
        return "changed on the source after Mondo read it, by its ctime", "; ".join(
            f"{who} {x}" for who, x in zip(("source", "Mondo's xattr list" if kind == "acl" else "archive", "Mondo's ACL list", "restored"), sides))

    def why(self, kind, p):
        """What the difference is, and the document that names it, or None."""
        named = self.rule(kind, p)
        if named:
            return named
        if p in self.changed and kind in ("content", "mtime", "mtime (dirs)") and self.caught(p):
            return "changed on the source after Mondo began, by its ctime", OPTIONS
        a, b = self.a.get(p, {}), self.b.get(p, {})
        if kind == "missing" and any(p.startswith(e + "/") for e in self.left_out):
            return "below a path that Mondo leaves out", f"{OPTIONS}; {LAYOUT}, Paths that Mondo leaves out"
        if kind == "content" and p in self.swaps and (a["size"], a["mtime"]) == (b["size"], b["mtime"]):
            return "a swap file in use: the system writes on into it without changing its time", OPTIONS
        if kind in ("content", "mtime", "mtime (dirs)") and self.fonts(p):
            return "fontconfig's cache of a directory whose time had a fraction, made anew in bko-holt's boot stage", OPTIONS
        if kind == "holes lost" and p in self.big and self.hidden(p):
            return "a small hole of a big file, hidden behind ext4's own blocks for the file", f"{UNPACK}, Holes"
        snap = next((m for m in self.snaps if p == m or p.startswith(m + "/")), None)
        if snap and (kind == "mtime (dirs)" if p == snap else kind == "extra" and (p in self.sets or p in self.big)):
            return "a mounted snap's files, kept (user, 2026-12-24)", f"{UNPACK}, Mounted snaps"
        # What is known of it, though it excuses nothing.
        if p in self.mounted and kind != "missing":
            return "a mount point: the backup has it as it was with something mounted there", None
        if p in self.changed:
            return "changed on the source after Mondo began, by its ctime, which is no reason for this", None
        return None

    def rule(self, kind, p):
        a, b = self.a.get(p, {}), self.b.get(p, {})
        for pattern, kinds, _ in self.stage:
            # Mondo's backup has every label and all of GRUB's files, so that none may be
            # missing or another after the boot stage.
            if kind in kinds - {"missing", "selinux"} and re.search(pattern, p) and (kind != "content" or self.whole(p)):
                return "bko-holt's boot stage", "holttest1d/judge.py, BOOT_STAGE"
        listed = p in self.sets or p in self.big
        cache = "usr/lib/rc/cache/"
        if kind in ("mtime", "content") and p.startswith(cache) and self.a.get(cache + "softlevel", {}).get("mtime", 0) >= self.start:
            # OpenRC's savecache: cp -p from /run (seen on Devuan, by the ctime).
            return "written on the source after Mondo read it, at shutdown, with the time of the file in /run", OPTIONS
        if p in self.mounted:
            # The mount point itself is compared as any other directory, but for the times
            # and for the mode that proc and sysfs give theirs.
            if kind in ("mtime (dirs)", "atime (dirs)"):
                return "the time of what was mounted there", f"{UNPACK}, Two more systems"
            if kind == "mode" and p in ("proc", "sys") and (a["mode"], b["mode"]) == (0o755, 0o555):
                return "the mode of what was mounted there", f"{UNPACK}, Results"
        if kind == "missing":
            if p.startswith("tmp/"):
                return "below /tmp, which Mondo leaves out", f"{UNPACK}, Two more systems"
            if any("\n" in x for x in p.split("/")):
                return "a name with a newline", OPTIONS
            if self.under(p):
                return "below a place where something else was mounted", f"{UNPACK}, Two more systems"
            if not listed and p not in self.TOPS and (a["mtime"] >= self.start or self.copied(p) or self.named_late(p)):
                return "made, or named so, after Mondo made its list", f"{UNPACK}, Two more systems"
            if not listed and a["type"] == "socket":
                return "a socket", f"{UNPACK}, star sets"
        elif kind == "extra":
            if self.under(p, ("dev",)) and listed and b["type"] != "file":
                return "device nodes of the running system, which Mondo backs up", f"{UNPACK}, Results"
            if listed and self.busy(p) and not self.under(p):
                return "removed on the source after Mondo read it", OPTIONS
        elif self.under(p, ("dev",)) and kind.split(" ")[0] in ("mode", "mtime", "atime", "owner", "selinux"):
            return "the node of the running system, not the one below devtmpfs", f"{UNPACK}, Two more systems"
        elif kind.startswith("atime"):
            return "atime, which Mondo doesn't record", f"{UNPACK}, Results"
        elif kind.startswith("mtime"):
            if a["mtime"] // 10**9 == b["mtime"] // 10**9 and not self.star and p not in self.big:
                return "the fraction of a second, which afio doesn't store", OPTIONS
            if a["mtime"] >= self.start and self.caught(p):
                return "written on the source after Mondo read it", OPTIONS
            if self.renamed(p):
                return "another file got its name on the source after Mondo read it", OPTIONS
        elif kind in ("content", "allocation lost", "symlink target") and a["mtime"] >= self.start:
            # (A link's target can't be changed: this is another link, made then.)
            return "written on the source after Mondo read it", OPTIONS
        elif kind == "content" and self.renamed(p):
            return "another file got its name on the source after Mondo read it", OPTIONS
        elif kind == "hard links" and a.get("links"):
            # Links are lost between sets, never within one, and a big file's never.
            names, now = set(a["links"]), set(b.get("links") or [p])
            for x in names - now:
                if x in self.b and (x in self.big or p in self.big or self.sets[x] & self.sets[p]):
                    return None
            if now <= names:
                return "hard links between file sets", OPTIONS
        elif kind.startswith("holes lost") and a["size"] <= 64 << 20 and p not in self.big:
            return "holes of a file of up to 64 MiB", f"{UNPACK}, Holes"
        elif kind == "holes gained" and a["size"] > 64 << 20:
            return "zeros of a file of over 64 MiB, as holes", f"{UNPACK}, Holes"
        elif kind == "inode flags":
            return "inode flags", OPTIONS
        return None


ACL_TAGS = {("user", False): 1, ("user", True): 2, ("group", False): 4, ("group", True): 8, ("mask", False): 16, ("other", False): 32}


def unpacked_acl(text):
    """The kernel's form of an ACL, as `acl` gives it."""
    raw = bytes.fromhex(text or "")
    r = {}
    for i in range(4, len(raw), 8):
        tag, perm, who = struct.unpack("<HHI", raw[i:i + 8])
        r[tag, who if tag in (2, 8) else None] = perm
    return r or None


def shown_acl(acl):
    names = {tag: kind for (kind, _), tag in ACL_TAGS.items()}
    return ",".join(f"{names[tag]}:{'' if who is None else who}:{perm}" for (tag, who), perm in sorted(acl.items(), key=str)) if acl else "none"


def sets(d, testvm):
    """The sets whose headers as_read() will ask for."""
    f = Files(d, testvm)
    diff = f.fsmeta.differences(f.a, f.b)
    print(*sorted({f.one_set(p) for kind in ("mode", "owner", "acl") for p in diff.get(kind, ())
                   if p in f.changed and f.a[p]["type"] == "file" and f.one_set(p) is not None and not f.archive(p) and not (f.why(kind, p) or (0, 0))[1]}))
    return 0


def files(d, f, out):
    diff = f.fsmeta.differences(f.a, f.b)
    whole = not any(r[0] == HARNESS for r in out)       # as_read() goes by all the evidence
    for kind, paths in diff.items():
        by = collections.defaultdict(list)
        for p in paths:
            why = f.why(kind, p)
            read = whole and not (why and why[1]) and f.as_read(kind, p)
            if read:
                out.append((READ, f"files: {kind}", 1, read[0], f"{p!r}"[1:-1] + f": {read[1]}"))
            else:
                by[why].append(p)
        for why, some in by.items():
            show = ", ".join(repr(p)[1:-1] for p in some[:6]) + (" ..." if len(some) > 6 else "")
            if why and why[1]:
                out.append(("named", f"files: {kind}", len(some), f"{why[0]} [{why[1]}]", show))
            else:
                out.append(("COMPARE", f"files: {kind}", len(some), "no document names it" + (f": {why[0]}" if why else ""), show))
    out.append(("same", "files", len(f.a.keys() & f.b.keys() - {p for v in diff.values() for p in v}),
                f"of {len(f.a)} on the source and {len(f.b)} restored", ""))


# ---- The machine.

# What two dumps of one machine can differ in beside open points: the field, what the
# restored machine has to have there, the reason, and what names it.  A note of the
# layout counts only for the disks and file systems that it names.
TOOL, NEW = "judge.rs, NEVER: made by the tool, from its size and place", "judge.rs, NEVER: new, and nothing goes by it"
FIELDS = [
    (r"^storage\.disks\.\d+\.partitions\.\d+\.uuid$", bool, "a new GUID of a GPT partition", "note:not_recorded"),
    (r"^storage\.disks\.\d+\.partitions\.\d+\.partlabel$", lambda v: not v, "the name of a GPT partition", "note:not_recorded"),
    (r"\.content\.(label|boot_sector_label)$", lambda v: v is None, "a label that nothing refers to", "note:no_label"),
    (r"\.partition_table\.first_usable_lba$", bool, "fdisk doesn't print it, and no partition is before 2048", "judge.rs, GAPS"),
    (r"\.content\.(heads|sectors_per_track)$", bool, "the FAT's disk geometry, which nothing reads", TOOL),
    (r"\.content\.hash_seed$", bool, "the seed of ext4's directory hashes", NEW),
]
LINKS = [("by-partuuid", "+-", "note:not_recorded"), ("by-partlabel", "-", "note:not_recorded"), ("by-label", "-", "note:no_label")]


OWN, SETUP, HARNESS, READ = "an entry of the firmware's own", "test set-up", "HARNESS", "as Mondo read it"


def same_entry(both, key):
    a, b = (at(v, key.split(".")[:4]) or {} for v in both)
    return a and all(a.get(k) == b.get(k) for k in ("description", "file", "active", "hidden"))


def same_place(dump, left_out):
    """DUMP without what the test put around the machine, and with lists by value;
    and the names of the firmware's entries that were taken out.

    That is the backup's disk, which the layout says it leaves out, and the entries
    that the firmware makes for itself or has of a disk that isn't there."""
    st, efi, names, own = dump["storage"], dump["boot"].get("efi") or {}, {}, {}
    st["disks"] = [d for d in st["disks"] if d["name"] not in left_out]
    for k in ("mounts", "backup_sources"):
        st[k] = [m for m in st.get(k) or [] if m.get("device") not in left_out]
    if efi:
        names = {e["number"]: e["description"] for e in efi["entries"]}
        efi["entries"] = [e for e in efi["entries"] if e.get("file") and (e.get("partition") or {}).get("device")]
        own = {e["number"]: e["description"] for e in efi["entries"]}
        efi["boot_order"] = [own[n] for n in efi["boot_order"] if n in own]
        now = efi["boot_current"]
        efi["boot_current"] = own.get(now, OWN if now in names else now)
        for i, e in enumerate(efi["entries"]):
            e["number"], e["in_boot_order"] = i, efi["boot_order"].index(e["description"]) if e["description"] in efi["boot_order"] else None
    return dump, sorted(names[n] for n in names.keys() - own.keys())


def at(v, path):
    for k in path:
        try:
            v = v[int(k) if isinstance(v, list) else k]
        except (KeyError, IndexError, TypeError, ValueError):
            return None
    return v


def called(dump, key):
    """The names that a note can have for the disk and for the file system of KEY."""
    k = key.split(".")
    disk = at(dump, k[:3]) or {}
    x = (at(dump, k[:5]) if k[3:4] == ["partitions"] else disk) or {}
    dm = x.get("dm") or {}
    return {disk.get("name")}, {x.get("name"), dm.get("dm_name"), f"{dm.get('vg')}/{dm.get('lv')}"}


def noted(layout, code, dump, key):
    """The text of the note CODE that names what KEY is of, or None."""
    disks, systems = called(dump, key)
    for n in layout["mondo"]["notes"]:
        if n["code"] == code:
            m = re.search(r" GUIDs and names on (.*?), which are new| names a label of (.*?): if ", n["text"])
            if m and (disks if m[1] else systems) & set((m[1] or m[2]).split(", ")):
                return n["text"]
    return None


def three(l, d, s, path=""):
    """Each value that L, the layout, has: its PATH, and what D, the restored machine, and
    S, the source, have there.  A list's elements go together by their names.  What D has
    more of is told where it is a partition or a volume."""
    if isinstance(l, dict):
        for k, v in l.items():
            yield from three(v, *(x.get(k) if isinstance(x, dict) else None for x in (d, s)), f"{path}.{k}" if path else k)
    elif isinstance(l, list) and any(isinstance(x, dict) for x in l):
        key = next((k for k in ("name", "number", "version", "target", "path", "device", "file", "uuid", "spec")
                    if len({str(x.get(k)) for x in l if x.get(k) is not None}) == len(l)), None)
        d, s = (v if isinstance(v, list) else [] for v in (d, s))
        for i, x in enumerate(l):
            yield from three(x, *(next((y for j, y in enumerate(v) if isinstance(y, dict) and (y.get(key) == x[key] if key else i == j)), None)
                                  for v in (d, s)), f"{path}.{i}")
        if re.search(r"\.(partitions|dm_devices|volume_groups|logical_volumes|physical_volumes|swaps)$", path) and len(d) > len(l):
            yield path, f"{len(l)} of them", f"{len(d)} of them", len(s)
    elif l is not None:
        yield path, l, d, s


# Where the restored machine's value is the layout's and yet isn't the same.
STATES = {"needs_recovery", "orphan_present"}      # what a mounted ext4 says of itself
SAME = [
    (r"\.partitions\.\d+\.bootable$", lambda l, d: l is False and d is None),       # GPT has no such flag
    (r"\.content\.features$", lambda l, d: set(d) - STATES == set(l)),
    (r"\.content\.free_blocks$", lambda l, d: d > 0),                               # it is in use
    # The log has all options of a mount, the dump only those of any mount.  The rest of
    # them is compared in "mounts" of guest.sh's state.
    (r"^storage\.mounts\.\d+\.options$", lambda l, d: d and set(d.split(",")) <= set(l.split(","))),
    # LVM's own words on who wrote its metadata last, when, and by which device.
    (r"\.volume_groups\.\d+\.(creation_host|creation_time|physical_volumes\.\d+\.device_hint)$", lambda l, d: bool(d)),
]


def held(layout, dst, src, differ):
    """Where the restored machine isn't what the layout says: PATH -> both values.

    A value that is the source's in the layout, and that holttest1d/judge.py has seen on
    both machines and let pass, is right too: DIFFER are the keys that it didn't."""
    off = {}
    for path, l, d, s in three({k: v for k, v in layout.items() if k not in ("format", "schema", "mondo")}, dst, src):
        if l == d or path.startswith("boot.efi."):      # entries() has these
            continue
        try:
            if any(re.search(r, path) and same(l, d) for r, same in SAME):
                continue
        except TypeError:       # it isn't there, or of another kind
            pass
        if l != s or any(k == path or k.startswith((path + ".", path + " ")) for k in differ):
            off[path] = l, d
    # Where the layout has no size for a FAT's clusters, mkfs.fat goes by its own table.
    for i, disk in enumerate(layout["storage"]["disks"]):
        for j, p in enumerate(disk["partitions"]):
            path = f"storage.disks.{i}.partitions.{j}.content"
            l, d = p.get("content") or {}, at(dst, path.split(".")) or {}
            if l.get("type") == "vfat" and l.get("sectors_per_cluster") is None and d.get("fat_bits") == 32:
                mib = d["size_bytes"] / 2**20
                want = max(d["bytes_per_sector"], next((c for m, c in ((260, 512), (8192, 4096), (16384, 8192), (32768, 16384)) if mib <= m), 32768))
                if d["cluster_size"] != want:
                    off[path + ".cluster_size"] = f"mkfs.fat's own {want}", d["cluster_size"]
    return off


def entries(layout, dst):
    """What is wrong with the firmware's entries that `load` made: each of the layout's
    has to be there, active and in the boot order, and no other; and the system has to
    have started by one of them.  DST is as same_place leaves it."""
    want, efi = at(layout, ["boot", "efi", "entries"]) or [], dst["boot"].get("efi") or {}
    got, bad = list(efi.get("entries") or []), []
    show = lambda e: f"{e.get('description')} for {e.get('file')} on {(e.get('partition') or {}).get('device')}" + ("" if e.get("active") else ", inactive")
    for w in want:
        e = next((e for e in got if all(e.get(k) == w.get(k) for k in ("description", "file", "active"))
                  and all((e.get("partition") or {}).get(k) == v for k, v in (w.get("partition") or {}).items())), None)
        if not e:
            bad.append(f"no entry {show(w)}")
            continue
        got.remove(e)
        if e["in_boot_order"] is None or e.get("hidden"):
            bad.append(f"the entry {show(e)} isn't in the boot order, or is hidden")
    if want:
        bad += [f"an entry {show(e)}" for e in got]
        if efi.get("boot_current") not in {w["description"] for w in want}:
            bad.append(f"it started by {efi.get('boot_current')}")
    return bad


def dumps(d, testvm, out):
    layout = json.load(open(f"{d}/layout.json"))
    left_out = {n["text"].split(":")[0]: n["text"] for n in layout["mondo"]["notes"] if n["code"] == "disk_left_out"}
    both = []
    for w, whose in ("src", "the source"), ("dst", "the restored system"):
        dump, theirs = same_place(json.load(open(f"{d}/{w}-dump.json")), left_out if w == "src" else ())
        both.append(dump)
        if theirs:
            out.append((SETUP, "machine", len(theirs), f"entries of the virtual firmware's own, or of a disk that isn't there, on {whose}", "; ".join(theirs)))
        json.dump(dump, open(f"{d}/{w}-dump-compared.json", "w"))
    src, dst = both
    # With larger target disks (cell.sh's `fit`) it works out what may have grown.
    fit, larger = open(f"{d}/fit").read().strip() if os.path.exists(f"{d}/fit") else "", []
    if fit:
        sizes = [{x["name"]: x["size_bytes"] for x in v["storage"]["disks"] if x.get("partitions")} for v in both]
        by = {sizes[1].get(n, 0) - size for n, size in sizes[0].items()}
        larger = ["--fit", str(max(by)), *(["--fit-lv"] if "=fill-lv" in fit else [])]
        out.append((SETUP, "machine", len(by), f"the larger target disk, with {fit}: what grew by it is as holttest1d/judge.py works it out", f"{max(by)} bytes"))
    run = subprocess.run([sys.executable, "-I", f"{testvm}/holttest1d/judge.py", *larger, *(f"{d}/{w}-dump-compared.json" for w in ("src", "dst"))],
                         capture_output=True, text=True)
    open(f"{d}/dumps-judged.txt", "w").write(run.stdout + run.stderr)
    if not re.search(r"^\d+ differences, ", run.stdout, re.M):
        sys.exit(f"judge.py of the dumps failed: {run.stderr[-300:]}")
    if left_out:
        out.append(("known gap", "machine", len(left_out), "the disk for the backup [the page's note: " + "; ".join(left_out.values()) + "]", ""))

    # A list's elements are compared by their value, not by their place.
    found = {}      # what is shown -> the key, and what each side has there
    for line in run.stdout.splitlines():
        if line.startswith("DIFF "):
            key, _, values = line[5:].partition(": ")
            up = key.rpartition(".")[0]
            lists = [at(v, up.split(".")) for v in both]
            if key.rpartition(".")[2].isdigit() and all(isinstance(v, list) and all(isinstance(x, str) for x in v) for v in lists):
                for sign, x in [("-", x) for x in lists[0] if x not in lists[1]] + [("+", x) for x in lists[1] if x not in lists[0]]:
                    found[f"{up} {sign}{x}"] = up, sign + x
            else:
                found[f"{key}: {values[:120]}"] = key, None

    points, wrong, unjudged = layout["mondo"]["open"], set(), set()
    off, bad = held(layout, dst, src, {k for k, _ in found.values()}), entries(layout, dst)
    if off:
        out.append(("SILENT", "machine", len(off), "the restored machine isn't what the layout says",
                    "; ".join(f"{k}: {json.dumps(got)[:200]} and not {json.dumps(want)[:200]}" for k, (want, got) in off.items())))
    if bad:
        out.append(("SILENT", "machine", len(bad), "the firmware's entries aren't the layout's", "; ".join(bad)))
    efi_point = next((i for i, o in enumerate(points) if o["code"] == "efi_entry"), None)
    if bad and efi_point is not None:
        unjudged.add(efi_point)
    for i, o in enumerate(points):
        if any(k == p or k.startswith(p + ".") for p in (p[1:].replace("/", ".") for p in o["paths"]) for k in off):
            unjudged.add(i)
    by = collections.defaultdict(list)
    for show, (key, value) in found.items():
        if any(key == k or key.startswith(k + ".") for k in off):
            continue            # said already
        why, new = None, at(dst, key.split("."))
        for r, right, text, names in FIELDS:
            if value is None and re.search(r, key) and right(new):
                why = text, names
        if key.endswith(".links") and value:
            why = next((("its link", names) for k, signs, names in LINKS if f"/{k}/" in value and value[0] in signs), None)
        if key == "boot.loader.evidence" or key.startswith("boot.efi."):
            # What the firmware has for the restored system; entries() held it against
            # the layout.
            files = {e["file"] for e in at(layout, ["boot", "efi", "entries"]) or []}
            entry = re.match(r"boot\.efi\.(entries\.\d+|boot_order)\b", key)
            if key == "boot.loader.evidence":
                own = value == "-an ESP holds grubx64.efi" or value in {f"+firmware booted {x}" for x in files}
            else:
                own = key == "boot.efi.boot_current"
            if own and at(src, ["boot", "efi", "boot_current"]) == OWN:
                why = "the source had started by the firmware's own entry, as its image has no variables", SETUP
            elif re.search(r"\.entries\.\d+\.(device_path|load_option_hex|partition\.uuid)$", key) and same_entry(both, key):
                why = "the same entry, by the partition's new GUID", "note:not_recorded"
            elif key.endswith(".loader_device_partuuid") and at(src, key.split(".")) and any(
                    [at(v, [*key.split(".")]) for v in both] == [x.get("uuid"), y.get("uuid")]
                    for x, y in zip(*(v["storage"]["disks"][0]["partitions"] for v in both))):
                why = "the same partition that GRUB was started from, by its new GUID", "note:not_recorded"
            elif entry and not at(src, ["boot", "efi", "entries"]) and efi_point is not None:
                # Without a shim nothing makes one when the source starts.
                unjudged.add(efi_point)
                why = "the source had no entry of its system, as its image has no variables: the restored one can only be held against the layout", SETUP
            elif entry and efi_point is not None:
                why = f"open point efi_entry: {points[efi_point]['what']}", "point"
                wrong.add(efi_point)
        if not why:
            # A point excuses what the layout has, which is what was restored; and where
            # the layout says that it has nothing, that very field.
            path, has = "/" + key.replace(".", "/"), at(layout, key.split(".")) is not None
            i = next((i for i, o in enumerate(points) for p in o["paths"] if path == p or has and path.startswith(p + "/")), None)
            if i is not None:
                wrong.add(i)
                why = f"open point {points[i]['code']}: {points[i]['what']}", "point"
        text = None
        if why and why[1].startswith("note:"):
            text = noted(layout, why[1][5:], src, key if not key.startswith("boot.efi.") else "storage.disks.0")
        if not why or why[1].startswith("note:") and not text:
            by["SILENT", "neither an open point nor a note names it"].append(show)
        elif why[1] == "point":
            by["guessed wrong", why[0]].append(show)
        elif why[1] == SETUP:
            by[SETUP, why[0]].append(show)
        else:
            names = "the page's note: " + text if text else why[1]
            by["known gap", f"{why[0]} [{names}]"].append(show)
    for (word, why), some in by.items():
        out.append((word, "machine", len(some), why, "; ".join(some[:8]) + (" ..." if len(some) > 8 else "")))
    # Those that are about no value.
    for o in points:
        if o["code"] == "may_not_fit":
            out.append(("guessed right" if fit else "guessed wrong", "machine", 1, f"open point may_not_fit: {o['what']}", "a larger disk was taken" if fit else "they fitted"))
        elif not o["paths"] and o["code"] != "system_unproven":
            # Such as part_saved: each of the cells is a backup of the whole system.
            out.append(("COMPARE", "machine", 1, f"open point {o['code']}, which isn't so here: {o['what']}", ""))
    for i, o in enumerate(points):
        if i not in wrong | unjudged and o["paths"]:
            out.append(("guessed right", "machine", len(o["paths"]), f"open point {o['code']}: {o['what']}", ""))


# ---- What the programs themselves said.

# What `unpack` can say in its report: the words, whether it is right of this path, and
# the document that names it.  All else that it says is COMPARE.
SAYS = [
    (r"part of a name with a newline in it, which Mondo can't back up", lambda f, p, m: f.half(p), OPTIONS),
    (r"it is listed, and isn't in the set: gone or unreadable at the time", lambda f, p, m: f.half(p) or f.gone(p), OPTIONS),
    # (Of a mounted snap's file the source's record has nothing: a snap is one file there.)
    (r"a hard link: \d+ of its (\d+) names are together in the backup, the others are separate files or weren't backed up",
     lambda f, p, m: len(f.a.get(p, {}).get("links") or ()) == int(m[1]) or p not in f.a and any(p.startswith(x + "/") for x in f.snaps), f"{UNPACK}, Hard links"),
    (r"a star set doesn't say how many names a file had: .*", lambda f, p, m: f.star, f"{UNPACK}, Hard links"),
    (r"it had holes on the source, so its blocks of zeros are holes|it took less room on the source than a full file of its length, .*",
     lambda f, p, m: f.a.get(p, {}).get("hole_blocks"), f"{UNPACK}, Holes"),
    (r"it has a swap signature, so it was written without holes", lambda f, p, m: p in f.swaps, f"{UNPACK}, Holes"),
    (r"a device that was gone when Mondo came to it", lambda f, p, m: p.startswith("dev/") and p not in f.b, f"{UNPACK}, Results"),
    (r"the set is whole; the \d+ bytes after its end aren't part of it and weren't used .*", lambda f, p, m: f.star, f"{UNPACK}, Sets that star wrote twice"),
    (r"the backup has no checksum for .*: damage there can't be seen", lambda f, p, m: True, f"{UNPACK}, Damage"),
]


def unpacked(d, f, layout, out):
    """Every item of `unpack`'s report, and whether the records are of the whole backup."""
    text = open(f"{d}/restore/unpack.out", encoding="utf-8", errors="surrogateescape").read()
    head = re.match(r"Mondo backup: \d+ medi\w+, (\d+) file sets?, (\d+) big files?, ", text)
    done = re.search(r"^Restored: (\d+) sets?, \d+ files?, ", text, re.M)
    lists = len(glob.glob(f"{glob.escape(d)}/medium/archives/filelist.*[0-9]"))
    if not head or not done or head[1] != done[1] or int(head[1]) != lists or int(head[2]) != len(f.big):
        out.append((HARNESS, "unpack", 1, "its report isn't whole, or isn't of the backup whose records are here",
                    f"{lists} file lists, {len(f.big)} big files; {text[:120]!r}"))
    by, name, count = collections.defaultdict(list), None, {}
    names = {shown(p): p for p in f.a.keys() | f.b.keys()}
    for line in text.splitlines():
        title = re.match(r"(Not as in the backup|Notes) \((\d+)\):$", line)
        if title:
            name, count[title[1]] = title[1], int(title[2])
        elif not line.startswith("  "):
            name = None
        elif name:
            count[name] -= 1
            m = re.match(r"  (?:/(?P<path>.*?): )?(?P<text>[a-z].*?)(?: \(set \d+\))?$", line)
            path = names.get(m["path"] or "", m["path"] or "") if m else ""
            why = next((names_ for words, right, names_ in SAYS for w in [m and re.fullmatch(words, m["text"])] if w and right(f, path, w)), None)
            words = re.sub(r"\d+", "N", m["text"]) if m else line.strip()
            by["named" if why else "COMPARE", name, words, why].append(m["path"] if m and m["path"] else line.strip())
    for (word, name, words, why), some in by.items():
        out.append((word, "unpack", len(some), f"{name}: {words[:200]} [{why or 'nothing names it, or not for this'}]", ", ".join(some[:4])[:300]))
    if any(count.values()):
        out.append(("COMPARE", "unpack", 1, "its report doesn't list all that it counts", str(count)))
    # What it asks to look at are the points of the layout, which dumps() judges.
    look = re.search(r"^Check these now:\n(.*?)^\S", text + "\n.", re.M | re.S)
    items = [" ".join(x.split()) for x in re.split(r"\n {6}if wrong:.*?(?=\n  \S|\Z)", (look[1] if look else "").rstrip("\n"), flags=re.S)]
    points = {" ".join(o["what"].split()) for o in layout["mondo"]["open"]}
    other = [x for x in items if x and x not in points]
    if other:
        out.append(("COMPARE", "unpack", len(other), "Check these now: no open point of the layout", "; ".join(other)[:300]))
    if any(items):
        out.append(("named", "unpack", sum(x in points for x in items), "Check these now: open points of the layout, judged as such", ""))
    end = text.rstrip().rpartition("\n")[2]
    if end != ("Finished, but the restore is incomplete: not everything is as in the backup, see above." if "Not as in the backup" in count else "Everything in the backup was restored."):
        out.append(("COMPARE", "unpack", 1, "its last line doesn't go with its report", end[:200]))


def shown(p):
    """P as bko-mondo shows a name (entry.rs, show)."""
    out = []
    for c in p:
        if c == "\\":
            out.append("\\\\")
        elif 0xdc80 <= ord(c) <= 0xdcff or unicodedata.category(c) == "Cc" or UNSEEN.match(c):
            out += [f"\\{b:03o}" for b in c.encode("utf-8", "surrogateescape")]
        else:
            out.append(c)
    return "".join(out)


def sections(path):
    out, name = {}, None
    for line in open(path, errors="replace").read().splitlines():
        if line.startswith("== "):
            name = line[3:]
            out[name] = []
        elif name:
            out[name].append(line)
    return out


STATE = "system", "mounts", "swaps", "selinux", "fstab", "firmware", "packages", "note"


def state(d, earlier, out):
    """What is worse on the restored system, and what is better: a unit that had
    failed before and hasn't now.  None if a side's record isn't whole."""
    both, bad = [], []
    for w in "src", "dst":
        x = sections(f"{d}/{w}-state.txt")
        # Each section says something, "nothing" if there is nothing, and "end" is last.
        # The guest.sh of the cells of 2026-12-23 left "swaps" and "packages" empty if there
        # was nothing, and ended with the line of `df`.
        end = list(x) == [*STATE, "end"] or earlier and list(x) == list(STATE) and re.fullmatch(r"/ +\d+", x["note"][-1] if x["note"] else "")
        may = ("swaps", "packages") if earlier and "end" not in x else ()
        bad += [] if end else [f"{w}-state.txt is cut, or no record: it has {', '.join(x) or 'nothing'}"]
        bad += [f"{w}-state.txt: {k} is empty" for k in STATE if not any(y.strip() for y in x.get(k, ())) and k not in may]
        both.append(x)
    a, b = both
    if not bad and (not a["packages"] or not a["swaps"]):
        out.append((SETUP, "the running system", 1, "an earlier guest.sh's section that is empty on the source: nothing was found", ""))
    if bad:
        out.append((HARNESS, "the running system", len(bad), "no whole record of its state", "; ".join(bad)))
        return None
    worse = [f"{k}: {x}" for k in STATE if k not in ("system", "note") and a[k] != b[k]
             for x in [*("- " + x for x in a[k] if x not in b[k]), *("+ " + x for x in b[k] if x not in a[k])] or ["another order"]]
    # The first line is systemctl's word for the whole.
    new = [x for x in b["system"] if x not in a["system"] and x != "running"]
    return [f"system: + {x}" for x in new] + worse, [x for x in a["system"] if x not in b["system"] and x not in ("running", "degraded")]


def said(d, f, guest, earlier, out):
    # The layout against the source's dump: judge_these of bko-mondo's tests, for this
    # guest and no other.
    text = open(f"{d}/guesses.txt", errors="replace").read()
    rows = [x for x in (line.split("\t") for line in text.splitlines()) if len(x) == 8 and x[0].isdigit()]
    lines = re.search(r"^\s*left: \[(.*)\]$", text, re.M)
    if [x[1] for x in rows] != [guest]:
        out.append((HARNESS, "layout", 1, "judge_these of bko-mondo's tests has not judged this guest, or not it alone",
                    f"{[x[1] for x in rows]}; " + " ".join(text.split())[-200:]))
    elif not re.search(r"^test result: ok\. 1 passed; 0 failed;", text, re.M) or rows[0][3] != "made":
        lines = re.findall(r'"((?:[^"\\]|\\.)*)"', lines[1]) if lines else ["it failed: " + " ".join(text.split())[-300:]]
        out.append(("SILENT", "layout", len(lines), "judge_these of bko-mondo's tests: no reason in judge.rs", "; ".join(lines)))
    # `check` reads the whole backup.  In a set there is what was there when Mondo
    # came to it.
    check = json.load(open(f"{d}/restore/check-media.out"))
    steps = {x[0]: x[1] for x in (line.split("\t") for line in open(f"{d}/restore/steps.tsv"))}
    if check["exit"] not in (0, 4) or check["dry_run"] or check["stopped"] or steps.get("check-media") != str(check["exit"]) \
            or not check["counts"]["sets"] == check["media"]["sets"] == len({n for v in f.sets.values() for n in v}):
        out.append((HARNESS, "check", 1, "it didn't read the whole backup", f"exit {check['exit']}, {json.dumps(check['counts'])}"))
    items, bad = check["incomplete"], []
    for i in items["items"]:
        p = i["path"].lstrip("/")
        if i["code"] == "newline_name" and f.half(p) or i["code"] == "not_in_set" and (f.half(p) or f.gone(p)):
            out.append(("named", "check", 1, f"{i['code']} [{OPTIONS}]", f"{i['path']}: {i['text'][:200]}"))
        else:
            bad.append(i)
    if bad or items["unlisted"]:
        out.append(("COMPARE", "check", len(bad) + items["unlisted"], "the backup is damaged", json.dumps(bad[:3])))
    found = state(d, earlier, out)
    if found and found[0]:
        out.append(("COMPARE", "the running system", len(found[0]), "units, mounts, swap, SELinux, firmware, packages", " | ".join(found[0][:10])))
    elif found:
        out.append(("same", "the running system", 1, "no unit failed that hadn't before; mounts, swap, SELinux, firmware, packages",
                    f"failed on the source only: {'; '.join(found[1])}" if found[1] else ""))


def judged(d, testvm, guest, earlier, f):
    """All that is said of the cell, the worst first: rows of the class, what it is about,
    how many, why, and some of them."""
    out = []
    f.earlier = earlier
    # The cells of before 2026-12-24 can be without the list.
    if not f.changed - {""} and (not earlier or os.path.exists(f"{d}/src-changed")):
        out.append((HARNESS, "files", 1, "no list of what changed on the source since the backup began", ""))
    # What was written since then goes by backup-start, which comes right after the dump.
    dumped = json.load(open(f"{d}/src-dump.json"))["generated"]
    if not 0 <= f.start / 10**9 - datetime.datetime.fromisoformat(dumped).timestamp() <= 900:
        out.append((HARNESS, "files", 1, "backup-start isn't when this backup began", f"{f.start // 10**9}; the source was dumped at {dumped}"))
    said(d, f, guest, earlier, out)
    unpacked(d, f, json.load(open(f"{d}/layout.json")), out)
    dumps(d, testvm, out)
    files(d, f, out)
    order = [HARNESS, "SILENT", "COMPARE", "guessed wrong", "guessed right", "known gap", READ, "named", SETUP, "same"]
    return sorted(out, key=lambda r: order.index(r[0]))


def cell(d, testvm, guest, earlier=""):
    out = judged(d, testvm, guest, earlier == "earlier", Files(d, testvm))
    for word, what, n, why, show in out:
        print("\t".join(x.replace("\t", " ").replace("\n", " ") for x in (word, what, str(n), why, show)).encode("utf-8", "backslashreplace").decode())
    return {HARNESS: 5, "SILENT": 3, "COMPARE": 4}.get(out[0][0], 0)


def result(d, guest, word, stage, error, host, options, code):
    def table(path, rows):
        try:
            return [line.rstrip("\n").split("\t") for line in open(f"{d}/{path}")][:rows]
        except OSError:
            return []
    r = {"guest": guest, "result": word, "stage": stage, "error": error or None, "host": host, "mondoarchive": options}
    # The tree that was tested, and the scripts that did it.
    here, tree = os.path.dirname(os.path.abspath(__file__)), f"{code}/TREE"
    r["code"] = open(tree).read().strip() if os.path.exists(tree) else None
    r["scripts"] = hashlib.sha256(b"".join(open(p, "rb").read() for p in sorted(glob.glob(f"{glob.escape(here)}/*.*")))).hexdigest()
    r["seconds"] = {n: int(s) for n, s in table("took.tsv", 99)}
    r["steps"] = {n: {"exit": int(c), "seconds": int(s)} for n, c, s in table("restore/steps.tsv", 99)}
    r["mib"] = {n: int(m) for n, m in table("mib", 9)}
    for name, path in ("df_source", "src-df"), ("df_unpacked", "restore/df-unpack"):
        r[name] = {t: dict(zip(("size", "used", "avail", "inodes", "inodes_used"), map(int, v))) for t, *v in
                   (x[0].split() for x in table(path, 99)) if v and v[0].isdigit()}
    if os.path.exists(f"{d}/src-meta.json.gz") and os.path.isdir(f"{d}/medium/archives"):
        r["hard_links"] = split_links(d)
    r["ram_mib"] = int((table("ram-mib", 1) or [["0"]])[0][0])
    r["differences"] = [{"class": x[0], "what": x[1], "count": int(x[2]), "why": x[3]} for x in table("comparison.txt", 999) if len(x) == 5]
    # As bko-mondo's tests count: rows of judge_these's first table.
    rows = [x for x in table("guesses.txt", 9999) if len(x) == 8 and x[1] == guest]
    if rows:
        r["guesses"] = {"result": rows[0][3], "right": rows[0][4], "wrong": rows[0][5], "gaps": rows[0][6]}
    with open(f"{d}/result.json", "w") as f:
        json.dump(r, f, indent=1)
        f.write("\n")
    return 0


if __name__ == "__main__":
    if len(sys.argv) < 3 or sys.argv[1] not in ("cell", "sets", "result"):
        sys.exit(__doc__)
    sys.exit(globals()[sys.argv[1]](*sys.argv[2:]))
