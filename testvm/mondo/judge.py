#!/usr/bin/env python3
"""Sorts what differs after a restore from a Mondo backup into the classes of
docs/design/mondo-testing.md ("Judging a guess", "What counts as proven").

  judge.py cell DIR TESTVM GUEST [earlier]    DIR is what cell.sh leaves; `earlier` if
                                       its guest.sh had no word for "nothing" yet
  judge.py sets DIR TESTVM             the numbers of the sets that `cell` wants to look
                                       into and that DIR/medium hasn't
  judge.py layouts OLD NEW             whether two layouts of one backup restore the same:
                                       the first line begins with "the same", or 1 at the end
  judge.py result DIR GUEST RESULT STAGE ERROR HOST OPTIONS CODE   writes DIR/result.json

It finds no difference itself, but in btrfs's subvolumes (below).  Of the machine they
are the DIFF lines of testvm/holttest1d/judge.py, of the files those of compare/fsmeta.py,
and both are run as they are.  Each difference must be named by a document or by an open
point or a note of the accepted layout; the reason is printed with it.  One
that isn't is SILENT if it is of the machine, COMPARE if it is of the files.
What only the test brought about is no fault and no known gap: "test set-up".  And
where Mondo's own record shows that it read just what was restored, though the source
has something else, that is "as Mondo read it", each with what every side has.

An open point excuses only what the layout has otherwise than the source.  What was
restored is held against the layout itself: wherever that has a value, the restored
machine must have the same.

A btrfs has more than its mounts show: subvolumes that nothing mounts, one that is the
default, some that can't be written, and files in them.  volumes.py reads them all from
the disks, of the source and of what was restored, and here they go by their paths from the
top of the file system.  Their files count as any others, and have names such as
btrfs:/@old/file, for the btrfs that is mounted at / and its subvolume @old.  What lies
below a mount point, in the file system above it, is held against the source too: that is
where a file goes that was unpacked before its file system was mounted.

On the ESP the boot stage writes the source's own loaders anew, so that they have another
date.  Which these are, and which other bytes one can get, is holttest1d/judge.py's to say
(esp_stage, loader_holds); one that is missing, or that the source hadn't, counts.  Of the
grub.cfg beside them the other bytes are worked out here: `stub`.  Whose directory it is,
of several systems on one ESP, is worked out here too: `home` and `ours`.

GRUB's grubenv has to come back byte for byte: bko-holt's boot stage has no reason to
write it.  The block that GRUB 2.14 keeps in a btrfs beside it, where no file is, is held
against the layout, and against the source.

Records that aren't there, are cut or are of another
guest prove nothing: HARNESS.  judge-test.py plants each kind of fault.

`cell` ends with 0, with 3 for SILENT, with 4 for COMPARE and with 5 for HARNESS.
"""
import bz2
import collections
import datetime
import functools
import glob
import gzip
import hashlib
import importlib.util
import itertools
import json
import lzma
import os
import re
import struct
import subprocess
import sys
import unicodedata
import zlib

# What bko-mondo shows by its bytes, as nobody sees it (entry.rs, unseen).
UNSEEN = re.compile("[\u00ad\u034f\u061c\u115f\u1160\u17b4\u17b5\u180b-\u180f\u200b-\u200f\u2028-\u202e\u2060-\u206f\u3164\ufe00-\ufe0f\ufeff\uffa0\ufff0-\ufffb\U000e0000-\U000e0fff]")
GRUBENV = "boot/grub/grubenv", "boot/grub2/grubenv"
BLKID = "dev/.blkid.tab"
UNPACK, LAYOUT, OPTIONS = "mondo-unpack.md", "mondo-layout.md", "mondo-options.md, What can't come back"
# The entries of the kernel's file systems that mondo-unpack.md names there, and no others.
KERNEL, RPC = "What the kernel shows in a mount", "var/lib/nfs/rpc_pipefs"
RPC_HAS = {**dict.fromkeys(("cache", "gssd", "gssd/clntXX", "lockd", "mount", "nfs", "nfsd", "nfsd4_cb", "portmap", "statd"), "dir"),
           "gssd/clntXX/gssd": "fifo", "gssd/clntXX/info": "file"}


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


def by_hand(d, dump):
    """Mount point -> the subvolume there, for what cell.sh mounted by hand on the source."""
    here = [x.strip() for x in open(f"{d}/by-hand")] if os.path.exists(f"{d}/by-hand") else []
    return {m["target"]: (m.get("root") or "").strip("/") for m in dump["storage"]["mounts"] if m["target"] in here}


class Files:
    """The two records, what Mondo listed, and when it began."""

    TOPS = "proc", "sys", "dev", "run", "tmp", "mnt/work"       # each has to come back

    def __init__(self, d, testvm):
        self.fsmeta = module(f"{testvm}/compare/fsmeta.py")
        self.holt = module(f"{testvm}/holttest1d/judge.py")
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
        # The subvolumes that the log lists, whether anything mounts them or not: Mindi 3.3 writes
        # the whole `btrfs subvolume list -a /` there.  Their files aren't in the backup by that.
        self.log_lists = {os.fsdecode(x) for x in re.findall(rb"^ID \d+ gen \d+ top level \d+ path (?:<FS_TREE>/)?(.+)$", log, re.M)}
        # What star itself says that it can't store.
        self.sockets = {os.fsdecode(x) for x in re.findall(rb"^star: '/(.+)' unsupported file type 'socket'\. Not dumped\.$", log, re.M)}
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
        layout = self.read_layout()
        note = " ".join(n["text"] for n in layout["mondo"]["notes"] if n["code"] == "left_out")
        line = re.search(rb"Excluding paths = '(.*)'", log)
        self.left_out = [e[1:] for e in (line[1].decode() if line else "").split("|") if e.startswith("/") and note and (
            e in unnamed or re.search(re.escape(e) + r"(?![\w/.-])", note))]
        dump = json.load(open(f"{d}/src-dump.json"))
        self.types = {m["target"].strip("/"): m["fstype"] for m in dump["storage"]["mounts"]}
        # The queue of the cleaner of each NILFS2 that was mounted: its name has the device's number.
        numbers = [m.get("devno") or "" for m in dump["storage"]["mounts"] if m["fstype"] == "nilfs2"]
        self.queues = {f"dev/mqueue/nilfs-cleanerq-{int(x) << 8 | int(y)}" for n in numbers for x, _, y in [n.partition(":")] if x and y and int(y) < 256}
        self.swaps = {x["file"].lstrip("/") for x in dump["storage"].get("swaps") or [] if x.get("type") == "file"}
        # Where something was mounted during the backup that isn't in it: by Mondo's log,
        # which has the table of the mounts.  The backup has such a directory as it was
        # with that on it.
        table, self.kernels = {}, {}
        for what, at_, type_ in re.findall(rb"^(\S+) on /(\S*) type (\S+) \(", log, re.M):
            table[at_.decode()], self.kernels[at_.decode()] = what.decode(), type_.decode()
        self.mounted = [t for t in self.TOPS if t in table]
        # Place -> what else that table says of each btrfs there.
        self.btrfs_options = collections.defaultdict(set)
        for at_, said in re.findall(rb"^\S+ on (/\S*) type btrfs \(([^)\n]*)\)", log, re.M):
            self.btrfs_options[os.fsdecode(at_)].add(os.fsdecode(said))
        self.disks = [t for t in self.mounted if table[t].startswith("/dev/")]
        # Whether the disk for the backup, which was at /mnt/work, has a label on its top
        # directory: `rescuer.sh media` says so.  The cells of before 2026-12-24, 6:00,
        # don't have that, and None is all that is known.
        self.disk_label = None
        if os.path.exists(f"{d}/media"):
            top = re.search(r"^xattrs of the top of the disk for the backup:(.*)$", open(f"{d}/media", errors="replace").read(), re.M)
            self.disk_label = "security.selinux" in top[1].split() if top else None
        # What volumes.py saw of either side.  The cells of stage 2 are without.
        self.volumes = [json.load(gzip.open(f"{d}/{w}-volumes.json.gz")) if os.path.exists(f"{d}/{w}-volumes.json.gz") else None for w in ("src", "dst")]
        # What the kernel that restored it does with the files that aren't packed any more
        # (repack.py), and which kernel that was.  STRICT: only that, or btrfs's mark, will do.
        self.repack = module(f"{testvm}/mondo/repack.py")
        self.proof = json.load(gzip.open(f"{d}/repack.json.gz")) if os.path.exists(f"{d}/repack.json.gz") else None
        self.strict = self.proof is not None
        self.by_hand = by_hand(d, dump)
        self.lost = collections.Counter()

    @functools.cached_property
    def esp(self):
        """The rules for the ESP: which loaders bko-holt writes there goes by the source's."""
        return self.holt.esp_stage(self.a)

    @functools.cached_property
    def copies(self):
        """What the restored system's packages have for the boot stage to copy."""
        return self.holt.boot_copies(self.b)

    @functools.cached_property
    def stub(self):
        """The SHA-256 of the grub.cfg that grub-install writes on the ESP of the restored system,
        beside a signed GRUB: where GRUB's own directory is.  The source's can have named another
        one: elementary OS's installer has it on the ESP (docs/design/elementary.md).  None with
        RAID or LUKS anywhere below, for which it writes more than is made here: then only the
        old bytes are right."""
        st = json.load(open(f"{self.d}/dst-dump.json"))["storage"]
        m = {m["target"]: m for m in st["mounts"]}
        m, below = (m["/boot"], "/grub") if "/boot" in m else (m["/"], "/boot/grub")
        on = {x["name"]: x for _, x in places(st)}

        def plain(name):
            """Whether NAME is a disk or a partition, or a volume of LVM's with only those below."""
            x = on.get(name)
            return bool(x) and (x.get("kind") != "dm" or (x.get("dm") or {}).get("target") == "lvm" and bool(x.get("slaves")) and all(map(plain, x["slaves"])))

        uuid = (on[m["device"]].get("content") or {}).get("uuid") if plain(m.get("device")) else None
        hint = next((f"lvmid/{vg['id']}/{lv['id']} " for vg in (st.get("lvm") or {}).get("volume_groups") or [] for lv in vg["logical_volumes"]
                     if lv.get("active_device") == m.get("device")), "")
        text = f"search.fs_uuid {uuid} root {hint}\nset prefix=($root)'{(m.get('root') or '').rstrip('/')}{below}'\nconfigfile $prefix/grub.cfg\n"
        return hashlib.sha256(text.encode()).hexdigest() if uuid else None

    @functools.cached_property
    def home(self):
        """The directory on the ESP that this system starts from, in lower case: the one that the
        layout's own entry for the firmware names.  None if it has no entry, or several."""
        layout = json.load(open(f"{self.d}/layout.json"))
        entries = at(layout, ["boot", "efi", "entries"]) or []
        found = {f"{m['target']}{os.path.dirname(e['file'].replace(chr(92), '/'))}".strip("/").lower()
                 for e in entries for m in layout["storage"]["mounts"] if m.get("device") and m["device"] == (e.get("partition") or {}).get("device")}
        return found.pop() if len(found) == 1 else None

    def at_home(self, name):
        """The contents that the files in `home` had on the source, of those whose names end so."""
        return {v["sha256"] for q, v in self.a.items() if v.get("sha256") and os.path.dirname(q).lower() == self.home and q.lower().endswith(name)}

    def ours(self, p):
        """Whether the loader P in EFI/BOOT was this system's on the source: it had the bytes of
        its packages, by loader_holds, or those of a loader in `home`, which can be older."""
        sha = self.a.get(p, {}).get("sha256")
        return bool(sha) and (self.holt.loader_holds(p, self.a, self.a, self.holt.boot_copies(self.a)[1]) or sha in self.at_home(".efi"))

    def fallback(self, p):
        """Whether P, the grub.cfg in EFI/BOOT, was this system's on the source: it had the bytes of
        the one in `home`, and there are loaders beside it, each `ours` and now the packages'.
        Systems of one distribution have the same signed loaders, so that these alone don't say."""
        up = os.path.dirname(p)
        found = {q for side in (self.a, self.b) for q in side if os.path.dirname(q) == up and q.lower().endswith(".efi")}
        return self.a[p].get("sha256") in self.at_home("/grub.cfg") and bool(found) and all(
            self.ours(q) and self.holt.loader_holds(q, self.a, self.b, self.copies[1]) for q in found)

    def loader(self, kind, p):
        """Whether the boot stage writes the file P on the ESP, and P, there on both sides, has
        its old bytes or those that it can get: a loader by holttest1d/judge.py, grub.cfg by
        `stub`.  Other bytes than the old ones are right only in `home`, and in EFI/BOOT if what
        was there was this system's.  Of KIND, a date or the contents, nothing else is a reason."""
        a, b = self.a.get(p, {}), self.b.get(p, {})
        if not a.get("type") == b.get("type") == "file" or not any(kind in kinds and re.search(pattern, p) for pattern, kinds, _ in self.esp):
            return False
        same = a.get("sha256") and a["sha256"] == b.get("sha256")
        if same or not b.get("sha256"):
            return bool(same)
        up = os.path.dirname(p).lower()
        shared = up.endswith("/efi/boot")
        if not shared and up != self.home:
            return False
        if p.endswith("/grub.cfg"):
            return b["sha256"] == self.stub and (not shared or self.fallback(p))
        # (Not boot_stage_holds: it lets any bytes pass of what is neither .efi nor .csv.)
        return bool(re.search(r"(?i)\.(efi|csv)$", p) and self.whole(p) and self.holt.loader_holds(p, self.a, self.b, self.copies[1]) and (not shared or self.ours(p)))

    def read_layout(self):
        layout = json.load(open(f"{self.d}/layout.json"))
        self.trees, self.points = layout["storage"].get("btrfs") or [], layout["mondo"]["open"]
        return layout

    def unshown(self):
        """Adds to the records the files that no mount of fstab shows.  Those of a lost
        subvolume of the source aren't there; `lost` has their number.  But of one that was
        mounted by hand Mondo saw them there, and so they belong in that directory."""
        self.lost, self.sets, self.big = collections.Counter(), dict(self.sets), set(self.big)
        if not all(self.volumes):
            return
        src, dst = self.volumes
        for rec, side in (self.a, src), (self.b, dst):
            for at_, fs in side["btrfs"].items():
                kept = dst["btrfs"].get(at_, {"subvolumes": {}})["subvolumes"]
                names = {}
                for p in fs["files"]:
                    of = max((x for x in fs["subvolumes"] if p == x or p.startswith(x + "/")), key=len, default="")
                    place = next((x for x, sub in self.by_hand.items() if sub == of), None)
                    seen, own = place and place.lstrip("/") + p[len(of):], f"btrfs:{at_.rstrip('/')}/{p}"
                    if not of or of in kept:
                        names[p] = own
                        if seen in self.sets:
                            self.sets[own] = self.sets[seen]
                        if seen in self.big:
                            self.big.add(own)
                    elif seen:
                        names[p] = seen
                    else:
                        self.lost[at_, of] += 1
                for p, name in names.items():
                    e = fs["files"][p]
                    rec[name] = {**e, "links": sorted(names[x] for x in e["links"])} if "links" in e else e

    def above(self, p):
        """The directory that P is in, as the records call it."""
        up = os.path.dirname(p)
        return up + "/." if p.startswith("btrfs:") and up not in self.a and up + "/." in self.a else up or "."

    def at_top(self, p):
        """The number of the btrfs in whose top level P is, where no mount shows it and
        which is no subvolume, or None."""
        if not p.startswith("btrfs:") or not all(self.volumes):
            return None
        for at_, fs in self.volumes[0]["btrfs"].items():
            top = f"btrfs:{at_.rstrip('/')}/"
            if p.startswith(top) and p[len(top):] in fs["files"] and not any(p[len(top):] == x or p[len(top):].startswith(x + "/") for x in fs["subvolumes"]):
                return next((i for i, x in enumerate(self.trees) if x.get("uuid") == fs["uuid"]), None)
        return None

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

    def refused(self, p):
        """Whether P is a socket that star said it can't store, and that didn't come back."""
        return p in self.sockets and self.a.get(p, {}).get("type") == "socket" and p not in self.b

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
        a = self.a[p]
        return a["type"] == "file" and a["size"] and self.a.get(self.above(p), {}).get("mtime", 0) >= self.start and any(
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

    def star_holes(self, p):
        """The length of the file P, the bytes of its holes and its SHA-256, by the map and the
        data that its star set has of it; or None."""
        archive = self.archive(p)
        if not archive or ".star" not in os.path.basename(archive):
            return None
        packed = open(archive, "rb").read()
        opener = {b"BZh": bz2, b"\x1f\x8b\x08": gzip, b"\xfd7z": lzma}.get(packed[:3])
        try:
            tar = opener.decompress(packed) if opener else packed
            at_, long = 0, None
            while any(head := tar[at_:at_ + 512]):
                size, at_ = int(head[124:136].rstrip(b" \0"), 8), at_ + 512
                name = (long or head[:100].split(b"\0")[0]).lstrip(b"/")
                if head[156:157] == b"x":
                    path = re.search(rb"^\d+ path=(.*)$", tar[at_:at_ + size], re.M)
                    long = path and path[1]
                else:
                    long = None
                    if head[156:157] == b"S" and name == os.fsencode(p):
                        # Pairs of offset and length, up to the first that is empty.
                        pairs = [tar[at_ + i:at_ + i + 24] for i in range(0, 504, 24)]
                        used = [(int(x[:12].rstrip(b" "), 8), int(x[12:].rstrip(b" "), 8)) for x in itertools.takewhile(any, pairs)]
                        length, data = int(head[452:464].rstrip(b" \0"), 8), at_ + 512
                        if len(used) == len(pairs) or length > 1 << 30:
                            return None
                        whole = bytearray(length)
                        for offset, n in used:
                            whole[offset:offset + n] = tar[data:data + n]
                            data += n
                        return length, length - sum(n for _, n in used), hashlib.sha256(whole).hexdigest()
                at_ += -(-size // 512) * 512
        except (OSError, ValueError, EOFError, lzma.LZMAError):
            pass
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
        if kind == "selinux" and a["type"] == "dir" and (p in self.mounted or p == RPC and self.kernels.get(RPC) == "rpc_pipefs" and
                                                         self.label(p, self.b) == "system_u:object_r:rpc_pipefs_t:s0"):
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
        if kind == "holes gained" and self.star and a["size"] == b["size"] and not a["hole_blocks"] and a["blocks"] * 512 >= a["size"]:
            # Room that was set aside and not written yet, as journald does.  The kernel tells
            # star that there is a hole, and fsmeta.py that there is none.
            # The contents must be the set's: the source may have written to the file since.
            length, holes, digest = self.star_holes(p) or (None, None, None)
            if length == b["size"] and holes and holes == b["hole_blocks"] * self.fsmeta.HOLE_BLOCK and digest == b["sha256"]:
                return "room set aside on the source and not written yet, which star saves as a hole", \
                    f"source {a['hole_blocks']} blocks of holes; archive {holes // self.fsmeta.HOLE_BLOCK}; restored {b['hole_blocks']}"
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

    def shows(self, p):
        """Whether P was restored as Mondo read it in a mounted file system of the kernel's
        own that mondo-unpack.md names: just those entries, and only if Mondo's log has that
        mount and its list the entry."""
        b = self.b[p]
        if p not in self.sets:
            return False
        if p in self.queues:
            return self.kernels.get("dev/mqueue") == "mqueue" and b["type"] == "file" and b["size"] == 80
        name = p[len(RPC) + 1:]
        return p.startswith(RPC + "/") and self.kernels.get(RPC) == "rpc_pipefs" and b["type"] == RPC_HAS.get(name) and not b.get("size")

    def node(self, kind, p):
        """Whether P is one of four entries of /dev that a maker's image has a stand-in for,
        below devtmpfs, and was restored as the running system had it."""
        a, b = self.a[p], self.b[p]
        if kind == "type":
            return p == "dev/null" and (a["type"], a.get("size")) == ("file", 0) and (b["type"], b.get("rdev")) == ("chardev", [1, 3])
        n = {"dev/stdin": 0, "dev/stdout": 1, "dev/stderr": 2}.get(p)
        return kind == "symlink target" and n is not None and (a["target"], b["target"]) == (f"fd/{n}", f"/proc/self/fd/{n}")

    def member(self, p):
        """The bytes of the file P in its set, if that has just the one, stored as it is; or None."""
        archive = self.archive(p)
        for inside in ("/" + p, p) if archive else ():
            name = re.sub(r"([\\*?\[\]])", r"\\\1", inside)
            rows = subprocess.run(["bsdtar", "-tvf", archive, name], capture_output=True, text=True, errors="replace").stdout.splitlines()
            if rows:
                got = subprocess.run(["bsdtar", "-xOf", archive, name], capture_output=True)
                return got.stdout if len(rows) == 1 and rows[0][0] == "-" and not got.returncode else None
        return None

    def blkid(self, p):
        """Whether P is the cache of libblkid, or the one before, that the running system had in
        its own /dev: the source's blkid.conf puts it there, and what came back is what the set has."""
        b, conf = self.b[p], "etc/blkid.conf"
        if p not in (BLKID, BLKID + ".old") or self.kernels.get("dev") != "devtmpfs" or (b["type"], b["mode"], b["uid"], b["gid"]) != ("file", 0o644, 0, 0):
            return False
        text, says = self.member(p), self.member(conf)
        if not text or not says or {self.a.get(conf, {}).get("sha256"), self.b.get(conf, {}).get("sha256")} != {hashlib.sha256(says).hexdigest()}:
            return False
        lines = [x for x in text.decode(errors="replace").split("\n") if x]
        return bool(lines) and bool(re.search(rb"^CACHE_FILE=/" + re.escape(BLKID.encode()) + rb"$", says, re.M)) and hashlib.sha256(text).hexdigest() == b["sha256"] and all(
            re.fullmatch(r'<device DEVNO="0x[0-9a-f]+" TIME="[0-9.]+"( [A-Z_]+="[^"<>]*")*>/dev/[^<>]+</device>', x) for x in lines)

    def label(self, p, side):
        """The SELinux label of P on that side, as text."""
        return bytes.fromhex(side.get(p, {}).get("xattrs", {}).get("security.selinux", "")).decode(errors="replace").rstrip("\0")

    def on_fat(self, p):
        """Whether P was on a FAT, and Mondo's list has the label that the kernel shows for
        everything there."""
        at_ = max((t for t in self.types if not t or p == t or p.startswith(t + "/")), key=len, default="")
        n = self.one_set(p) if self.types.get(at_) == "vfat" else None
        lines = ((self.records("xattr", n) or {}).get(p) or []) if n is not None else []
        return "security.selinux=0x" + b"system_u:object_r:dosfs_t:s0\0".hex() in lines

    @functools.cached_property
    def installed(self):
        """The platforms that the boot stage ran GRUB's installer for, by bko-holt's own log."""
        try:
            log = open(f"{self.d}/restore/load.log", encoding="utf-8", errors="replace").read()
        except OSError:
            return set()
        # With a NILFS2 in the layout it runs through a script: commands.rs, GRUB_BIOS_NILFS2.
        return set(re.findall(r"^(?:sh -c '.*' sh /dev/\S+ )?chroot \S+ grub2?-install --target=(\S+)", log, re.M))

    def unpack_end(self):
        """When unpack had ended, by what it said last, in ns; None if that isn't there.  The
        rescuer wrote it, by the same clock as the restored files; tar kept whole seconds."""
        try:
            return (os.stat(f"{self.d}/restore/unpack.out").st_mtime_ns // 10**9 + 1) * 10**9
        except OSError:
            return None

    def by_grub(self, p):
        """Whether GRUB's installer wrote the file P anew in the boot stage, with the bytes it had:
        a file in one of the installer's own directories, that it copies from the restored system's
        package or makes itself; from before the backup on the source, and written now after
        unpack had ended and before bko-holt put its log into the restored system, which it does
        after GRUB."""
        a, b = self.a.get(p, {}), self.b.get(p, {})
        m = re.fullmatch(r"boot/grub2?/(([^/]+)/[^/]+)", p)
        if not m or not a.get("type") == b.get("type") == "file" or not a.get("sha256") or a["sha256"] != b.get("sha256"):
            return False
        if not (m[2] in self.installed or m[2] in ("locale", "fonts") and self.installed):
            return False
        unpacked = self.unpack_end()
        if unpacked is None or not a["mtime"] < self.start < unpacked <= b["mtime"] <= self.b.get("var/log/bko-holt/load.log", {}).get("mtime", 0):
            return False
        return b["sha256"] in self.copies[0].get(m[1], ()) or bool(self.holt.GRUB_MADE.match(m[1]))

    def rule(self, kind, p):
        a, b = self.a.get(p, {}), self.b.get(p, {})
        for pattern, kinds, _ in self.holt.BOOT_STAGE:
            # Mondo's backup has every label and all of GRUB's files, so that none may be
            # missing or another after the boot stage.
            if kind in kinds - {"missing", "selinux"} and re.search(pattern, p) and (kind != "content" or self.whole(p) and p not in GRUBENV):
                return "bko-holt's boot stage", "holttest1d/judge.py, BOOT_STAGE"
        if kind in ("content", "mtime", "atime") and self.loader(kind, p):
            return "bko-holt's boot stage, on the ESP", "holttest1d/judge.py, esp_stage"
        listed = p in self.sets or p in self.big
        cache = "usr/lib/rc/cache/"
        if kind in ("mtime", "content") and p.startswith(cache) and self.a.get(cache + "softlevel", {}).get("mtime", 0) >= self.start:
            # OpenRC's savecache: cp -p from /run (seen on Devuan, by the ctime).
            return "written on the source after Mondo read it, at shutdown, with the time of the file in /run", OPTIONS
        if kind == "mtime (dirs)" and p in {x.lstrip("/") for x in self.by_hand}:
            return "the time of what was mounted there by hand", f"{UNPACK}, Two more systems"
        if kind == "mtime (dirs)" and p.startswith("btrfs:") and p.endswith("/."):
            return "the time of the top of a btrfs, which nothing mounts, so that Mondo never sees it", f"{LAYOUT}, btrfs"
        if p == RPC and kind == "mtime (dirs)" and self.kernels.get(RPC) == "rpc_pipefs" and a["mtime"] < b["mtime"] < self.start:
            return "the time of what was mounted there", f"{UNPACK}, {KERNEL}"
        if kind == "selinux" and (self.label(p, self.a), self.label(p, self.b)) == ("unconfined_u:object_r:boot_t:s0", "system_u:object_r:boot_t:s0") and (
                re.fullmatch(r"boot/(initramfs-[^/]+\.img|loader/entries/[^/]+\.conf)", p) and a.get("sha256") != b.get("sha256") or self.by_grub(p)):
            return "the policy's SELinux user on what bko-holt's boot stage wrote anew", f"{UNPACK}, btrfs, F2FS and NILFS2"
        if p in self.mounted:
            # The mount point itself is compared as any other directory, but for the times
            # and for the mode that proc and sysfs give theirs.
            if kind in ("mtime (dirs)", "atime (dirs)"):
                return "the time of what was mounted there", f"{UNPACK}, Two more systems"
            if kind == "mode" and p in ("proc", "sys") and (a["mode"], b["mode"]) == (0o755, 0o555):
                return "the mode of what was mounted there", f"{UNPACK}, Results"
        if kind == "missing":
            n = self.at_top(p)
            if n is not None:
                # Mondo never saw it.  The point has to say so, of files, and of this btrfs: its
                # last sentence lists the devices, as "mounted on vda3, vdb1: such as".
                words = [x for o in self.points if o["code"] == "btrfs_lost" and f"/storage/btrfs/{n}/subvolumes" in o["paths"] for x in o["what"].split(".  ")[1:]]
                on = [m[1].split(", ") for x in words if re.search(r"\bfiles?\b[^.;]*\btop level itself\b", x) for m in [re.search(r"\bmounted on ([^:;]+)", x)] if m]
                if any(set(self.trees[n].get("devices") or []) & set(x) for x in on):
                    return "in the top level of a btrfs, which nothing mounts", "open point btrfs_lost"
                return None
            if p.startswith("tmp/"):
                return "below /tmp, which Mondo leaves out", f"{UNPACK}, Two more systems"
            if any("\n" in x for x in p.split("/")):
                return "a name with a newline", OPTIONS
            if self.under(p):
                return "below a place where something else was mounted", f"{UNPACK}, Two more systems"
            if not listed and p not in self.TOPS and (a["mtime"] >= self.start or self.copied(p) or self.named_late(p)):
                return "made, or named so, after Mondo made its list", f"{UNPACK}, Two more systems"
            if a["type"] == "socket" and (not listed or p in self.sockets):
                return "a socket", f"{UNPACK}, star sets"
        elif kind == "extra":
            if self.under(p, ("dev",)) and listed and b["type"] != "file":
                return "device nodes of the running system, which Mondo backs up", f"{UNPACK}, Results"
            if listed and self.blkid(p):
                return "the cache of libblkid in the running system's own /dev, which Mondo backs up", f"{UNPACK}, Two more systems"
            if self.shows(p):
                return "what the kernel showed in a mount, which Mondo saves as files", f"{UNPACK}, {KERNEL}"
            if listed and self.busy(p) and not self.under(p):
                return "removed on the source after Mondo read it", OPTIONS
            up = os.path.dirname(p)
            if listed and up in self.changed and self.a.get(up, {}).get("mtime", self.start) < self.start and not self.under(p):
                # Mondo's list has it, and its directory was changed since, by the ctime.
                # systemd-tmpfiles sets the time back when it cleans up: seen on zorin18.
                return "removed on the source after Mondo read it, by what set the time of the directory back, as systemd-tmpfiles does", OPTIONS
        elif self.under(p, ("dev",)) and kind.split(" ")[0] in ("mode", "mtime", "atime", "owner", "selinux") or listed and self.node(kind, p):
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
        elif kind == "inode flags" and not b["flags"] & ~a["flags"] & ~self.fsmeta.FLAGS_FS_INTERNAL:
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
    # (And the set of the one kind of file that a rule reads the contents of.)
    caches = [p for p in diff.get("extra", ()) if p in (BLKID, BLKID + ".old")]
    print(*sorted({f.one_set(x) for p in caches for x in (p, "etc/blkid.conf") if f.one_set(x) is not None and not f.archive(x)} | {f.one_set(p) for kind in ("mode", "owner", "acl", "holes gained") for p in diff.get(kind, ())
                   if (f.star if kind == "holes gained" else p in f.changed) and f.a[p]["type"] == "file" and f.one_set(p) is not None and not f.archive(p) and not (f.why(kind, p) or (0, 0))[1]}))
    return 0


# The options of a btrfs that say which files it packs, and how.
PACKING = "compress", "compress-force", "nodatacow", "nodatasum", "max_inline"


def packed_with(f):
    """[device, PACKING's options there, the source's], for each btrfs that the restore had mounted
    while the files were unpacked: by findmnt then (restore/mounted), and by what `mount` said in
    Mondo's log of the same places.  None where that isn't known, or isn't one thing."""
    name, places = f"{f.d}/restore/mounted", collections.defaultdict(list)
    text = open(name, errors="surrogateescape").read() if os.path.exists(name) else ""
    for at_, dev, options in re.findall(r"(?m)(/\S*) +(\S+) +btrfs +(\S+)$", text):
        places[dev.partition("[")[0]].append((at_.removeprefix("/mnt/bko-target") or "/", options))
    one = lambda some: next(iter(some)) if len(some) == 1 else None
    those = lambda some: one({tuple(sorted(x for x in line.split(",") if x.partition("=")[0] in PACKING)) for line in some})
    return [[dev, those(o for _, o in some), those(o for at_, _ in some for o in f.btrfs_options.get(at_, ()))] for dev, some in sorted(places.items())]


def proof(f, lost):
    """What repack.py's record proves of the LOST files, which btrfs had compressed and hasn't now:
    (those that it leaves unpacked by itself, why the others aren't proven).  It has to be of this
    btrfs, by the kernel that restored it, with the settings that the files were written with,
    and these must be the source's: a restore with a weaker compression has the same loss in its
    proof.  All files of that size that did come back packed must have got packed there too; and
    a file counts only by its own line, with its own SHA-256."""
    if f.proof is None:
        return [], "nothing proves that btrfs leaves them so by itself"
    r, now, trees = f.proof, set(f.volumes[1]["packed"]), list(f.volumes[1]["btrfs"].values())
    text = lambda name: open(f"{f.d}/{name}", errors="surrogateescape").read() if os.path.exists(f"{f.d}/{name}") else ""
    # By what others wrote: the image's own facts, and findmnt before the files were unpacked.
    kernel = re.findall(r"(?m)^kernel\t(\S+)$", text("image-facts.tsv"))
    mounted, packing = f.repack.restored_with(text("restore/mounted")), packed_with(f)
    most = max((f.b[p]["size"] for p in lost if p in r["files"]), default=0)
    like = [p for p in now if p in f.a and p in f.b and f.a[p].get("sha256") == f.b[p]["sha256"] and f.b[p]["size"] <= most]
    of = lambda p: r["files"].get(p) or {}
    if r["kernel"][:1] != kernel:
        why = "it was made by another kernel"
    elif [r["uuid"]] != [x["uuid"] for x in trees]:
        why = "it is of another btrfs"
    elif not packing or any(None in x for x in packing):
        why = "nothing says with which compression the source had its btrfs mounted, or the restore"
    elif any(restored != source for _, restored, source in packing):
        why = "the restore had its btrfs mounted with another compression than the source"
    elif not mounted or any(x != f.repack.options(",".join(r["scratch"]["options"])) for x in mounted):
        why = "its btrfs was mounted with other options"
    elif not f.repack.alike(r["made"], r["scratch"]["made"]):
        why = "its btrfs was made in another way"
    elif not like or any(of(p).get("packed") is not True or of(p)["sha256"] != f.b[p]["sha256"] for p in like):
        why = "files that did come back packed didn't get packed there, or weren't tried"
    else:
        why = ""
    if why:
        return [], f"the proof doesn't count: {why}"
    # A file with settings of its own was not written with those of the mount.
    own = f.fsmeta.FS_NOCOMP_FL | 0x4 | 0x800000        # and chattr's c and C
    by = collections.defaultdict(list)
    for p in lost:
        by["" if of(p).get("packed") is False and of(p)["sha256"] == f.b[p]["sha256"] and not (f.b[p].get("flags") or 0) & own and "btrfs.compression" not in f.b[p]["xattrs"]
           else "not in the proof" if not of(p) else "with other contents in the proof" if of(p)["sha256"] != f.b[p]["sha256"]
           else "with settings of their own" if of(p).get("packed") is False else "packed when written anew"].append(p)
    ok = by.pop("", [])
    return ok, ", ".join(f"{len(some)} {what}" for what, some in by.items())


FEW = 3         # see `compression`


def compression(f, out):
    """Whether what btrfs had compressed is so again.  Kernels differ in what they keep
    packed though it isn't smaller for it, down to 1 byte (7.0 does, 6.12 doesn't): such a
    file has btrfs's own mark, that it was tried and doesn't get smaller, and is of two
    blocks at most.  (`blocks` tells nothing: btrfs counts them as if nothing was packed.)
    Of any other it decides anew, by what it writes at once: so one in fifty may differ, and
    no more than one byte in fifty.  The FEW largest that differ don't count for the bytes,
    since one alone can be more than that: Fedora's `lto1` is 41 MB of 1,424, and came back
    unpacked twice (2026-12-26), once with one of 2 MB.  In five restores no more than 8 of
    31,000 did, and never two of over 2 MB.  A fault loses more than a few: with the 4 largest
    of any of these systems it is again more than one byte in fifty.  But of Mondo's big files,
    which are in no set and which `unpack` writes in another way, none may differ: a system has
    few that were packed, and one is nothing beside the 4 GB of another.

    7.3 doesn't mark a small file that it leaves so.  stick.sh writes the lost ones anew in the
    rescue system (repack.py), and then one is allowed only by that proof, or by the mark:
    none of the others may be lost then, however few they are."""
    if not all(f.volumes):
        return
    now = set(f.volumes[1]["packed"])
    before = [p for p in f.volumes[0]["packed"] if f.a[p]["sha256"] == f.b.get(p, {}).get("sha256")]
    lost = [p for p in before if p not in now]
    tried = [p for p in lost if (f.b[p].get("flags") or 0) & f.fsmeta.FS_NOCOMP_FL and f.a[p]["size"] <= 8192]
    had = set(f.volumes[0]["packed"])
    more = sorted(p for p in now - had if p in f.a and f.a[p].get("sha256") == f.b[p].get("sha256"))
    if more:
        out.append(("named", "files: compression gained", len(more), f"packed now and not before, {sum(f.a[p]['size'] for p in more)} bytes: which files btrfs packs "
                    "goes by the kernel that writes them [compare/fsmeta.py, FS_NOCOMP_FL]", ", ".join(repr(p)[1:-1] for p in more[:6])))
    if tried:
        out.append(("named", "files: compression lost", len(tried), f"of {len(before)} that btrfs had compressed: tried after the restore, and no smaller for it, as btrfs's own mark "
                    "on each says [compare/fsmeta.py, FS_NOCOMP_FL]", ", ".join(repr(p)[1:-1] for p in tried[:6])))
    lost, left, why = sorted(set(lost) - set(tried), key=lambda p: (p not in f.big, p)), [], ""
    if lost and f.strict:
        left, why = proof(f, lost)
        lost = sorted(set(lost) - set(left), key=lambda p: (p not in f.big, p))
    if left:
        out.append(("named", "files: compression lost", len(left), f"of {len(before)} that btrfs had compressed: written anew onto an empty btrfs, by the same kernel and with the same settings, "
                    "each of them stayed unpacked too [mondo/repack.py]", ", ".join(repr(p)[1:-1] for p in left[:6])))
    if lost:
        sizes = lambda some: sorted(f.a[p]["size"] for p in some)
        many = f.strict or lost[0] in f.big or len(lost) * 50 > len(before) or sum(sizes(lost)[:-FEW]) * 50 > sum(sizes(before))
        out.append(("COMPARE" if many else "named", "files: compression lost", len(lost), f"of {len(before)} that btrfs had compressed" +
                    (why and f": {why}") + ("" if many else ": it decides by what it writes at once [compare/fsmeta.py, FS_NOCOMP_FL]"), ", ".join(repr(p)[1:-1] for p in lost[:6])))
    elif before:
        out.append(("same", "files", len(before) - len(tried) - len(left), "compressed by btrfs", ""))


def beneath(src, dst, out):
    """What lies below the mount points, where no mount shows it."""
    for at_ in sorted(src["beneath"].keys() | dst["beneath"].keys()):
        a, b = (set(v["beneath"].get(at_, ())) for v in (src, dst))
        for some, what in (b - a, "restored below a mount point, so in the wrong file system or subvolume"), (a - b, "below a mount point on the source, and not restored"):
            if some:
                out.append(("COMPARE", "files", len(some), f"{what}: {at_}", ", ".join(repr(p)[1:-1] for p in sorted(some)[:6])))


def variables(text):
    """What a grubenv or GRUB's block says, or None if it is none."""
    if not (text or "").startswith("# GRUB Environment Block\n"):
        return None
    return dict(x.partition("=")[::2] for x in text.rstrip("#").split("\n")[1:] if "=" in x)


def by_name(f, p):
    """P as it is shown, and of a grubenv what it says on each side."""
    show = repr(p)[1:-1]
    if p not in GRUBENV or not all(f.volumes):
        return show
    a, b = (variables(v.get("grubenv", {}).get("files", {}).get(p)) for v in f.volumes)
    if a is None or b is None or a == b:
        return f"{show} (no other variables, or none that can be read)"
    return f"{show} ({', '.join(f'{k}: {a.get(k)} -> {b.get(k)}' for k in sorted(a.keys() | b.keys()) if a.get(k) != b.get(k))})"


def files(d, f, out):
    diff = f.fsmeta.differences(f.a, f.b)
    compression(f, out)
    if all(f.volumes):
        beneath(*f.volumes, out)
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
            some.sort(key=lambda p: kind == "content" and p not in GRUBENV)
            show = ", ".join(by_name(f, p) if kind == "content" else repr(p)[1:-1] for p in some[:6]) + (" ..." if len(some) > 6 else "")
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
    (r"\.content\.(label|boot_sector_label)$|^storage\.btrfs\.\d+\.label$", lambda v: v is None, "a label that nothing refers to", "note:no_label"),
    (r"\.partition_table\.first_usable_lba$", bool, "fdisk doesn't print it, and no partition is before 2048", "judge.rs, GAPS"),
    (r"\.content\.(heads|sectors_per_track)$", bool, "the FAT's disk geometry, which nothing reads", TOOL),
    (r"\.content\.hash_seed$", bool, "the seed of ext4's directory hashes", NEW),
]
LINKS = [("by-partuuid", "+-", "note:not_recorded"), ("by-partlabel", "-", "note:not_recorded"), ("by-label", "-", "note:no_label")]


OWN, SETUP, HARNESS, READ = "an entry of the firmware's own", "test set-up", "HARNESS", "as Mondo read it"


def same_entry(both, key):
    a, b = (at(v, key.split(".")[:4]) or {} for v in both)
    return a and all(a.get(k) == b.get(k) for k in ("description", "file", "active", "hidden"))


def on_disk(swaps):
    return [x for x in swaps or [] if not re.match(r"(/dev/)?zram\d+$", x.get("device") or x.get("file") or "")]


def same_place(dump, left_out):
    """DUMP without what the test put around the machine, and with lists by value;
    and the names of the firmware's entries that were taken out.

    That is the backup's disk, which the layout says it leaves out, and the entries
    that the firmware makes for itself or has of a disk that isn't there.  And a swap in
    memory, which each start makes anew: "swaps" of guest.sh's state has it on both
    sides."""
    st, efi, names, own = dump["storage"], dump["boot"].get("efi") or {}, {}, {}
    st["disks"] = [d for d in st["disks"] if d["name"] not in left_out]
    for k in ("mounts", "backup_sources"):
        st[k] = [m for m in st.get(k) or [] if m.get("device") not in left_out]
    st["swaps"] = on_disk(st.get("swaps"))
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


def subvolumes(fs):
    """Path from the top -> what a dump or a layout says of that subvolume of a btrfs, and
    the path of the default one, "" for the top and None if nothing is said of it."""
    subs = {v["path"].removeprefix("<FS_TREE>/"): {
        "id": v.get("id"), "readonly": v.get("readonly"), "snapshot": bool(v["parent_uuid"]) if "parent_uuid" in v else None} for v in fs.get("subvolumes") or []}
    n = (fs.get("default_subvolume") or {}).get("id")
    return subs, "" if n == 5 else next((p for p, v in subs.items() if n is not None and v["id"] == n), None)


def numbered(text, numbers):
    """TEXT, a mount's options, without the number of a subvolume where it is that of the
    path beside it, by NUMBERS: the numbers are compared by themselves."""
    return re.sub(r"\bsubvolid=(\d+),(subvol=/([^,\s]*))", lambda m: m[2] if int(m[1]) == numbers.get(m[3]) else m[0], text)


def named(name, text):
    """Whether TEXT has NAME, a path, and not only as a part of another."""
    return re.search(rf"(?<![\w@/.-])/?{re.escape(name.lstrip('/'))}(?![\w@/-]|\.\w)", text)


def of_paths(dump):
    """Path -> number, of the subvolumes of all btrfs; none if two have the same path."""
    all_ = [(p, v["id"]) for fs in dump["storage"].get("btrfs") or [] for p, v in [("", {"id": 5}), *subvolumes(fs)[0].items()]]
    return {p: n for p, n in all_ if all(n == m for q, m in all_ if q == p)}


def places(st):
    """The pointer to each disk, partition and volume of `storage`, and what is said there."""
    for i, d in enumerate(st["disks"]):
        yield f"/storage/disks/{i}", d
        yield from ((f"/storage/disks/{i}/partitions/{j}", p) for j, p in enumerate(d.get("partitions") or []))
    yield from ((f"/storage/dm_devices/{i}", v) for i, v in enumerate(st.get("dm_devices") or []))


def contents(dump):
    """What is on each disk, partition and volume of DUMP."""
    return [x["content"] for _, x in places(dump["storage"]) if x.get("content")]


def same_features(dump, key):
    """A btrfs's features are in a dump by the kernel, and with its device by its
    superblock, there in two lists.  The pointers to all three if KEY is one of them."""
    st = dump["storage"]
    for i, fs in enumerate(st.get("btrfs") or []):
        all_ = [f"/storage/btrfs/{i}/features", *(f"{at_}/content/{k}" for at_, p in places(st) if (p.get("content") or {}).get("uuid") == fs["uuid"] for k in ("features", "compat_ro_features"))]
        if "/" + key.replace(".", "/") in all_:
            return all_
    return []


def excuses(o, i, pointer, kind, path, names):
    """Whether the open point O says this of the I-th btrfs: that the subvolume PATH is
    "lost", one "more" than the source has, or has another "id", "readonly" or "snapshot"; or
    that it is the "default" one now.  NAMES are those that Mondo's records have for one that
    is lost, if any.

    Every btrfs has btrfs_lost, with a path that all its subvolumes are below.  It is of
    those that no record names, and of them says only that they are lost.  Of those that are
    made it says which get another ID."""
    if not any(pointer == p or pointer.startswith(p + "/") for p in o["paths"]):
        return False
    if o["code"] == "btrfs_lost":
        parts = o["what"].partition(".  ")[0].split("; on ")
        new = parts[i].partition(", with new IDs for ")[2] if i < len(parts) else ""
        return kind == "lost" and not names or kind == "id" and bool(named(path, new))
    if kind == "default" and not path:
        return "the top level" in o["what"]
    return any(named(x, o["what"]) for x in names or [path])


def volumes(layout, both, f):
    """Holds the subvolumes of each btrfs against the layout and the source.  Returns
    where the restored machine isn't what the layout says; where the layout isn't as the
    source, as `excuses` wants it, with the words for it; where two records of one machine
    disagree; and how many subvolumes are the same.

    It takes them out of the LAYOUT and of BOTH dumps, which go to holttest1d/judge.py."""
    off, differ, odd, alike = [], [], [], 0
    src, dst = both
    hand = {sub: place for place, sub in f.by_hand.items()}
    # Those that Mondo's records name: in the log's mounts, fstab and the command line.
    known = {(m.get("root") or "").strip("/") for m in src["storage"]["mounts"] if m["fstype"] == "btrfs"}
    known |= {x.strip("/") for x in re.findall(r"\bsubvol=([^,\s\"]+)", json.dumps([src["storage"].get("fstab"), src["boot"].get("cmdline")]))}
    show = lambda p: p or "the top of the file system"
    for i, l in enumerate(layout["storage"].get("btrfs") or []):
        s, d = (next((x for x in v["storage"].get("btrfs") or [] if x.get("uuid") == l.get("uuid")), None) for v in both)
        if not s or not d:
            continue        # as holttest1d/judge.py and held() tell
        (L, ld), (S, sd), (D, dd) = map(subvolumes, (l, s, d))
        base, order = f"/storage/btrfs/{i}", {v["path"].removeprefix("<FS_TREE>/"): n for n, v in enumerate(l.get("subvolumes") or [])}
        disks = [next(((at_, x) for at_, x in v["btrfs"].items() if x["uuid"] == l["uuid"]), (None, None)) if v else (None, None) for v in f.volumes]
        for p in sorted(L.keys() | S.keys() | D.keys()):
            if (p in L) != (p in D):
                off.append(f"subvolume {p}: " + ("the layout has it, and it isn't there" if p in L else "it is there, and the layout doesn't have it"))
            elif p not in L:
                n = f.lost[disks[0][0], p]
                what = f"subvolume {p}{', a snapshot,' if S[p]['snapshot'] else ''} is lost" + (f", and {n} files in it" if n else "") + (", though Mondo's log lists it" if p in f.log_lists else "")
                differ.append(((i, f"{base}/subvolumes", "lost", p, [hand[p], p] if p in hand else [p] if p in known else []), what))
            elif p not in S:
                differ.append(((i, f"{base}/subvolumes/{order[p]}", "more", p, []), f"subvolume {p}, which the source doesn't have"))
            else:
                bad = [k for k, v in D[p].items() if L[p][k] is not None and L[p][k] != v]
                new = [k for k, v in D[p].items() if k not in bad and S[p][k] != v]
                off += [f"subvolume {p}: {k} {D[p][k]} and not {L[p][k]}" for k in bad]
                field = {"snapshot": "parent_uuid"}
                differ += [((i, f"{base}/subvolumes/{order[p]}/{field.get(k, k)}", k, p, []), f"subvolume {p}: {k} {S[p][k]} -> {D[p][k]}") for k in new]
                alike += not bad and not new
        if ld is not None and ld != dd:
            off.append(f"the default subvolume is {show(dd)} and not {show(ld)}")
        elif sd != dd:
            differ.append(((i, f"{base}/default_subvolume/id", "default", dd, []), f"the default subvolume: {show(sd)} -> {show(dd)}"))
        # The disks, as volumes.py read them while the machine was off.
        for v, (_, fs), subs, default, whose in zip(f.volumes, disks, (S, D), (sd, dd), ("the source", "the restored system")):
            if v:
                a = {p: (x["id"], x["readonly"], x["snapshot"]) for p, x in subs.items()}
                b = {p: (x["id"], x["readonly"], bool(x["snapshot_of"])) for p, x in fs["subvolumes"].items()} if fs else {}
                some = sorted(show(p) for p in a.keys() | b.keys() if a.get(p) != b.get(p)) or ["the default one"] * (not fs or fs["default"] != default)
                if some:
                    odd.append(f"{whose}: {', '.join(some)}")
    if all(f.volumes):
        # Which subvolume each place shows, with the mounts of fstab.
        places = [{**{x["place"]: ("btrfs", p) for fs in v["btrfs"].values() for p, x in fs["subvolumes"].items() if x["place"]},
                   **{at_: (m["type"], m["subvolume"]) for at_, m in v["mounts"].items()}} for v in f.volumes]
        subs = [{p for fs in v["btrfs"].values() for p in fs["subvolumes"]} for v in f.volumes]
        for at_ in sorted(places[0].keys() | places[1].keys()):
            a, b = (x.get(at_) for x in places)
            if a != b and not (a and b is None and a[1] in subs[0] - subs[1]):      # as told above
                off.append(f"{at_}: " + " and not ".join(" ".join(filter(None, x)) if x else "no mount or subvolume" for x in (b, a)))
    elif any(f.volumes) or not f.earlier and any(v["storage"].get("btrfs") for v in both):
        odd.append("not both sides have what volumes.py read")
    for v in *both, layout:
        numbers = of_paths(v)
        for m in v["storage"].get("mounts") or []:
            m.update({k: numbered(m[k], numbers) for k in ("options", "super_options") if m.get(k)})
        for fs in v["storage"].get("btrfs") or []:
            for k in "subvolumes", "mounted_subvolumes", "default_subvolume":       # (the mounts have the second)
                fs.pop(k, None)
        # This only says that a default one was once chosen.
        for x in [*(v["storage"].get("btrfs") or []), *contents(v)]:
            if x.get("features"):
                x["features"] = [y for y in x["features"] if y != "default_subvol"]
    return off, differ, odd, alike


def grub_blocks(layout, both, f):
    """GRUB's own block in each btrfs: where the restored disk isn't what the layout says;
    and where it isn't as the source's, with the pointer that an open point must have to
    excuse it.  Takes them out of the LAYOUT and BOTH dumps: volumes.py read the disks
    while the machines were off, before GRUB could write there again."""
    off, differ = [], []
    here = [{fs["uuid"]: variables(v["grubenv"]["blocks"].get(at_)) for at_, fs in v["btrfs"].items()} for v in f.volumes]
    say = lambda v: "none" if v is None else "an empty one" if not v else " ".join(f"{k}={x}" for k, x in sorted(v.items()))
    for pointer, p in places(layout["storage"]):
        c = p.get("content") or {}
        if c.get("type") == "btrfs" and c["uuid"] in here[1]:
            want, a, b = c.get("grub_env_block"), here[0].get(c["uuid"]), here[1][c["uuid"]]
            if want != b:
                off.append(f"{p['name']}: {say(b)} and not {say(want)}")
            elif a != b:
                differ.append((f"{pointer}/content/grub_env_block", f"{p['name']}: {say(a)} -> {say(b)}"))
    for v in *both, layout:
        for c in contents(v):
            c.pop("grub_env_block", None)
    return off, differ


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
    if k[1:2] == ["btrfs"]:
        return set(), set((at(dump, k[:3]) or {}).get("devices") or [])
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
PACKED = {"compress_lzo", "compress_zstd"}
# What mkfs.btrfs always turns on (the second with nodes larger than a page): a layout
# needn't say so.
ALWAYS = {"mixed_backref", "big_metadata"}
SAME = [
    (r"\.partitions\.\d+\.bootable$", lambda l, d: l is False and d is None),       # GPT has no such flag
    (r"\.content\.features$", lambda l, d: set(d) - STATES - PACKED - (ALWAYS - set(l)) == set(l) - PACKED),
    (r"\.content\.compat_ro_features$", lambda l, d: set(d) - {"free_space_tree_valid"} == set(l) - {"free_space_tree_valid"}),
    # btrfs says of itself what a file was once compressed with: `compression` looks at the files.
    (r"^storage\.btrfs\.\d+\.features$", lambda l, d: set(d) - PACKED == set(l) - PACKED),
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


# The systems that bko-mondo takes, and their families: refuse.rs, SYSTEMS.
FAMILY = {**dict.fromkeys(("debian", "ubuntu", "linuxmint", "zorin", "neon", "elementary", "tuxedo", "devuan", "kali"), "Debian"),
          **dict.fromkeys(("rocky", "almalinux", "centos", "fedora", "nobara", "ultramarine"), "RedHat")}


def package_db(f, src):
    """The boot.package_db that a layout must have by the source's own files, or None: as boot.rs
    works it out from the names in the backup.  The system's family says whose it is.  Another
    one's that is there too is a tool's: MX Linux has rpm's."""
    name, places = {"Debian": ("dpkg", ("var/lib/dpkg/status",)), "RedHat": ("rpm", ("var/lib/rpm", "usr/lib/sysimage/rpm"))}.get(
        FAMILY.get((src.get("os") or {}).get("id")), (None, ()))
    return name if any(p in f.a for p in places) else None


def subvolume_rows(found, layout, both, f, answered, out):
    """The rows of what `volumes` FOUND, and of GRUB's own block in each btrfs.  ANSWERED are the
    open points that name all that was mounted by hand.  Returns the numbers of the open points
    that were wrong, and of those that can't be judged."""
    subs_off, differ, odd, alike = found
    points, wrong, unjudged = layout["mondo"]["open"], set(), set()
    if odd:
        out.append((HARNESS, "machine", len(odd), "the dump and what volumes.py read of the disks don't have the same subvolumes", "; ".join(odd)))
    if subs_off:
        out.append(("SILENT", "machine", len(subs_off), "the restored subvolumes aren't what the layout says, or show elsewhere", "; ".join(subs_off)))
        unjudged |= {i for i, o in enumerate(points) for p in o["paths"] if re.match(r"/storage/btrfs/\d+/(default_)?subvolume", p)}
    if all(f.volumes):
        if not all("grubenv" in v for v in f.volumes):
            out.append((HARNESS, "machine", 1, "volumes.py read nothing of GRUB's grubenv on one of the sides", ""))
        else:
            env_off, env_differ = grub_blocks(layout, both, f)
            if env_off:
                out.append(("SILENT", "machine", len(env_off), "GRUB's own block in the btrfs isn't what the layout says", "; ".join(env_off)))
                unjudged |= {i for i, o in enumerate(points) if any(p.endswith("/content/grub_env_block") for p in o["paths"])}
            for pointer, what in env_differ:
                i = next((i for i, o in enumerate(points) if pointer in o["paths"]), None)
                if i is None:
                    out.append(("SILENT", "machine", 1, "no open point names what became of GRUB's own block in the btrfs", what))
                else:
                    wrong.add(i)
                    out.append(("guessed wrong", "machine", 1, f"open point {points[i]['code']}: {points[i]['what']}", what))
    by_point = collections.defaultdict(list)
    for of, what in differ:
        # (`not_mounted` has no path: `answered` says that it names all that was by hand.)
        by_point[next((i for i, o in enumerate(points) if excuses(o, *of) or i in answered and any(x in f.by_hand for x in of[-1])), None)].append(what)
    for i, some in by_point.items():
        if i is None:
            out.append(("SILENT", "machine", len(some), "no open point names what became of these subvolumes", "; ".join(some)))
        else:
            wrong.add(i)
            out.append(("guessed wrong", "machine", len(some), f"open point {points[i]['code']}: {points[i]['what']}", "; ".join(some)))
    if alike:
        out.append(("same", "machine", alike, "subvolumes: path, number, read-only or not, a snapshot or not", ""))
    return wrong, unjudged


def dumps(d, testvm, f, out):
    layout = json.load(open(f"{d}/layout.json"))
    if layout["storage"].get("swaps"):
        layout["storage"]["swaps"] = on_disk(layout["storage"]["swaps"])
    left_out = {n["text"].split(":")[0]: n["text"] for n in layout["mondo"]["notes"] if n["code"] == "disk_left_out"}
    both = []
    for w, whose in ("src", "the source"), ("dst", "the restored system"):
        dump, theirs = same_place(json.load(open(f"{d}/{w}-dump.json")), left_out if w == "src" else ())
        both.append(dump)
        if theirs:
            out.append((SETUP, "machine", len(theirs), f"entries of the virtual firmware's own, or of a disk that isn't there, on {whose}", "; ".join(theirs)))
    src, dst = both
    if "package_db" in layout["boot"] and not any("package_db" in v["boot"] for v in both):
        # (With a dump that has it, `held` finds another one, or one that is lost.)
        has, want = layout["boot"].pop("package_db"), package_db(f, src)
        if has == want is not None and "packages" not in layout["boot"]:
            out.append(("known gap", "machine", 1, "whose list of packages it has a dump says only since 2026-12-19 [mondo/src/layout/judge.rs, GAPS]", f"boot.package_db: {has}"))
        else:
            out.append(("SILENT", "machine", 1, "whose list of packages it has isn't what the source's own files say, or there is a list, and the dumps don't say whose",
                        f"boot.package_db: {json.dumps(has)} and not {json.dumps(want) if want else 'there'}" + (", beside a list of packages" if "packages" in layout["boot"] else "")))
    points = layout["mondo"]["open"]
    answered = {i for i, o in enumerate(points) if o["code"] == "not_mounted" and f.by_hand and all(named(x, o["what"]) for x in f.by_hand)}
    subs = volumes(layout, both, f)
    if f.by_hand:
        # `load` can mount it for the restore, so that its files go where they were; the
        # restored system doesn't, as its fstab hasn't got it.
        there = lambda m: m.get("target") or m.get("path")
        bad = sorted({f"{there(m)}: {(m.get('root') or m.get('subvol') or 'nothing').strip('/')} and not {f.by_hand[there(m)]}"
                      for k in ("mounts", "backup_sources") for m in layout["storage"].get(k) or []
                      if there(m) in f.by_hand and (m.get("root") or m.get("subvol") or "").strip("/") != f.by_hand[there(m)]})
        if bad:
            out.append(("SILENT", "machine", len(bad), "the layout mounts another subvolume for the restore than was mounted by hand", "; ".join(bad)))
        for _, p in places(src["storage"]):
            if p.get("mounted_at"):
                p["mounted_at"] = [x for x in p["mounted_at"] if x not in f.by_hand]
        for v in src, layout:
            for k in "mounts", "backup_sources":
                if v["storage"].get(k):
                    v["storage"][k] = [m for m in v["storage"][k] if there(m) not in f.by_hand]
        out.append((SETUP, "machine", len(f.by_hand), "mounted by hand on the source during the backup, and not by its fstab", ", ".join(f.by_hand)))
    wrong, unjudged = subvolume_rows(subs, layout, both, f, answered, out)
    for w, dump in zip(("src", "dst"), both):
        json.dump(dump, open(f"{d}/{w}-dump-compared.json", "w"))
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
        if key.endswith(".content.device.uuid") and new and all(at(v, [*key.split(".")[:-2], "num_devices"]) == 1 for v in both):
            why = "the UUID that a btrfs gives its only device, beside its own", NEW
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
            paths, has = ["/" + key.replace(".", "/")], at(layout, key.split(".")) is not None
            # What the kernel says of a btrfs's features only follows from its superblock.
            paths += [p for p in same_features(src, key) if not key.startswith("storage.btrfs.") or f"{p[1:].replace('/', '.')} {value}" in found]
            i = next((i for i, o in enumerate(points) for p in o["paths"] if p in paths or has and paths[0].startswith(p + "/")), None)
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
    for i, o in enumerate(points):
        if o["code"] == "may_not_fit":
            out.append(("guessed right" if fit else "guessed wrong", "machine", 1, f"open point may_not_fit: {o['what']}", "a larger disk was taken" if fit else "they fitted"))
        elif o["code"] == "nilfs2_checkpoints" and any((p.get("content") or {}).get("type") == "nilfs2" and named(p["name"], o["what"]) for _, p in places(src["storage"])):
            out.append(("known gap", "machine", 1, f"open point {o['code']}: {o['what']}", ""))
        elif i in answered:
            if i not in wrong:
                out.append(("guessed right", "machine", 1, f"open point {o['code']}: {o['what']}", ""))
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
    # (Of a socket these aren't right: it was neither.  bko-mondo said it of one until 2026-12-27,
    # and had a second line for it, about its attributes.)
    (r"it is listed, and isn't in the set: gone or unreadable at the time", lambda f, p, m: f.half(p) or f.gone(p), OPTIONS),
    (r"it is listed, and isn't in the set: it was gone or unreadable when Mondo came to it, or it is a socket, which star can't store",
     lambda f, p, m: f.star and p not in f.sockets and (f.half(p) or f.gone(p)), OPTIONS),
    (r"it is a socket, which star can't store\.  The program that uses it normally makes a new one when it starts", lambda f, p, m: f.refused(p), f"{UNPACK}, star sets"),
    # (Of a mounted snap's file the source's record has nothing: a snap is one file there.)
    (r"a hard link: \d+ of its (\d+) names are together in the backup, the others are separate files or weren't backed up",
     lambda f, p, m: len(f.a.get(p, {}).get("links") or ()) == int(m[1]) or p not in f.a and any(p.startswith(x + "/") for x in f.snaps), f"{UNPACK}, Hard links"),
    (r"a star set doesn't say how many names a file had: .*", lambda f, p, m: f.star, f"{UNPACK}, Hard links"),
    (r"it had holes on the source, so its blocks of zeros are holes|it took less room on the source than a full file of its length, .*",
     lambda f, p, m: f.a.get(p, {}).get("hole_blocks"), f"{UNPACK}, Holes"),
    (r"it has a swap signature, so it was written without holes", lambda f, p, m: p in f.swaps, f"{UNPACK}, Holes"),
    (r"security\.selinux: Not supported \(os error 95\)", lambda f, p, m: f.on_fat(p), f"{UNPACK}, FAT"),
    (r"a device that was gone when Mondo came to it", lambda f, p, m: p.startswith("dev/") and p not in f.b, f"{UNPACK}, Results"),
    (r"a device that was gone when Mondo came to it, or a socket, which star can't store",
     lambda f, p, m: f.star and p.startswith("dev/") and p not in f.b and p not in f.sockets, f"{UNPACK}, Results"),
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
    for w, x in zip(("src", "dst"), both):
        x["mounts"] = [numbered(line, of_paths(json.load(open(f"{d}/{w}-dump.json")))) for line in x["mounts"]]
    # Each start makes a zram swap anew, as large as its settings and the memory say, and
    # the virtual firmware leaves some MiB more or less of that to Linux.
    zram = [{m[1]: int(m[2]) for m in (re.fullmatch(r"(/dev/zram\d+ partition) (\d+)", y) for y in x["swaps"]) if m} for x in both]
    near = [k for k in zram[0] if 0 < abs(zram[0][k] - zram[1].get(k, 0)) <= zram[0][k] / 100]
    if near:
        out.append((SETUP, "the running system", len(near), "a swap in memory, whose size goes by the memory of each start: within 1 percent",
                    "; ".join(f"{k}: {zram[0][k]} -> {zram[1][k]} KiB" for k in near)))
        b["swaps"] = [next((f"{k} {zram[0][k]}" for k in near if y == f"{k} {zram[1][k]}"), y) for y in b["swaps"]]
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
        if i["code"] == "newline_name" and f.half(p) or i["code"] == "not_in_set" and (f.half(p) or f.gone(p) or f.refused(p)):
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
    f.unshown()
    layout = f.read_layout()
    # The cells of before 2026-12-24 can be without the list.
    if not f.changed - {""} and (not earlier or os.path.exists(f"{d}/src-changed")):
        out.append((HARNESS, "files", 1, "no list of what changed on the source since the backup began", ""))
    # What was written since then goes by backup-start, which comes right after the dump.
    dumped = json.load(open(f"{d}/src-dump.json"))["generated"]
    if not 0 <= f.start / 10**9 - datetime.datetime.fromisoformat(dumped).timestamp() <= 900:
        out.append((HARNESS, "files", 1, "backup-start isn't when this backup began", f"{f.start // 10**9}; the source was dumped at {dumped}"))
    said(d, f, guest, earlier, out)
    unpacked(d, f, layout, out)
    dumps(d, testvm, f, out)
    files(d, f, out)
    order = [HARNESS, "SILENT", "COMPARE", "guessed wrong", "guessed right", "known gap", READ, "named", SETUP, "same"]
    return sorted(out, key=lambda r: order.index(r[0]))


def cell(d, testvm, guest, earlier=""):
    out = judged(d, testvm, guest, earlier == "earlier", Files(d, testvm))
    for word, what, n, why, show in out:
        print("\t".join(x.replace("\t", " ").replace("\n", " ") for x in (word, what, str(n), why, show)).encode("utf-8", "backslashreplace").decode())
    return {HARNESS: 5, "SILENT": 3, "COMPARE": 4}.get(out[0][0], 0)


def layouts(old, new):
    """Whether what was restored by the layout OLD is what NEW would restore.  bko-holt doesn't
    read the `mondo` block.  And boot.package_db, which layouts have only since 2026-12-26, it
    reads only to judge a list of packages (load's foreign_package_list): without boot.packages
    it is the same whether one of the two that there are is there.  Null isn't: load doesn't take
    it for a key that is missing, there or elsewhere (without `content` it skips the mkfs)."""
    a, b = (json.load(open(f)) for f in (old, new))
    missing = object()
    show = lambda v: "not there" if v is missing else json.dumps(v)[:200]

    def differ(a, b, at=""):
        if type(a) is not type(b):      # nor is 1 true, or 1.0
            yield f"{at[1:]}: {show(a)} -> {show(b)}"
        elif isinstance(a, dict):
            for k in sorted(a.keys() | b.keys()):
                yield from differ(a.get(k, missing), b.get(k, missing), f"{at}.{k}")
        elif isinstance(a, list):
            if len(a) != len(b):
                yield f"{at[1:]}: {len(a)} of them -> {len(b)} of them"
            for i, (x, y) in enumerate(zip(a, b)):
                yield from differ(x, y, f"{at}.{i}")
        elif a != b:
            yield f"{at[1:]}: {show(a)} -> {show(b)}"

    but = "the mondo block"
    a.pop("mondo"), b.pop("mondo")
    if "package_db" not in a["boot"] and b["boot"].get("package_db") in ("dpkg", "rpm") and "packages" not in b["boot"]:
        but += f", and boot.package_db, which the older one doesn't have: {b['boot'].pop('package_db')}"
    some = list(differ(a, b))
    print("\n".join(some) or f"the same, but for {but}")
    return bool(some)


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
    if len(sys.argv) < 3 or sys.argv[1] not in ("cell", "sets", "layouts", "result"):
        sys.exit(__doc__)
    sys.exit(globals()[sys.argv[1]](*sys.argv[2:]))
