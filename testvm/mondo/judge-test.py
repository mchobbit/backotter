#!/usr/bin/env python3
"""Tests judge.py: the records of real cells must be judged as they were, and a fault
planted in them must be found, each by itself.

  judge-test.py RECORDS [SUB] [PATTERN]    RECORDS/GUEST/SUB are kept cells, of stage 2 or
                                           of stage 3; only the plants whose names match
                                           PATTERN

SUB is the newest judgement of them: judged-a7a36efe for stage 2, judged-final for stage 3.
Without it the layouts are those of the restore.  In stage 2 an older bko-mondo made them,
and three kept cells are WRONG by them: devuan6, elementary8 and kali.

Nothing in RECORDS is changed: a plant works on a directory of links, in which the file
that it changes is a copy, or on the two file records in memory.  It ends with 1 if a
plant passes, or fails for another reason than its own.

No kept cell of stage 2 has a btrfs: `btrfs` below makes debian13-4kn one with the
subvolumes of debian13-sv, on both sides, and the plants for those go on from there.

The records aren't in the repository.  Those of debian13-4kn, zorin18-ext4, neon24,
elementary8, ubuntu26-uefi and rocky10-old are needed, and judged too are the others of
WANT that are there.  Of stage 3 all of WANT3 are needed; they have a real btrfs or NILFS2.
"""
import bz2
import contextlib
import copy
import glob
import gzip
import hashlib
import importlib.util
import io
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
# The cells of stage 3.  NILFS2 showed Mondo a journal as it was in memory, with 4 bytes that
# never reached the source's disk: no document names that.
JOURNAL = [("COMPARE", "files: content 1 no document names it.*/system@d3050f7fd826485fb170084dbb480df0-000000000000368a-00066032de14ad32.journal$")]
WANT3 = {"debian13": [], "debian13-sv": [], "fedora44": [], "fedora44-uefi": [], "mint22": [], "zorin18": JOURNAL, "zorin18-2": JOURNAL}
# What they must say "as Mondo read it" of, and of nothing else: a file whose mode was
# changed while Mondo ran, and the labels of what was mounted on four directories, and
# of one that Mondo left out.
AS_READ = {"ubuntu26-uefi": ["files: mode .*etc/fwupd/fwupd.conf: source 0640; archive 0644; Mondo's ACL list 0644; restored 0644"],
           "rocky10-old": [f"files: selinux .*was mounted there.* {p}: .*{t}_t:s0; restored .*{t}_t:s0" for p, t in
                           (("proc", "proc"), ("sys", "sysfs"), ("dev", "device"), ("run", "var_run"))] +
                          ["files: selinux .*no label on its top directory.* mnt/work: source .*mnt_t:s0; Mondo's xattr list none; restored none"]}
AS_READ |= {g: ["files: selinux .*was mounted there.* var/lib/nfs/rpc_pipefs: .*var_lib_nfs_t:s0; .*rpc_pipefs_t:s0; restored .*rpc_pipefs_t:s0"] +
            [f"files: selinux .* {p}: " for p in ("proc", "sys", "dev", "run", "tmp", "mnt/work")] for g in ("fedora44", "fedora44-uefi")}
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
        c.files.a, c.files.b, c.files.d, c.files.volumes = dict(self.files.a), dict(self.files.b), into, copy.deepcopy(self.files.volumes)
        return c

    def judged(self):
        return judge.judged(self.dir, TESTVM, re.sub(r"-2$", "", self.guest), self.earlier, self.files)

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

    def dumps(self, change, names=("src-dump.json", "dst-dump.json", "layout.json")):
        """CHANGE gets `storage` of each."""
        for n in names:
            self.json(n, lambda v: change(v["storage"]))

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


def swaps(src, dst):
    return several(*(text(f"{w}-state.txt", section("swaps", x)) for w, x in (("src", src), ("dst", dst))))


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


# ---- A btrfs.

SUBS = [  # path, id, read-only, a snapshot of, where the tree shows it; the first three the layout has
    ("@rootfs", 256, False, None, "/"), ("@home", 257, False, None, "/home"), ("@byhand", 258, False, None, None),
    ("@old", 259, False, None, None), ("@rootfs/srv/nested", 260, False, None, "/srv/nested"), ("@rootfs/.snapshots", 261, False, None, "/.snapshots"),
    ("@rootfs/.snapshots/1/snapshot", 262, True, "@rootfs", "/.snapshots/1/snapshot")]
FS, MIB = "cdb2c337-d98b-4f83-bf50-ec8897da2634", 1 << 20
HAND = "mounted, but not by /etc/fstab: /dev/vda3 at /srv/byhand"


def beside(*on):
    """What bko-mondo says of what lies in the top level: its own words, out of its source."""
    text = re.search(r'"(\.  N[^"]*\btop level itself\b[^"]*)"', open(f"{TESTVM}/../mondo/src/layout/btrfs.rs").read())[1]
    return re.sub(r"\\\n\s*", "", text).replace("{}", ", ".join(on))


def btrfs(*plants, kept=True, more=(), what=None, default=256, points=True, said="", lost=""):
    """The / of debian13-4kn as a btrfs, and then PLANTS.  The layout has the first three
    of SUBS, as bko-mondo makes it, or without KEPT two, so that what was in @byhand is in
    a directory; and MORE of them by their paths.  WHAT: the words of btrfs_lost; or SAID,
    what it says beside the list, and LOST, what it ends with."""
    def plant(c):
        mine = [v for v in SUBS if v[0] in ("@rootfs", "@home", *(["@byhand"] if kept else []), *more)]
        file = {"type": "file", "mode": 0o640, "uid": 1, "gid": 4, "mtime": 10**18, "size": 5, "blocks": 0, "sha256": "f", "holes": False, "hole_blocks": 0, "xattrs": {}, "flags": 0, "btrfs": True}
        top = {"type": "dir", "mode": 0o750, "uid": 0, "gid": 0, "mtime": 10**18, "xattrs": {}, "flags": 0}

        def storage(subs, default, hand, layout=False):
            def change(st):
                chosen = ["default_subvol"] if default != 5 and not layout else []
                more_ = [] if layout else ["compress_zstd", *chosen]
                st["btrfs"] = [{"uuid": FS, "devices": ["vda3"], "allocation_profiles": {"data": ["single"]}, "default_subvolume": {"id": default},
                                "subvolumes": [{"id": n, "path": p} if layout and p in ("@rootfs", "@home", "@byhand") else
                                               {"id": n, "gen": n, "path": "<FS_TREE>/" + p, "readonly": ro, "parent_uuid": "x" if of else None} for p, n, ro, of, _ in subs],
                                **({} if layout else {"label": None, "features": ["free_space_tree", "no_holes", *more_], "mounted_subvolumes": [{"target": "/", "subvol": "/@rootfs"}]})}]
                st["disks"][0]["partitions"][2]["content"] = {"type": "btrfs", "uuid": FS, "label": None, "features": [*([] if layout else ["mixed_backref", "big_metadata"]), "no_holes", *more_],
                                                              "compat_ro_features": ["free_space_tree", *([] if layout else ["free_space_tree_valid"])]}
                if not layout:
                    st["disks"][0]["partitions"][2]["mounted_at"] = ["/", "/home", *(["/srv/byhand"] if hand else [])]
                    st["disks"][0]["partitions"][2]["content"].update(num_devices=1, device={"devid": 1, "uuid": "94a415d0-e252-4362-aa38-8b6d9bb369c8" if hand else "8dfcf706-0647-4697-b175-5f5551fcdbe4", "total_bytes": 1 << 33})
                root = next(m for m in st["mounts"] if m["target"] == "/")
                st["mounts"].remove(root)
                for at_, p, n in [("/", "@rootfs", 256), ("/home", "@home", 257), *([("/srv/byhand", "@byhand", 258)] if hand else [])]:
                    options = f"compress=zstd:1,subvolid={n},subvol=/{p}"
                    st["mounts"].append({**root, "target": at_, "fstype": "btrfs", "root": "/" + p, "options": "rw,relatime",
                                         **({"options": "rw,relatime," + options} if layout else {"super_options": "rw," + options})})
                if hand or not layout:      # the layout has it only for what was mounted by hand
                    st["backup_sources"] = [{"path": m["target"], "from": m["target"], "device": m["device"], "fstype": m["fstype"], "source": m["source"],
                                             "subvol": m["root"] if m["fstype"] == "btrfs" else None} for m in st["mounts"]]
            return change
        c.dumps(storage(SUBS, 256, True), ["src-dump.json"])
        c.dumps(storage(mine, default, False), ["dst-dump.json"])
        c.dumps(storage(mine, default, kept, True), ["layout.json"])
        # What unpack.out says of the ext4 has to stay, but it may not excuse a btrfs.
        c.json("layout.json", lambda v: next(o for o in v["mondo"]["open"] if o["code"] == "ext_features").update(paths=["/storage/disks/0/partitions/0/content/block_size"]))
        if points:
            only = "on vda3 only these subvolumes are made: " + ", ".join(f"{v[0]} (ID {v[1]})" for v in mine)
            only += said + ".  Any other one that could be reached from / comes back as a directory with its files, a snapshot as one more copy of them; one that couldn't isn't in the backup" + lost
            c.json("layout.json", lambda v: v["mondo"]["open"].extend([
                {"code": "btrfs_lost", "kind": "left_out", "paths": [f"/storage/btrfs/0/{k}" for k in ("subvolumes", "quota_enabled", "qgroups")], "what": what or only},
                *([] if kept else [{"code": "not_mounted", "kind": "possible", "paths": [], "what": HAND}])]))
        for w in "src", "dst":
            c.text(f"{w}-state.txt", lambda t: t.replace("/ /dev/vda3 ext4 rw,relatime,errors=remount-ro\n",
                "/ /dev/vda3[/@rootfs] btrfs rw,relatime,subvolid=256,subvol=/@rootfs\n").replace("== swaps", "/home /dev/vda3[/@home] btrfs rw,relatime,subvolid=257,subvol=/@home\n== swaps"))
        f = c.files
        f.by_hand, f.sets = {"/srv/byhand": "@byhand"}, {**f.sets, "srv/byhand": {1}, "srv/byhand/file": {1}}

        def side(subs, default, files):
            return {"mounts": {"/": {"type": "btrfs", "subvolume": "@rootfs"}, "/home": {"type": "btrfs", "subvolume": "@home"}, "/boot/efi": {"type": "vfat", "subvolume": None}},
                    "beneath": {"/home": [], "/boot/efi": []}, "packed": [], "grubenv": {"files": {}, "blocks": {"/": None}},
                    "btrfs": {"/": {"uuid": FS, "default": next((p for p, n, *_ in subs if n == default), ""), "files": {".": dict(top), **{x: dict(top if "/" not in x else file) for x in files}},
                                    "subvolumes": {p: {"id": n, "readonly": ro, "snapshot_of": of, "place": at_} for p, n, ro, of, at_ in subs}}}}
        there = [p for p, *_ in mine if p in ("@byhand", "@old")]
        f.volumes = [side(SUBS, 256, ["@byhand", "@byhand/file", "@old", "@old/file"]), side(mine, default, [x for p in there for x in (p, p + "/file")])]
        for rec in f.a, f.b:
            rec["srv/byhand"] = dict(top)
        if not kept:
            f.b["srv/byhand/file"] = dict(file)
        for p in plants:
            p(c)
    return plant


def subs(which, change):
    """CHANGE gets the list of the subvolumes of WHICH: "dst", "src" or "layout"; and as
    volumes.py has them."""
    def plant(c):
        c.dumps(lambda st: change(st["btrfs"][0]["subvolumes"]), [{"layout": "layout.json"}.get(which, f"{which}-dump.json")])
        if which != "layout":
            v = c.files.volumes[which == "dst"]["btrfs"]["/"]["subvolumes"]
            now = [{"id": x["id"], "path": "<FS_TREE>/" + p, "readonly": x["readonly"], "parent_uuid": x["snapshot_of"], "place": x["place"]} for p, x in v.items()]
            change(now)
            v.clear()
            v.update({x["path"].removeprefix("<FS_TREE>/"): {"id": x["id"], "readonly": x["readonly"], "snapshot_of": x["parent_uuid"], "place": x.get("place")} for x in now})
    return plant


def drop(path):
    return lambda v: v.remove(next(x for x in v if x["path"].endswith(path)))


def set_(path, **new):
    return lambda v: next(x for x in v if x["path"].endswith(path)).update(new)


def read(change, side="dst"):
    """CHANGE gets what volumes.py read of that SIDE."""
    return lambda c: change(c.files.volumes[side == "dst"])


def plain(v):
    """A file in the top level of the btrfs, and one in a directory there."""
    file = {**v["@byhand/file"]}
    v.update({"plain": dict(file), "plains": dict(v["@byhand"]), "plains/file": dict(file)})


def numbers(c):
    """The new number of @home in the mounts too, where its IDs are."""
    for n in "dst-dump.json", "layout.json":
        c.text(n, lambda t: t.replace("subvolid=257", "subvolid=300"))
    c.text("dst-state.txt", lambda t: t.replace("subvolid=257", "subvolid=300"))


def env(*lines):
    return ("# GRUB Environment Block\n" + "".join(x + "\n" for x in lines)).ljust(512, "#")


def block(src=None, dst=None, layout=None, point=False):
    """GRUB's own block in the btrfs, as volumes.py read it on both sides, and what the
    LAYOUT has; and a POINT that names it."""
    def plant(c):
        for v, text_ in zip(c.files.volumes, (src, dst)):
            v["grubenv"]["blocks"]["/"] = text_
        for name, some in ("src-dump.json", src and {"next_entry": "1"}), ("dst-dump.json", dst and {}), ("layout.json", layout):
            if some is not None:
                c.disk(lambda p: p[2]["content"].update(grub_env_block=some), name)
        if point:
            c.json("layout.json", lambda v: v["mondo"]["open"].append({"code": "grub_env", "kind": "left_out", "what": "GRUB's own block in the btrfs on vda3 is made empty",
                                                                       "paths": ["/storage/disks/0/partitions/2/content/grub_env_block"]}))
    return btrfs(plant)


def grubenv(p, dst, src=env("saved_entry=0")):
    """Another content of the grubenv P after the restore."""
    def plant(c):
        c.path(p, sha256="planted")
        for v, text_ in zip(c.files.volumes, (src, dst)):
            v["grubenv"]["files"][p] = text_
    return plant


def files(change, side="dst"):
    return read(lambda v: change(v["btrfs"]["/"]["files"]), side)


def small(c):
    """The hundred smallest files that came back as they were: up to 8 KiB."""
    some = [(e["size"], p) for p, e in c.files.a.items() if e["type"] == "file" and e["size"] and c.files.b.get(p, {}).get("sha256") == e["sha256"]]
    return [p for _, p in sorted(some)[:100]]


def compressed(n):
    """btrfs had compressed those, and N of them aren't now."""
    def plant(c):
        some = small(c)
        for v, names in zip(c.files.volumes, (some, some[n:])):
            v["packed"] = names
    return plant


def marked(n):
    """The first N of those files have btrfs's own mark now: tried, and no smaller for it."""
    def plant(c):
        for p in small(c)[:n]:
            c.path(p, btrfs=True, flags=(c.files.b[p].get("flags") or 0) | 0x400)
    return plant


def unpack(old, new):
    return text("restore/unpack.out", lambda t: t.replace(old, new, 1))


def unpacked_all(n=None, flags=None):
    """The N largest files that btrfs had compressed, or all, aren't now; with FLAGS on each."""
    def plant(c):
        src, dst = c.files.volumes
        some = sorted((p for p in src["packed"] if c.files.a[p].get("sha256") == c.files.b.get(p, {}).get("sha256")), key=lambda p: -c.files.a[p]["size"])[:n]
        dst["packed"] = sorted(set(dst["packed"]) - set(some))
        for p in some if flags is not None else ():
            c.path(p, flags=(c.files.b[p].get("flags") or 0) | flags)
    return plant


def unpacked(p):
    """The file P, which btrfs had compressed, isn't now, and all others are as they were."""
    def plant(c):
        src, dst = c.files.volumes
        assert p in src["packed"]
        dst["packed"] = sorted(set(src["packed"]) - {p})
    return plant


def lists(p, like):
    """P as restored, and in Mondo's list, as LIKE is."""
    def plant(c):
        c.files.b[p] = dict(c.files.b[like])
        c.files.sets = {**c.files.sets, p: c.files.sets[like]}
    return plant


def lists_not(p):
    return lambda c: setattr(c.files, "sets", {k: v for k, v in c.files.sets.items() if k != p})


def socket(p, star=True):
    """A socket P, on the source alone and in Mondo's list, that star said it can't store."""
    def plant(c):
        c.path(p, "a", type="socket", mode=0o666, uid=0, gid=0, mtime=1, atime=1, xattrs={})
        c.files.sets = {**c.files.sets, p: {0}}
        c.files.sockets = {p} if star else set()
    return plant


def mended(plant):
    """PLANT in rocky10-old without the one fault that is known of it (WANT), so that it can pass."""
    has = lambda c: {k: v for k, v in c.files.a[RPMDB].items() if k in ("holes", "hole_blocks", "blocks")}
    return several(plant, lambda c: c.path(RPMDB, **has(c)))


def not_as(line):
    """One more line among what unpack says isn't as in the backup."""
    return text("restore/unpack.out", lambda t: re.sub(r"^(Not as in the backup) \((\d+)\):$", lambda m: f"{m[1]} ({int(m[2]) + 1}):\n  {line}", t, count=1, flags=re.M))


def stand_in(p, **new):
    """P of /dev below devtmpfs, as in a maker's image: a file without contents, or a link."""
    return lambda c: c.path(p, "a", **{**c.files.b[p], "type": "file", "size": 0, **new})


def aside(a=0, b=2048, size=None, mapped=((1 << 20, (5 << 19) + 7728 - (1 << 20)),), name=None, back=None, late=False):
    """The file SET_ASIDE as journald leaves one: A blocks of holes on the source, B restored,
    and star's map of it in the set with its data, by default with a hole of 1 MiB.  BACK: the
    map by which the data came back, if by another.  LATE: the source wrote to it since."""
    def plant(c):
        length = size or c.files.a[SET_ASIDE]["size"]
        data = [bytes([i + 1]) * n for i, (_, n) in enumerate(mapped)]

        def digest(places):
            whole = bytearray(length)
            for (at, n), x in zip(places, data):
                whole[at:at + n] = x
            return hashlib.sha256(whole).hexdigest()
        c.path(SET_ASIDE, "a", hole_blocks=a, holes=bool(a), sha256=digest(mapped))
        c.path(SET_ASIDE, hole_blocks=b, holes=bool(b), sha256=digest(back or mapped))
        if late:
            c.path(SET_ASIDE, "a", sha256="later", mtime=c.files.start + 10**9)
        n = c.files.one_set(SET_ASIDE)
        for old in glob.glob(f"{c.dir}/medium/archives/{n}.star*"):
            os.remove(c.own(f"medium/archives/{os.path.basename(old)}"))
        c.own("medium/archives/filelist.0")     # so that the directory is this copy's own
        head = bytearray(512)
        for at, field in (0, b"/" + (name or SET_ASIDE).encode()), (124, b"%011o " % (512 + sum(x for _, x in mapped))), (156, b"S"), (452, b"%011o " % length):
            head[at:at + len(field)] = field
        pairs = b"".join(b"%011o %011o " % x for x in mapped).ljust(512, b"\0")
        with open(f"{c.dir}/medium/archives/{n}.star.gz", "wb") as f:
            f.write(bz2.compress(bytes(head) + pairs + b"".join(data)))
    return plant


def unmounted(at):
    return lambda c: setattr(c.files, "kernels", {k: v for k, v in c.files.kernels.items() if k != at})


def loader(cell):
    """A loader entry that the boot stage wrote anew, with other contents."""
    a, b = cell.files.a, cell.files.b
    return next(p for p in sorted(b) if re.match(r"boot/loader/entries/.*\.conf$", p) and a[p]["sha256"] != b[p]["sha256"])


def on_esp(name, src=None, dst=None):
    """The file NAME in EFI/debian with other contents, there before or after the restore."""
    p = f"{ESP}/debian/{name}"
    return several(*(path(p, side, **new) for side, new in (("a", src), ("b", dst)) if new))


def beside_it(c):
    """Another system's loader on the same ESP, which came back with another date."""
    p = f"{ESP}/other/shimx64.efi"
    c.path(f"{ESP}/other", "a", **c.files.a[f"{ESP}/debian"])
    c.path(f"{ESP}/other", **c.files.a[f"{ESP}/debian"])
    c.path(p, "a", **{**c.files.a[f"{ESP}/debian/shimx64.efi"], "sha256": "other"})
    c.path(p, **{**c.files.a[p], "mtime": c.files.b[f"{ESP}/debian/shimx64.efi"]["mtime"]})


def package_db(**has):
    """`boot.package_db` in the layout and the dumps, each as HAS says, or without it."""
    def change(v, name):
        v["boot"].pop("package_db", None)
        v["boot"] |= {"package_db": has[name]} if name in has else {}
        v["planted"] = 1        # (`text` wants a change)
    return several(*(lambda c, n=n, f=f: c.json(f, lambda v: change(v, n)) for n, f in (("layout", "layout.json"), ("src", "src-dump.json"), ("dst", "dst-dump.json"))))


def packages(c):
    """The same list of packages in the layout and in both dumps."""
    for f in "layout.json", "src-dump.json", "dst-dump.json":
        c.json(f, lambda v: v["boot"].update(packages={"dracut": "1"}))


def on_both(p, like):
    """P on both sides, as LIKE is on the source; without LIKE on neither."""
    def plant(c):
        for side in c.files.a, c.files.b:
            side.pop(p, None)
            side.update({p: dict(c.files.a[like])} if like else {})
    return plant


def stub(c):
    """What grub-install writes in this cell, worked out before anything is planted."""
    return copy.copy(c.files).stub


def fallback(src, *names):
    """EFI/BOOT's grub.cfg is what grub-install writes and was another on the source, the same
    as in EFI/debian, and the loaders NAMES there aren't of this system's packages: on the
    source, or on both sides."""
    def plant(c):
        c.path(f"{ESP}/BOOT/grub.cfg", sha256=stub(c))
        for d in "BOOT", "debian":
            c.path(f"{ESP}/{d}/grub.cfg", "a", sha256="other")
        for n in names:
            for side in ("a",) if src else ("a", "b"):
                c.path(f"{ESP}/BOOT/{n}", side, sha256=f"other {n}")
    return plant


def others(c):
    """The loaders in EFI/BOOT were another system's on the source, and are this one's now."""
    for n in "BOOTX64.EFI", "grubx64.efi", "mmx64.efi":
        c.path(f"{ESP}/BOOT/{n}", "a", sha256=f"other {n}")


def twin(name, **src):
    """Another system with the same signed loaders, in EFI/mx: its file NAME there had SRC on
    the source, and is this system's now."""
    def plant(c):
        for side in c.files.a, c.files.b:
            for p in [p for p in side if p == f"{ESP}/debian" or p.startswith(f"{ESP}/debian/")]:
                side[p.replace(f"{ESP}/debian", f"{ESP}/mx")] = dict(side[p])
        c.path(f"{ESP}/mx/{name}", "a", **src)
        c.path(f"{ESP}/mx/{name}", mtime=1798300000 * 10**9)
    return plant


def on_luks(below):
    """The restored / lies on LUKS: straight on it, or BELOW LVM, as elementary8's.  The grub.cfg
    on the ESP is what grub-install writes without LUKS."""
    def plant(c):
        name, own = ("ubuntu", "dm-0") if below else ("debian", "vda3")
        c.path(f"{ESP}/{name}/grub.cfg", sha256=stub(c), mtime=1798300000 * 10**9)
        c.path(f"{ESP}/{name}/grub.cfg", "a", sha256="older")

        def change(st):
            crypt = {"name": "dm-9", "path": "/dev/dm-9", "kind": "dm", "size_bytes": 1 << 33, "slaves": ["vda2" if below else own], "partitions": [], "content": None,
                     "dm": {"dm_name": "secret", "dm_uuid": "CRYPT-LUKS2-0-secret", "target": "crypt"}}
            if below:
                next(v for v in st["dm_devices"] if v["name"] == own)["slaves"] = ["dm-9"]
            else:
                part = next(v for v in st["disks"][0]["partitions"] if v["name"] == own)
                crypt["content"], part["content"] = part["content"], {"type": "crypto_LUKS", "uuid": "x"}
                next(m for m in st["mounts"] if m["target"] == "/")["device"] = "dm-9"
            st["dm_devices"].append(crypt)
        c.dumps(change, ["dst-dump.json"])
    return plant


def large(size):
    """One more file of SIZE bytes, which came from a set and is packed on both sides."""
    def plant(c):
        for side, v in zip((c.files.a, c.files.b), c.files.volumes):
            side["srv/large"] = {**c.files.a["etc/hostname"], "size": size, "sha256": "large"}
            v["packed"] = [*v["packed"], "srv/large"]
    return plant


def large_big(size):
    """One of Mondo's big files is of SIZE bytes, and is packed on both sides."""
    def plant(c):
        assert BIG[0] in c.files.big
        for side, v in zip(("a", "b"), c.files.volumes):
            c.path(BIG[0], side, size=size)
            v["packed"] = [*v["packed"], BIG[0]]
    return plant


MOD, PC = "boot/grub2/i386-pc/acpi.mod", "boot/grub2/i386-pc"


def by_root(*paths, user="unconfined_u"):
    """PATHS had that user in their SELinux label on the source, as what root installs has."""
    return several(*(path(p, "a", xattrs={"security.selinux": f"{user}:object_r:boot_t:s0\0".encode().hex()}) for p in paths))


def grubs(c):
    """All that GRUB's installer wrote anew with the bytes that it had, as root had it before."""
    some = [p for p, v in c.files.a.items() if re.match(r"boot/grub2/(i386-pc|locale|fonts)/", p) and v["type"] == "file" and v["sha256"] == c.files.b.get(p, {}).get("sha256")]
    assert len(some) == 231 and {MOD, "boot/grub2/locale/de.mo", "boot/grub2/fonts/unicode.pf2"} <= set(some), len(some)
    by_root(*some)(c)


def both(p, like=MOD, **new):
    """P on both sides, as the file LIKE is there but for what is NEW, and root's on the source."""
    def plant(c):
        for side in "a", "b":
            c.path(p, side, **{**getattr(c.files, side)[like], **new})
        by_root(p)(c)
    return plant


def while_unpacking(back):
    """The module MOD has a time from BACK ns before unpack's last word, as if unpack had left
    it without its own and the boot stage hadn't written it."""
    def plant(c):
        at = os.stat(f"{c.dir}/restore/unpack.out").st_mtime_ns - back
        assert c.files.start < at < c.files.b[MOD]["mtime"]
        by_root(MOD)(c)
        c.path(MOD, mtime=at)
    return plant


def by_script(script):
    """GRUB's installer ran through `sh -c SCRIPT`, as load does it with a NILFS2 in the layout."""
    return text("restore/load.log", lambda t: re.sub(r"^(?=chroot \S+ grub2-install --target)", lambda _: f"sh -c '{script}' sh /dev/vda ", t, flags=re.M))


def of_loader(plant):
    return lambda c: plant(loader(c))(c)


NOCOW = 0x800000        # chattr's C
SNAP = "@rootfs/.snapshots/1/snapshot"
GONE, NOPOINT, SUBS_OFF = "is lost", "no open point names what became", "restored subvolumes aren't what the layout says"

SOCK, SET_ASIDE, RPMDB = "srv/planted.sock", "var/log/anaconda/journal.log", "usr/lib/sysimage/rpm/rpmdb.sqlite"
NO_PLACE = "the backup has attributes for it, but it wasn't restored: No such file or directory (os error 2) (set 0)"
A_SOCKET = "it is a socket, which star can't store.  The program that uses it normally makes a new one when it starts (set 0)"
MAYBE = "it is listed, and isn't in the set: it was gone or unreadable when Mondo came to it, or it is a socket, which star can't store (set 0)"
DEV_MAYBE = "a device that was gone when Mondo came to it, or a socket, which star can't store (set 0)"
SV, FU, ZN, RPC, QUEUE = "debian13-sv", "fedora44-uefi", "zorin18", "var/lib/nfs/rpc_pipefs", "dev/mqueue/nilfs-cleanerq-64771"
FE, RPMDB = "fedora44", "usr/lib/sysimage/rpm/rpmdb.sqlite"
KN, ZO, NE, EL, UB, RO = "debian13-4kn", "zorin18-ext4", "neon24", "elementary8", "ubuntu26-uefi", "rocky10-old"
FW = "etc/fwupd/fwupd.conf"
BIG = "srv/awkward/a/big", "srv/awkward/zz/big2"
ENV, ESP = "boot/grub/grubenv", "boot/efi/EFI"
ACL, AN_ACL = "system.posix_acl_access", "0200000001000600ffffffff020006000100000004000400ffffffff10000600ffffffff20000400ffffffff"
ISNT, NOTHING, ENTRIES = "isn't what the layout says", "neither an open point nor a note", "firmware's entries"
CUT = "no whole record of its state"
PACKAGE_DB = "isn't what the source's own files say.*boot.package_db: "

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
    ("a swap in memory, which the layout has too", KN, lambda c: (c.dumps(lambda st: st["swaps"].append(
        {"file": "/dev/zram0", "type": "partition", "size_bytes": 4096, "device": "zram0"}), ["src-dump.json", "dst-dump.json"]),
        c.dumps(lambda st: st["swaps"].append({"file": "/dev/zram0", "type": "partition"}), ["layout.json"])), None, ""),
    ("a swap in memory, which the layout doesn't have", KN, lambda c: c.dumps(lambda st: st["swaps"].append(
        {"file": "/dev/zram0", "type": "partition", "size_bytes": 4096, "device": "zram0"}), ["src-dump.json", "dst-dump.json"]), None, ""),
    ("a swap more", KN, lambda c: c.dumps(lambda st: st["swaps"].append({"file": "/dev/vda4", "type": "partition", "size_bytes": 4096, "device": "vda4"}), ["src-dump.json", "dst-dump.json"]),
     "SILENT", ISNT + ".*swaps: .*2 of them"),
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
    ("a swap in memory, 4 MiB larger now", KN, swaps("/dev/zram0 partition 3899388\n", "/dev/zram0 partition 3903484\n"), None, ""),
    ("a swap in memory, a tenth smaller now", KN, swaps("/dev/zram0 partition 3899388\n", "/dev/zram0 partition 3509449\n"), "COMPARE", "swaps: - .*3899388"),
    ("a swap in memory, and none now", KN, swaps("/dev/zram0 partition 3899388\n", "nothing\n"), "COMPARE", "swaps: - .*3899388"),
    ("a swap on the disk, 4 MiB larger now", KN, swaps("/dev/vda4 partition 3899388\n", "/dev/vda4 partition 3903484\n"), "COMPARE", "swaps: - .*3899388"),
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
    # What star can't store, and what it takes for a hole.
    ("a socket that star refused", RO, mended(socket(SOCK)), None, ""),
    ("a socket that Mondo listed and star didn't refuse", RO, socket(SOCK, star=False), "COMPARE", f"files: missing.*{SOCK}"),
    ("a file that star is said to have refused as a socket", RO, several(lose("etc/hostname"), lambda c: setattr(c.files, "sockets", {"etc/hostname"})), "COMPARE", "files: missing.*etc/hostname"),
    ("unpack.out: a second line for a socket, about its attributes", RO, several(socket(SOCK), not_as(f"/{SOCK}: {NO_PLACE}")), "COMPARE", "unpack.*attributes for it"),
    ("unpack.out: no place for a file's attributes", RO, several(lose("etc/hostname"), not_as(f"/etc/hostname: {NO_PLACE}")), "COMPARE", "unpack.*attributes for it"),
    # What bko-mondo says of it, and what it said until 2026-12-27: a socket was neither.
    ("unpack.out: a socket is called one", RO, mended(several(socket(SOCK), not_as(f"/{SOCK}: {A_SOCKET}"))), None, ""),
    ("unpack.out: a socket is called gone or unreadable", RO, several(socket(SOCK), not_as(f"/{SOCK}: it is listed, and isn't in the set: gone or unreadable at the time (set 0)")),
     "COMPARE", "unpack.*gone or unreadable"),
    ("unpack.out: a socket that star named is called only a possible one", RO, several(socket(SOCK), not_as(f"/{SOCK}: {MAYBE}")), "COMPARE", "unpack.*or it is a socket"),
    ("unpack.out: a socket that star didn't refuse is called one", RO, several(socket(SOCK, star=False), not_as(f"/{SOCK}: {A_SOCKET}")), "COMPARE", "unpack.*it is a socket"),
    ("unpack.out: a file is called a socket", RO, several(lose("etc/hostname"), lambda c: setattr(c.files, "sockets", {"etc/hostname"}), not_as(f"/etc/hostname: {A_SOCKET}")),
     "COMPARE", "unpack.*it is a socket"),
    ("unpack.out: what was gone, or a socket, in a star set", RO, mended(not_as(f"/srv/planted: {MAYBE}")), None, ""),
    ("unpack.out: ... of a file that is there", RO, not_as(f"/etc/hostname: {MAYBE}"), "COMPARE", "unpack.*or it is a socket"),
    ("unpack.out: ... and in an afio set, which can have sockets", KN, not_as(f"/srv/planted: {MAYBE}"), "COMPARE", "unpack.*or it is a socket"),
    ("unpack.out: a device that was gone, or a socket, in a star set", RO, mended(not_as(f"/dev/planted: {DEV_MAYBE}")), None, ""),
    ("unpack.out: ... and in an afio set", KN, not_as(f"/dev/planted: {DEV_MAYBE}"), "COMPARE", "unpack.*or a socket"),
    ("room set aside, which star saved as a hole", RO, mended(aside()), judge.READ, f"files: holes gained.*{SET_ASIDE}: source 0 blocks of holes; archive 2048; restored 2048"),
    ("room set aside, in two places", RO, mended(aside(mapped=((1 << 19, 1 << 20), (1 << 21, (1 << 19) + 7728)))), judge.READ, f"files: holes gained.*{SET_ASIDE}: .*archive 2048; restored 2048"),
    ("room set aside, and the source wrote to the file since", RO, mended(aside(late=True)), judge.READ, f"files: holes gained.*{SET_ASIDE}: .*archive 2048; restored 2048"),
    ("... and what came back isn't what the set has", RO, several(aside(late=True), path(SET_ASIDE, sha256="0" * 64)), "COMPARE", f"files: holes gained.*{SET_ASIDE}"),
    ("... and the hole came back in another place", RO, aside(late=True, back=((0, (5 << 19) + 7728 - (1 << 20)),)), "COMPARE", f"files: holes gained.*{SET_ASIDE}"),
    ("a hole that star's map doesn't have", RO, aside(mapped=((0, (5 << 19) + 7728),)), "COMPARE", "files: holes gained"),
    ("a hole larger than star's map has it", RO, aside(b=2056), "COMPARE", "files: holes gained"),
    ("star's map is of a file of another length", RO, aside(size=8 << 20), "COMPARE", "files: holes gained"),
    ("star's map is of another file", RO, aside(name="var/log/anaconda/planted"), "COMPARE", "files: holes gained"),
    ("holes gained, and the set isn't here", RO, several(aside(), lambda c: os.remove(f"{c.dir}/medium/archives/{c.files.one_set(SET_ASIDE)}.star.gz")), "COMPARE", "files: holes gained"),
    ("holes gained by a file that took less room on the source", RO, several(aside(), path(SET_ASIDE, "a", blocks=8)), "COMPARE", "files: holes gained"),
    # What a maker's image has in /dev, below devtmpfs.
    ("below devtmpfs: a file for /dev/null", RO, mended(stand_in("dev/null")), None, ""),
    ("below devtmpfs: a file for /dev/null with something in it", RO, stand_in("dev/null", size=1), "COMPARE", "files: type.*dev/null"),
    ("below devtmpfs: /dev/null came back as another device", RO, several(stand_in("dev/null"), path("dev/null", rdev=[1, 5])), "COMPARE", "files: type.*dev/null"),
    ("below devtmpfs: a file for another node", RO, stand_in("dev/zero"), "COMPARE", "files: type.*dev/zero"),
    ("below devtmpfs: a file for /dev/null, which Mondo didn't list", RO, several(stand_in("dev/null"), lists_not("dev/null")), "COMPARE", "files: type.*dev/null"),
    ("below devtmpfs: a link for /dev/stdin", RO, mended(stand_in("dev/stdin", type="symlink", target="fd/0")), None, ""),
    ("below devtmpfs: a link for /dev/stdin to another number", RO, stand_in("dev/stdin", type="symlink", target="fd/1"), "COMPARE", "files: symlink target.*dev/stdin"),
    ("below devtmpfs: /dev/stdin came back with another number", RO, several(stand_in("dev/stdin", type="symlink", target="fd/0"), path("dev/stdin", target="/proc/self/fd/1")),
     "COMPARE", "files: symlink target.*dev/stdin"),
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
    # What bko-holt's boot stage writes on the ESP.
    ("ESP: the loaders have another date", KN, several(*(on_esp(n, dst={"mtime": 1798300000 * 10**9}) for n in ("shimx64.efi", "BOOTX64.CSV", "grub.cfg"))), None, ""),
    ("ESP: the source had an older shim than its package", KN, on_esp("shimx64.efi", {"sha256": "older"}), None, ""),
    ("ESP: a loader with other bytes", KN, on_esp("shimx64.efi", dst={"sha256": "planted"}), "COMPARE", "files: content 1 no document names it.*EFI/debian/shimx64.efi"),
    ("ESP: and of the same date", KN, lambda c: on_esp("shimx64.efi", dst={"sha256": "planted", "mtime": c.files.a[f"{ESP}/debian/shimx64.efi"]["mtime"]})(c), "COMPARE", "files: content 1 no document names it.*EFI/debian/shimx64.efi"),
    ("ESP: GRUB in place of shim", KN, lambda c: on_esp("shimx64.efi", dst={"sha256": c.files.b[f"{ESP}/debian/grubx64.efi"]["sha256"]})(c), "COMPARE", "files: content 1 no document names it.*EFI/debian/shimx64.efi"),
    ("ESP: an empty grub.cfg", KN, on_esp("grub.cfg", dst={"sha256": "0", "size": 0}), "COMPARE", "files: content 1 no document names it.*EFI/debian/grub.cfg"),
    ("ESP: a grub.cfg of the same size with other bytes", KN, on_esp("grub.cfg", dst={"sha256": "planted", "mtime": 1798300000 * 10**9}), "COMPARE", "files: content 1 no document names it.*EFI/debian/grub.cfg"),
    ("ESP: a grub.cfg ten times as large", KN, on_esp("grub.cfg", dst={"sha256": "planted", "size": 1200}), "COMPARE", "files: content 1 no document names it.*EFI/debian/grub.cfg"),
    ("ESP: elementary's grub.cfg, which is another one now, with other bytes", EL, path(f"{ESP}/ubuntu/grub.cfg", sha256="planted"), "COMPARE", "files: content 1 no document names it.*EFI/ubuntu/grub.cfg"),
    ("ESP: elementary's grub.cfg for another file system", EL, lambda c: c.dumps(lambda st: st["dm_devices"][0]["content"].update(uuid="another"), ["dst-dump.json"]), "COMPARE", "files: content 1 no document names it.*EFI/ubuntu/grub.cfg"),
    ("ESP: a loader is missing", KN, lose(f"{ESP}/debian/mmx64.efi"), "COMPARE", "files: missing 1 no document names it.*EFI/debian/mmx64.efi"),
    ("ESP: a loader that the source hadn't", KN, lambda c: c.files.a.pop(f"{ESP}/debian/fbx64.efi"), "COMPARE", "files: extra 1 .*EFI/debian/fbx64.efi"),
    ("ESP: a loader's mode", KN, on_esp("shimx64.efi", dst={"mode": 0o777}), "COMPARE", "files: mode 1 no document names it.*EFI/debian/shimx64.efi"),
    ("ESP: another system's loader has another date", KN, beside_it, "COMPARE", "files: mtime 1 no document names it.*EFI/other/shimx64.efi"),
    ("ESP: this system's fallback has another grub.cfg now", KN, fallback(True), None, ""),
    ("ESP: another system's fallback has this one's grub.cfg", KN, fallback(False, "BOOTX64.EFI", "grubx64.efi", "mmx64.efi"), "COMPARE", "files: content 1 no document names it.*EFI/BOOT/grub.cfg"),
    ("ESP: another system's fallback has this one's grub.cfg, and only its GRUB says so", KN, fallback(False, "grubx64.efi"), "COMPARE", "files: content 1 no document names it.*EFI/BOOT/grub.cfg"),
    ("ESP: another system's fallback is this one's now, with the grub.cfg", KN, fallback(True, "BOOTX64.EFI", "grubx64.efi", "mmx64.efi"), "COMPARE", "files: content 4 no document names it.*EFI/BOOT/grub.cfg"),
    ("ESP: a grub.cfg in EFI/BOOT with this one's, and no loader is there", KN, several(fallback(True), *(on_both(f"{ESP}/BOOT/{n}", None) for n in ("BOOTX64.EFI", "grubx64.efi", "mmx64.efi"))),
     "COMPARE", "files: content 1 no document names it.*EFI/BOOT/grub.cfg"),
    ("ESP: another system's fallback has this one's grub.cfg, and had the same loaders", KN, lambda c: (c.path(f"{ESP}/BOOT/grub.cfg", sha256=stub(c)), c.path(f"{ESP}/BOOT/grub.cfg", "a", sha256="other")),
     "COMPARE", "files: content 1 no document names it.*EFI/BOOT/grub.cfg"),
    ("ESP: another system's fallback is this one's now, and has its old grub.cfg", KN, others, "COMPARE", "files: content 3 no document names it.*EFI/BOOT/BOOTX64.EFI"),
    ("ESP: another system's fallback is this one's now, and no grub.cfg is there", KN, several(others, on_both(f"{ESP}/BOOT/grub.cfg", None)), "COMPARE", "files: content 3 no document names it.*EFI/BOOT/BOOTX64.EFI"),
    ("ESP: this system's fallback had the older shim of its own directory", KN, several(*(path(f"{ESP}/{n}", "a", sha256="older") for n in ("BOOT/BOOTX64.EFI", "debian/shimx64.efi"))), None, ""),
    ("ESP: the fallback had an older shim than this system's directory", KN, path(f"{ESP}/BOOT/BOOTX64.EFI", "a", sha256="older"), "COMPARE", "files: content 1 no document names it.*EFI/BOOT/BOOTX64.EFI"),
    ("ESP: another system with the same loaders has this one's grub.cfg", KN, twin("grub.cfg", sha256="other"), "COMPARE", "files: content 1 no document names it.*EFI/mx/grub.cfg"),
    ("ESP: another system with the same GRUB has this one's shim", KN, twin("shimx64.efi", sha256="other"), "COMPARE", "files: content 1 no document names it.*EFI/mx/shimx64.efi"),
    ("ESP: / is on LUKS, and grub.cfg is as without it", KN, on_luks(False), "COMPARE", "files: content 1 no document names it.*EFI/debian/grub.cfg"),
    ("ESP: / is on LVM on LUKS, and grub.cfg is as without it", EL, on_luks(True), "COMPARE", "files: content 1 no document names it.*EFI/ubuntu/grub.cfg"),
    ("ESP: / is on LVM on RAID, and grub.cfg is as without it", EL, lambda c: c.dumps(lambda st: st["dm_devices"][0].update(slaves=["md0"]), ["dst-dump.json"]), "COMPARE", "files: content 1 no document names it.*EFI/ubuntu/grub.cfg"),
    # Whose list of packages it is, which older dumps don't say.
    ("package_db: as the layout says", KN, package_db(layout="dpkg", src="dpkg", dst="dpkg"), None, ""),
    ("package_db: the dumps are older", KN, package_db(layout="dpkg"), None, ""),
    ("package_db: null on the restored system", KN, package_db(layout="dpkg", src="dpkg", dst=None), "SILENT", ISNT + ".*boot.package_db: null and not .dpkg"),
    ("package_db: null on both", KN, package_db(layout="dpkg", src=None, dst=None), "SILENT", ISNT + ".*boot.package_db: null and not .dpkg"),
    ("package_db: another one on the restored system", KN, package_db(layout="dpkg", src="dpkg", dst="rpm"), "SILENT", ISNT + ".*boot.package_db: .rpm. and not .dpkg"),
    ("package_db: another one on both", KN, package_db(layout="dpkg", src="rpm", dst="rpm"), "SILENT", ISNT + ".*boot.package_db: .rpm. and not .dpkg"),
    ("package_db: only the restored system's dump lacks it", KN, package_db(layout="dpkg", src="dpkg"), "SILENT", ISNT + ".*boot.package_db: null and not .dpkg"),
    *((f"package_db: the dumps are older, and the layout has {what}", KN, package_db(layout=value), "SILENT", PACKAGE_DB + f"{re.escape(json.dumps(value))} and not .dpkg")
      for what, value in (("rpm on Debian", "rpm"), ("nonsense", "nonsense"), ("null", None), ("an empty one", ""), ("a list", ["dpkg"]))),
    ("package_db: the dumps are older, and there is a list of packages", KN, several(package_db(layout="dpkg"), packages), "SILENT", PACKAGE_DB + ".*list of packages"),
    ("package_db: the dumps are older, and rpm's database is there too", KN, several(package_db(layout="dpkg"), on_both("var/lib/rpm", "etc")), None, ""),
    ("package_db: the dumps are older, and it is the other database that is there too", KN, several(package_db(layout="rpm"), on_both("var/lib/rpm", "etc")), "SILENT", PACKAGE_DB + ".rpm. and not .dpkg"),
    ("package_db: the dumps are older, and dpkg's database isn't there", KN, several(package_db(layout="dpkg"), on_both("var/lib/dpkg/status", None)), "SILENT", PACKAGE_DB + ".dpkg. and not there"),
    ("package_db: the dumps are older, and the system isn't one that is known", KN, several(package_db(layout="dpkg"), *(lambda c, f=f: c.json(f, lambda v: v["os"].update(id="planted"))
        for f in ("layout.json", "src-dump.json", "dst-dump.json"))), "SILENT", PACKAGE_DB + ".dpkg. and not there"),
    ("package_db: the dumps are older, on Fedora", FE, package_db(layout="rpm"), None, ""),
    ("package_db: the dumps are older, and the layout has dpkg on Fedora", FE, package_db(layout="dpkg"), "SILENT", PACKAGE_DB + ".dpkg. and not .rpm"),
    # What GRUB notes for itself: in grubenv, and from 2.14 on in a btrfs.
    ("grubenv: another content", KN, path(ENV, sha256="planted"), "COMPARE", "files: content.*no document names it.*boot/grub/grubenv"),
    ("grubenv: another entry, on btrfs", KN, btrfs(grubenv(ENV, env("saved_entry=1", "x=y"))), "COMPARE", "files: content.*boot/grub/grubenv .saved_entry: 0 -> 1, x: None -> y"),
    ("grubenv: it isn't there", KN, lose(ENV), "COMPARE", "files: missing.*boot/grub/grubenv"),
    ("grubenv: written on the source after the backup began", KN, lambda c: (c.path(ENV, sha256="planted"), c.path(ENV, "a", mtime=c.files.start + 10**9)), None, ""),
    ("GRUB's block: none on either side", KN, block(), None, ""),
    ("GRUB's block: made empty, as the layout and a point say", KN, block(env("next_entry=1"), env(), {}, True), None, ""),
    ("GRUB's block: made empty, and no point says so", KN, block(env("next_entry=1"), env(), {}), "SILENT", "no open point names what became of GRUB's own block.*vda3: next_entry=1 -> an empty one"),
    ("GRUB's block: the layout has one, and it isn't there", KN, block(env("next_entry=1"), None, {}, True), "SILENT", "GRUB's own block in the btrfs isn't what the layout says.*vda3: none and not an empty one"),
    ("GRUB's block: it is there, and the layout has none", KN, block(env(), env()), "SILENT", "GRUB's own block in the btrfs isn't what the layout says.*vda3: an empty one and not none"),
    ("GRUB's block: it has something that nobody wrote there", KN, block(env(), env("next_entry=2"), {}, True), "SILENT", "GRUB's own block.*vda3: next_entry=2 and not an empty one"),
    ("GRUB's block: lost, and nobody says so", KN, block(env("next_entry=1")), "SILENT", "no open point names what became of GRUB's own block.*vda3: next_entry=1 -> none"),
    ("GRUB's block: nobody looked", KN, btrfs(read(lambda v: v.pop("grubenv"))), "HARNESS", "read nothing of GRUB's grubenv"),
    # btrfs: subvolumes, by their paths.
    ("btrfs: as the layout says", KN, btrfs(), None, ""),
    ("btrfs: what was mounted by hand is a directory", KN, btrfs(kept=False), None, ""),
    ("btrfs: the snapshot is one again", KN, btrfs(more=(SNAP, "@rootfs/.snapshots")), None, ""),
    ("btrfs: no open point", KN, btrfs(points=False), "SILENT", f"{NOPOINT}.*@old {GONE}, and 2 files.*nested {GONE}"),
    ("btrfs: no open point, and Mondo's log lists one", KN, several(btrfs(points=False), lambda c: setattr(c.files, "log_lists", {"@old"})),
     "SILENT", f"{NOPOINT}.*@old {GONE}, and 2 files in it, though Mondo's log lists it;.*nested {GONE}(;|$)"),
    ("btrfs: @home is lost, and the point doesn't name it", KN, btrfs(*(subs(w, drop("@home")) for w in ("layout", "dst"))), "SILENT", f"{NOPOINT}.*@home {GONE}"),
    ("btrfs: @home is lost, and the point names another", KN, btrfs(*(subs(w, drop("@home")) for w in ("layout", "dst")), what="subvolumes: /@home2, x/@home, @home.old"), "SILENT", f"{NOPOINT}.*@home {GONE}"),
    ("btrfs: @home is lost, and the layout has it", KN, btrfs(subs("dst", drop("@home"))), "SILENT", f"{SUBS_OFF}.*@home: the layout has it"),
    ("btrfs: @byhand is lost, and no point names its place", KN, btrfs(lambda c: c.json("layout.json", lambda v: v["mondo"]["open"][-1].update(what="mounted by hand: /dev/vda3 at /srv/byhand2")), kept=False),
     "SILENT", f"{NOPOINT}.*@byhand {GONE}"),
    ("btrfs: a subvolume more than the layout has", KN, btrfs(subs("dst", lambda v: v.append({"id": 270, "path": "<FS_TREE>/@more", "readonly": False, "parent_uuid": None}))),
     "SILENT", f"{SUBS_OFF}.*@more: it is there"),
    ("btrfs: a subvolume more than the source has", KN, btrfs(*(subs(w, lambda v: v.append({"id": 270, "path": "<FS_TREE>/@more", "readonly": False, "parent_uuid": None})) for w in ("layout", "dst")), points=False),
     "SILENT", f"{NOPOINT}.*@more, which the source doesn't have"),
    ("btrfs: a subvolume more than the source has, with the usual points", KN, btrfs(*(subs(w, lambda v: v.append({"id": 270, "path": "<FS_TREE>/@more", "readonly": False, "parent_uuid": None})) for w in ("layout", "dst"))),
     "SILENT", f"{NOPOINT} of these subvolumes\\s+subvolume @more, which the source doesn't have(?!;)"),
    ("btrfs: @home can't be written, with the usual points", KN, btrfs(subs("dst", set_("@home", readonly=True))), "SILENT", f"{NOPOINT} of these subvolumes\\s+subvolume @home: readonly False -> True(?!;)"),
    ("btrfs: @home couldn't be written, with the usual points", KN, btrfs(subs("src", set_("@home", readonly=True))), "SILENT", f"{NOPOINT} of these subvolumes\\s+subvolume @home: readonly True -> False(?!;)"),
    ("btrfs: @home was a snapshot, with the usual points", KN, btrfs(subs("src", set_("@home", parent_uuid="@old"))), "SILENT", f"{NOPOINT} of these subvolumes\\s+subvolume @home: snapshot True -> False(?!;)"),
    ("btrfs: another default subvolume than the layout's", KN, btrfs(lambda c: c.dumps(lambda st: st["btrfs"][0]["default_subvolume"].update(id=257), ["dst-dump.json"]), read(lambda v: v["btrfs"]["/"].update(default="@home"))),
     "SILENT", f"{SUBS_OFF}.*default subvolume is @home and not @rootfs"),
    ("btrfs: the top is the default one, and no point says so", KN, btrfs(default=5), "SILENT", f"{NOPOINT}.*default subvolume: @rootfs -> the top"),
    ("btrfs: the top is the default one, and a point says so", KN, btrfs(lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "btrfs_default", "kind": "guess", "paths": ["/storage/btrfs/0/default_subvolume/id"], "what": "the default subvolume of the btrfs on vda3: the top level (ID 5)"})), default=5), None, ""),
    ("btrfs: @home is the default one, and the point says it is the top", KN, btrfs(lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "btrfs_default", "kind": "guess", "paths": ["/storage/btrfs/0/default_subvolume/id"], "what": "the default subvolume of the btrfs on vda3: the top level (ID 5)"})), default=257), "SILENT", f"{NOPOINT}.*default subvolume: @rootfs -> @home"),
    ("btrfs: @home is the default one, and the point says so", KN, btrfs(lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "btrfs_default", "kind": "guess", "paths": ["/storage/btrfs/0/default_subvolume/id"], "what": "the default subvolume of the btrfs on vda3: @home (ID 257)"})), default=257), None, ""),
    ("btrfs: the snapshot can be written", KN, btrfs(subs("dst", set_("/snapshot", readonly=False)), more=(SNAP, "@rootfs/.snapshots")), "SILENT", f"{SUBS_OFF}.*snapshot: readonly False and not True"),
    ("btrfs: the snapshot is an ordinary subvolume", KN, btrfs(subs("dst", set_("/snapshot", parent_uuid=None)), more=(SNAP, "@rootfs/.snapshots")), "SILENT", f"{SUBS_OFF}.*snapshot: snapshot False and not True"),
    ("btrfs: another number", KN, btrfs(subs("dst", set_("@home", id=300))), "SILENT", f"{SUBS_OFF}.*@home: id 300 and not 257"),
    ("btrfs: another number, and the layout has the source's wrong", KN, btrfs(*(subs(w, set_("@home", id=300)) for w in ("layout", "dst")), points=False), "SILENT", f"{NOPOINT}.*@home: id 257 -> 300"),
    *((f"btrfs: another number, with the usual points, {how}", KN, btrfs(*(subs(w, set_("@home", id=300)) for w in ("layout", "dst")), numbers, said=said), word, says) for how, said, word, says in (
        ("which have the source's", "", "SILENT", f"{NOPOINT} of these subvolumes\\s+subvolume @home: id 257 -> 300(?!;)"), ("which say it of another", ", with new IDs for @home2, @", "SILENT", f"{NOPOINT}.*@home: id 257 -> 300"),
        ("which say so", ", with new IDs for @byhand, @home", None, ""))),
    # What lies in the top level, beside the subvolumes: Mondo never sees it.
    ("btrfs: a file in the top level is lost, and no point says so", KN, btrfs(files(plain, "src")), "COMPARE", "files: missing.*no document names it.*btrfs:/plain, btrfs:/plains, btrfs:/plains/file$"),
    ("btrfs: a file in the top level is lost, and the point says so", KN, btrfs(files(plain, "src"), lost=beside("vda3")), None, ""),
    ("btrfs: a file in the top level is lost, and the point says so of two btrfs", KN, btrfs(files(plain, "src"), lost=beside("vdb1", "vda3")), None, ""),
    *((f"btrfs: a file in the top level is lost, and the point says so of {on} only", KN, btrfs(files(plain, "src"), lost=beside(on)), "COMPARE",
       "files: missing.*no document names it.*btrfs:/plain, btrfs:/plains, btrfs:/plains/file$") for on in ("vdb1", "vda", "vda31")),
    ("btrfs: a file in the top level is lost, and the point says so, but not of files", KN, btrfs(files(plain, "src"), lost=re.sub(r"\bfiles?\b", "what", beside("vda3"))), "COMPARE",
     "files: missing.*no document names it.*btrfs:/plain, btrfs:/plains, btrfs:/plains/file$"),
    ("btrfs: a file in the top level is another, and the point says that such are lost", KN, btrfs(files(plain, "src"), files(plain), files(lambda v: v["plain"].update(sha256="planted")), lost=beside("vda3")),
     "COMPARE", "files: content.*btrfs:/plain$"),
    ("btrfs: a file of @byhand is lost, and the point says that those in the top level are", KN, btrfs(files(lambda v: v.pop("@byhand/file")), lost=beside("vda3")), "COMPARE", "files: missing.*btrfs:/@byhand/file$"),
    ("a file in / is lost", KN, lambda c: c.path("planted", "a", **c.files.a["etc/hostname"]), "COMPARE", "files: missing.* planted$"),
    ("btrfs: /home shows a directory of /", KN, btrfs(read(lambda v: v["mounts"].pop("/home")), read(lambda v: v["btrfs"]["/"]["subvolumes"]["@home"].update(place=None))),
     "SILENT", f"{SUBS_OFF}.*/home: no mount or subvolume and not btrfs @home"),
    ("btrfs: /home shows another subvolume", KN, btrfs(read(lambda v: v["mounts"]["/home"].update(subvolume="@byhand"))), "SILENT", f"{SUBS_OFF}.*/home: btrfs @byhand and not btrfs @home"),
    ("btrfs: /home shows another subvolume when it runs", KN, btrfs(text("dst-state.txt", lambda t: t.replace("subvolid=257,subvol=/@home", "subvolid=258,subvol=/@byhand"))), "COMPARE", "mounts: .*@byhand"),
    ("btrfs: a file below the mount point of /home", KN, btrfs(read(lambda v: v["beneath"]["/home"].append("user/file"))), "COMPARE", "restored below a mount point.*/home user/file"),
    ("btrfs: a file of the source below the mount point of /home", KN, btrfs(read(lambda v: v["beneath"]["/home"].append("user/file"), "src")), "COMPARE", "below a mount point on the source.*/home user/file"),
    ("btrfs: @byhand is empty", KN, btrfs(files(lambda v: v.pop("@byhand/file"))), "COMPARE", "files: missing.*btrfs:/@byhand/file"),
    ("btrfs: @byhand is empty, and its file in the directory", KN, btrfs(files(lambda v: v.pop("@byhand/file")), lambda c: c.path("srv/byhand/file", **c.files.volumes[0]["btrfs"]["/"]["files"]["@byhand/file"])),
     "COMPARE", "files: (missing.*btrfs:/@byhand/file|extra.*srv/byhand/file)"),
    ("btrfs: a file of @byhand has other contents", KN, btrfs(files(lambda v: v["@byhand/file"].update(sha256="0"))), "COMPARE", "files: content.*btrfs:/@byhand/file"),
    ("btrfs: a file of @byhand has another owner", KN, btrfs(files(lambda v: v["@byhand/file"].update(uid=0))), "COMPARE", "files: owner.*btrfs:/@byhand/file"),
    ("btrfs: the directory for @byhand is without its file", KN, btrfs(lose("srv/byhand/file"), kept=False), "COMPARE", "files: missing.*srv/byhand/file"),
    ("btrfs: a file at the top, which nothing mounts", KN, btrfs(files(lambda v: v.update({"stray": v["@byhand/file"]}))), "COMPARE", "files: extra.*btrfs:/stray"),
    ("btrfs: the top has another mode", KN, btrfs(files(lambda v: v["."].update(mode=0o700))), "COMPARE", r"files: mode.*btrfs:/\."),
    ("btrfs: the top has another time", KN, btrfs(files(lambda v: v["."].update(mtime=5 * 10**17))), None, ""),
    ("btrfs: /srv/byhand has another time", KN, btrfs(path("srv/byhand", mtime=5 * 10**17)), None, ""),
    ("btrfs: /srv/byhand has another mode", KN, btrfs(path("srv/byhand", mode=0o700)), "COMPARE", "files: mode.*srv/byhand"),
    ("btrfs: 2 of 100 files aren't compressed", KN, btrfs(compressed(2)), None, ""),
    ("btrfs: 3 of 100 files aren't compressed, and have btrfs's mark", KN, btrfs(compressed(3), marked(3)), None, ""),
    ("btrfs: 6 of 100 files aren't compressed, and 3 have btrfs's mark", KN, btrfs(compressed(6), marked(3)), "COMPARE", "files: compression lost 3"),
    ("btrfs: the source isn't mounted elsewhere, the restored one lacks /home", KN, btrfs(lambda c: c.disk(lambda p: p[2].update(mounted_at=["/"]))), "SILENT", NOTHING + ".*mounted_at -/home"),
    ("btrfs: the device's number", KN, btrfs(lambda c: c.disk(lambda p: p[2]["content"]["device"].update(devid=2))), "SILENT", NOTHING + ".*content.device.devid"),
    ("btrfs: the restored device has no UUID", KN, btrfs(lambda c: c.disk(lambda p: p[2]["content"]["device"].update(uuid=None))), "SILENT", NOTHING + ".*content.device.uuid"),
    ("btrfs: 3 of 100 files aren't compressed", KN, btrfs(compressed(3)), "COMPARE", "files: compression lost 3"),
    ("btrfs: chattr's C is there, and wasn't", KN, btrfs(path("etc/hostname", flags=NOCOW)), "COMPARE", "files: inode flags.*etc/hostname"),
    ("btrfs: chattr's C is lost", KN, btrfs(path("etc/hostname", "a", flags=NOCOW)), None, ""),
    ("btrfs: the compression property is lost", KN, btrfs(path("etc/hostname", "a", xattrs={"btrfs.compression": "7a737464"})), "COMPARE", "files: other-xattr.*etc/hostname"),
    ("btrfs: a preallocated file isn't", KN, btrfs(path("etc/services", "a", btrfs=True, flags=NOCOW), path("etc/services", btrfs=True, blocks=0)), "COMPARE", "files: allocation lost.*etc/services"),
    ("btrfs: the dump and volumes.py disagree", KN, btrfs(read(lambda v: v["btrfs"]["/"]["subvolumes"].pop("@old"), "src")), judge.HARNESS, "the source: @old"),
    ("btrfs: they disagree on the default one", KN, btrfs(read(lambda v: v["btrfs"]["/"].update(default="@home"))), judge.HARNESS, "the restored system: the default one"),
    ("btrfs: nothing of volumes.py of the restored disks", KN, btrfs(lambda c: c.files.volumes.__setitem__(1, None)), judge.HARNESS, "not both sides"),
    ("btrfs: a label is lost, and a note names it", KN, btrfs(lambda c: c.dumps(lambda st: st["btrfs"][0].update(label="data"), ["src-dump.json"])), None, ""),
    ("btrfs: a label is lost, and no note names it", KN, btrfs(lambda c: c.dumps(lambda st: st["btrfs"][0].update(label="data"), ["src-dump.json"]), notes(lambda n: [] if n["code"] == "no_label" else [n])),
     "SILENT", NOTHING + r".*btrfs\.0\.label"),
    ("btrfs: other profiles", KN, btrfs(lambda c: c.dumps(lambda st: st["btrfs"][0].update(allocation_profiles={"data": ["dup"]}), ["dst-dump.json"])), "SILENT", ISNT + ".*allocation_profiles"),
    *((f"btrfs: a feature that no record of Mondo's has, {how}", KN, btrfs(lambda c: c.dumps(lambda st: (st["btrfs"][0]["features"].append("block_group_tree"),
        st["disks"][0]["partitions"][2]["content"]["compat_ro_features"].append("block_group_tree")), ["src-dump.json"]), *point), word, says) for how, point, word, says in (
        ("and a point says so", [lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
            {"code": "btrfs_features", "kind": "guess", "paths": ["/storage/disks/0/partitions/2/content/compat_ro_features"], "what": "features"}))], None, ""),
        ("and none says so", [], "SILENT", NOTHING + ".*btrfs.0.features -block_group_tree.*compat_ro_features -block_group_tree"))),
    ("btrfs: the layout mounts another subvolume at /srv/byhand", KN, btrfs(lambda c: c.dumps(lambda st: st["mounts"][-1].update(root="/@home"), ["layout.json"])),
     "SILENT", "mounts another subvolume.*/srv/byhand: @home and not @byhand"),
    ("btrfs: the layout mounts something that nobody had mounted", KN, btrfs(lambda c: c.dumps(lambda st: st["mounts"].append({**st["mounts"][-1], "target": "/srv/more"}), ["layout.json"])), "SILENT", ISNT + ".*mounts"),
    ("a NILFS2's checkpoints, and there is no NILFS2", KN, lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "nilfs2_checkpoints", "kind": "left_out", "paths": [], "what": "the checkpoints and snapshots of the NILFS2 on vda3"})), "COMPARE", "open point nilfs2_checkpoints"),
    ("a NILFS2's checkpoints, of another partition", KN, lambda c: (c.dumps(lambda st: st["disks"][0]["partitions"][2].update(content={"type": "nilfs2", "uuid": FS, "label": None})), c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "nilfs2_checkpoints", "kind": "loss", "paths": [], "what": "the checkpoints and snapshots of the NILFS2 on vda1"}))), "COMPARE", "open point nilfs2_checkpoints"),
    ("a NILFS2's checkpoints", KN, lambda c: (c.dumps(lambda st: st["disks"][0]["partitions"][2].update(content={"type": "nilfs2", "uuid": FS, "label": None})), c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "nilfs2_checkpoints", "kind": "left_out", "paths": [], "what": "the checkpoints and snapshots of the NILFS2 on vda3"}))), None, ""),
    ("btrfs: a feature that the layout has is missing", KN, btrfs(lambda c: c.disk(lambda p: p[2]["content"].update(features=["mixed_backref"]))), "SILENT", ISNT + ".*features"),
    ("btrfs: a feature that only the kernel says", KN, btrfs(lambda c: c.dumps(lambda st: st["btrfs"][0]["features"].append("raid56"), ["dst-dump.json"]), lambda c: c.json("layout.json", lambda v: v["mondo"]["open"].append(
        {"code": "btrfs_features", "kind": "guess", "paths": ["/storage/disks/0/partitions/2/content/features"], "what": "features"}))), "SILENT", NOTHING + ".*btrfs.0.features .raid56"),
    ("btrfs: a feature that the layout doesn't have", KN, btrfs(lambda c: c.disk(lambda p: p[2]["content"]["features"].append("raid56"))), "SILENT", ISNT + ".*features.*raid56"),
    ("btrfs: a read-only feature that the layout has is missing", KN, btrfs(lambda c: c.disk(lambda p: p[2]["content"].update(compat_ro_features=["free_space_tree_valid"]))), "SILENT", ISNT + ".*compat_ro_features"),
    ("unpack.out: another end", KN, text("restore/unpack.out", lambda t: t.replace("Finished, but", "Stopped, and")), "COMPARE", "its last line"),
    # ---- The cells of stage 3: what the documents name, and faults beside it.
    ("rpc_pipefs: an entry that the document doesn't name", FU, lists(f"{RPC}/nfs/clnt1", f"{RPC}/nfs"), "COMPARE", "files: extra 1 no document.*rpc_pipefs/nfs/clnt1$"),
    ("rpc_pipefs: a file with something in it", FU, path(f"{RPC}/gssd/clntXX/info", size=5), "COMPARE", "files: extra 1 no document.*clntXX/info$"),
    ("rpc_pipefs: a file instead of the FIFO", FU, path(f"{RPC}/gssd/clntXX/gssd", type="file", size=0), "COMPARE", "files: extra 1 no document.*clntXX/gssd$"),
    ("rpc_pipefs: an entry that Mondo's list lacks", FU, lists_not(f"{RPC}/nfsd"), "COMPARE", "files: extra 1 no document.*rpc_pipefs/nfsd$"),
    ("rpc_pipefs: the log has no such mount", FU, unmounted(RPC), "COMPARE", "files: extra 12 no document"),
    ("rpc_pipefs: the log has no such mount, and the time", FU, unmounted(RPC), "COMPARE", "files: mtime .dirs. 1 no document.*rpc_pipefs$"),
    ("rpc_pipefs: another label than the mount's", FU, label(RPC, "etc_t"), "COMPARE", "files: selinux .*no document.*rpc_pipefs"),
    ("rpc_pipefs: a time after the backup began", FU, path(RPC, mtime=2 * 10**18), "COMPARE", "files: mtime .dirs. 1 no document.*rpc_pipefs$"),
    ("rpc_pipefs: the directory's mode", FU, path(RPC, mode=0o700), "COMPARE", "files: mode.*rpc_pipefs"),
    ("the directory beside rpc_pipefs has another time", FU, path("var/lib/nfs", mtime=10**18), "COMPARE", "files: mtime .dirs. 1 no document.*var/lib/nfs$"),
    ("boot stage: another type on a loader entry", FU, of_loader(lambda p: label(p, "etc_t")), "COMPARE", "files: selinux 1 no document.*loader/entries"),
    ("boot stage: another user on a loader entry", FU, of_loader(lambda p: xattr(p, "security.selinux", b"user_u:object_r:boot_t:s0\0".hex())), "COMPARE", "files: selinux 1 no document.*loader/entries"),
    ("boot stage: another user on a loader entry that it left as it was", FU, of_loader(lambda p: lambda c: c.path(p, sha256=c.files.a[p]["sha256"])), "COMPARE", "files: selinux 1 no document.*loader/entries"),
    ("boot stage: the policy's user on another file of /boot", FU, lambda c: label(next(p for p in sorted(c.files.b) if p.startswith("boot/config-")), "boot_t")(c), "COMPARE", "files: selinux 1 no document.*boot/config-"),
    ("boot stage: root's files that GRUB's installer wrote anew", FE, grubs, None, ""),
    ("boot stage: root's core.img, which GRUB's installer makes", FE, both(f"{PC}/core.img"), None, ""),
    ("boot stage: a module that GRUB's installer left as it was", FE, several(by_root(MOD), lambda c: c.path(MOD, mtime=c.files.a[MOD]["mtime"])), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with a time from before the backup", FE, several(by_root(MOD), lambda c: c.path(MOD, mtime=c.files.start - 1)), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with a time from just after the backup began", FE, several(by_root(MOD), lambda c: c.path(MOD, mtime=c.files.start + 1)), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with a time from while unpack ran", FE, while_unpacking(30 * 10**9), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with the time of unpack's end", FE, while_unpacking(0), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module written after bko-holt's log", FE, several(by_root(MOD), lambda c: c.path(MOD, mtime=c.files.b["var/log/bko-holt/load.log"]["mtime"] + 1)), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module that the source wrote after the backup began", FE, several(by_root(MOD), lambda c: c.path(MOD, "a", mtime=c.files.start + 1)), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with other bytes than the source's", FE, several(by_root(MOD), path(MOD, "a", sha256="planted")), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module with other bytes than the package's", FE, both(MOD, sha256="planted"), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module of another SELinux user on the source", FE, by_root(MOD, user="staff_u"), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module that isn't the policy's user's", FE, several(by_root(MOD), xattr(MOD, "security.selinux", b"user_u:object_r:boot_t:s0\0".hex())), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module that is root's now, and was the policy's", FE, xattr(MOD, "security.selinux", b"unconfined_u:object_r:boot_t:s0\0".hex()), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module of another type", FE, several(by_root(MOD), label(MOD, "etc_t")), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a module without a label", FE, several(by_root(MOD), xattr(MOD, "security.selinux", None)), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: the log has no run of GRUB's installer", FE, several(grubs, text("restore/load.log", lambda t: t.replace("grub2-install --target", "planted --target"))), "COMPARE", "files: selinux 231 no document"),
    ("boot stage: GRUB's installer ran through load's script for NILFS2", FE, several(grubs, by_script(r"d=$1; shift; tr -d '\'' \n'\''; exec \"$@\"")), None, ""),
    ("boot stage: the log only has a note of GRUB's installer", FE, several(by_root(MOD), text("restore/load.log", lambda t: re.sub(r"^(?=chroot \S+ grub2-install --target)", "# ", t, flags=re.M))), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: GRUB's installer ran for another platform", FE, several(by_root(MOD), text("restore/load.log", lambda t: t.replace("--target=i386-pc", "--target=x86_64-efi"))), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: a file beside the modules that GRUB doesn't have", FE, both(f"{PC}/planted.mod"), "COMPARE", "files: selinux 1 no document.*planted.mod$"),
    ("boot stage: a font that GRUB doesn't have", FE, both("boot/grub2/fonts/planted.pf2"), "COMPARE", "files: selinux 1 no document.*planted.pf2$"),
    ("boot stage: a module in a directory below", FE, both(f"{PC}/planted/acpi.mod"), "COMPARE", "files: selinux 1 no document.*planted/acpi.mod$"),
    ("boot stage: a link beside the modules", FE, both(MOD, type="symlink"), "COMPARE", "files: selinux 1 no document.*acpi.mod$"),
    ("boot stage: the modules' directory", FE, by_root(PC), "COMPARE", "files: selinux 1 no document.*i386-pc$"),
    *((f"boot stage: {n}, which GRUB's installer doesn't write", FE, both(f"boot/grub2/{n}"), "COMPARE", f"files: selinux 1 no document.*{n}$") for n in ("grub.cfg", "grubenv", "device.map", "user.cfg")),
    ("FAT: another attribute", FU, unpack("/boot/efi/EFI: security.selinux: Not", "/boot/efi/EFI: user.planted: Not"), "COMPARE", "unpack 1 .*user.planted: Not supported"),
    ("FAT: another error", FU, unpack("/boot/efi/EFI: security.selinux: Not supported (os error 95)", "/boot/efi/EFI: security.selinux: Permission denied (os error 13)"), "COMPARE", "unpack 1 .*Permission denied"),
    ("FAT: the same of a file that isn't on a FAT", FU, unpack("/boot/efi/EFI: security.selinux", "/boot/grub2: security.selinux"), "COMPARE", "unpack 1 .*security.selinux: Not supported.*boot/grub2"),
    ("FAT: Mondo's list has another label", FU, listed("xattr", "boot/efi/EFI", lambda r: r.replace(b"dosfs_t".hex(), b"etc_t\0\0".hex())), "COMPARE", "unpack 1 .*security.selinux: Not supported.*boot/efi/EFI$"),
    ("mqueue: the queue of another device", ZN, several(lists("dev/mqueue/nilfs-cleanerq-64772", QUEUE), lose(QUEUE)), "COMPARE", "files: extra 1 no document.*cleanerq-64772$"),
    ("mqueue: another queue", ZN, lists("dev/mqueue/planted", QUEUE), "COMPARE", "files: extra 1 no document.*mqueue/planted$"),
    ("mqueue: a queue of another size", ZN, path(QUEUE, size=81), "COMPARE", "files: extra 1 no document.*cleanerq-64771$"),
    ("mqueue: the log has no such mount", ZN, unmounted("dev/mqueue"), "COMPARE", "files: extra 1 no document.*cleanerq-64771$"),
    ("tmpfiles: the directory wasn't changed while Mondo ran", ZN, before("var/cache/man/cs"), "COMPARE", "files: extra 1 no document.*man/cs/index.db$"),
    ("tmpfiles: a file that Mondo's list lacks", ZN, lists_not("var/cache/man/cs/index.db"), "COMPARE", "files: extra 1 no document.*man/cs/index.db$"),
    ("tmpfiles: a file is missing there", ZN, lose("var/cache/man/de/index.db"), "COMPARE", "files: missing 1 no document.*man/de/index.db$"),
    ("compression: nothing is, and each file has btrfs's mark", SV, unpacked_all(flags=0x400), "COMPARE", "files: compression lost"),
    ("compression: the 600 largest aren't", SV, unpacked_all(600), "COMPARE", "files: compression lost 600"),
    ("compression: the 600 largest aren't, and have btrfs's mark", SV, unpacked_all(600, 0x400), "COMPARE", "files: compression lost 600"),
    ("compression: the largest isn't", SV, unpacked_all(1), None, ""),
    ("compression: the largest isn't, and has btrfs's mark", SV, unpacked_all(1, 0x400), None, ""),
    ("compression: the 3 largest aren't", SV, unpacked_all(3), None, ""),
    ("compression: the 4 largest aren't", SV, unpacked_all(4), "COMPARE", "files: compression lost 4 "),
    ("compression: the only big file of Mondo's that was isn't", FE, unpacked(RPMDB), "COMPARE", "files: compression lost 1 .*rpmdb.sqlite$"),
    ("compression: the only big file of Mondo's that was isn't, of 3.9 GB more", FE, several(large(3_900_000_000), unpacked(RPMDB)), "COMPARE", "files: compression lost 1 .*rpmdb.sqlite$"),
    ("compression: a big file of Mondo's isn't, beside a larger one that is", FE, several(large_big(4_000_000_000), unpacked(RPMDB)), "COMPARE", "files: compression lost 1 .*rpmdb.sqlite$"),
    ("compression: the largest that isn't Mondo's big file isn't", FE, lambda c: unpacked(max(set(c.files.volumes[0]["packed"]) - c.files.big, key=lambda p: c.files.a[p]["size"]))(c), None, ""),
]
# Of `judge.py layouts`: the name, what `boot` has in the older layout and in the newer one,
# and the first line that it must say.
LAYOUTS = [
    ("the same", {}, {}, "the same, but for the mondo block$"),
    ("package_db is new", {}, {"package_db": "dpkg"}, "the same, but for .*boot.package_db, which the older one doesn't have: dpkg$"),
    ("package_db is new, rpm", {}, {"package_db": "rpm"}, "the same, but for .*boot.package_db, which the older one doesn't have: rpm$"),
    ("package_db is new, and something else is another", {}, {"package_db": "dpkg", "planted": 1}, "boot.planted: not there -> 1$"),
    ("package_db is new, and there is a list of packages", {"packages": {}}, {"packages": {}, "package_db": "dpkg"}, "boot.package_db: not there -> .dpkg.$"),
    ("package_db is new, and the list of packages is null", {"packages": None}, {"packages": None, "package_db": "dpkg"}, "boot.package_db: not there -> .dpkg.$"),
    ("package_db is new, and the list of packages is gone", {"packages": {}}, {"package_db": "dpkg"}, "boot.packages: {} -> not there$"),
    ("package_db is new, and null", {}, {"package_db": None}, "boot.package_db: not there -> null$"),
    ("package_db is new, and no package manager", {}, {"package_db": "planted"}, "boot.package_db: not there -> .planted.$"),
    ("package_db was null", {"package_db": None}, {"package_db": "dpkg"}, "boot.package_db: null -> .dpkg.$"),
    ("package_db was null, and is gone", {"package_db": None}, {}, "boot.package_db: null -> not there$"),
    ("package_db is another", {"package_db": "rpm"}, {"package_db": "dpkg"}, "boot.package_db: .rpm. -> .dpkg.$"),
    ("package_db is gone", {"package_db": "dpkg"}, {}, "boot.package_db: .dpkg. -> not there$"),
    ("a key is null, and wasn't there", {}, {"planted": None}, "boot.planted: not there -> null$"),
    ("a key was null, and isn't there", {"planted": {"x": [{"y": None}]}}, {"planted": {"x": [{}]}}, "boot.planted.x.0.y: null -> not there$"),
    ("a list has null at its end", {"planted": [1]}, {"planted": [1, None]}, "boot.planted: 1 of them -> 2 of them$"),
    ("a list had null at its end", {"planted": [None]}, {"planted": []}, "boot.planted: 1 of them -> 0 of them$"),
    ("a list in another order", {"planted": [1, 2]}, {"planted": [2, 1]}, "boot.planted.0: 1 -> 2$"),
    ("true is 1", {"planted": True}, {"planted": 1}, "boot.planted: true -> 1$"),
    ("0 is false, in a list", {"planted": [0]}, {"planted": [False]}, "boot.planted.0: 0 -> false$"),
    ("1 is 1.0", {"planted": 1}, {"planted": 1.0}, "boot.planted: 1 -> 1.0$"),
    ("an empty list is an empty object", {"planted": []}, {"planted": {}}, r"boot.planted: \[\] -> {}$"),
]


def layouts(kept):
    """Each of LAYOUTS with the layout of KEPT: whether it is right, its name, what was said."""
    with tempfile.TemporaryDirectory() as d, open(f"{kept}/layout.json") as f:
        layout = json.load(f)
        layout["boot"].pop("package_db", None)
        for name, old, new, says in LAYOUTS:
            for n, has in ("old", old), ("new", new):
                with open(f"{d}/{n}", "w") as f:
                    json.dump({**layout, "boot": {**layout["boot"], **has}, "mondo": {"of": n}}, f)
            said = io.StringIO()
            with contextlib.redirect_stdout(said):
                other = judge.layouts(f"{d}/old", f"{d}/new")
            line = said.getvalue().split("\n")[0]
            yield bool(re.match(says, line)) and other == (not says.startswith("the same")), f"two layouts: {name}", [[line]]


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
        want, bad = {**WANT, **WANT3}[guest], run(None)
        told(len(bad) == len(want) and all(any(r[0] == w and re.search(s, row(r)) for r in bad) for w, s in want),
             "the kept cell: " + (", ".join(s for _, s in want) if want else "PASS"), bad)
        want = AS_READ.get(guest, [])
        told(len(read) == len(want) and all(any(re.search(s, r) for r in read) for s in want), f"the kept cell: {len(want)} as Mondo read it", [read])
    if first and guest == KN:
        known = re.findall(r'^    \("([^"]+)", "[^"]+", Family::(\w+), "', open(f"{TESTVM}/../mondo/src/layout/refuse.rs").read(), re.M)
        told(known and dict(known) == judge.FAMILY, "the families of the systems are those of refuse.rs", [known])
        for each in layouts(kept.kept):
            told(*each)
    for name, _, plant, word, says in (PLANTS[i] for i in plants):
        bad = run(plant)
        if word == judge.READ:
            told(not bad and any(re.search(says, r) for r in read), name, bad or [["passes, but not as Mondo read it", *read]])
            continue
        told(not bad if word is None else any(r[0] == word and re.search(says, row(r)) for r in bad), name, bad)
    return out


def stamps(records):
    return {p: (s.st_mtime_ns, s.st_size) for guest in [*WANT, *WANT3] for d, _, names in os.walk(f"{records}/{guest}") for p in (f"{d}/{n}" for n in names) for s in [os.lstat(p)]}


def main(records, sub="", pattern=""):
    want = WANT3 if os.path.exists(f"{records}/fedora44-uefi/{sub}") else WANT
    jobs, t0, before = [], time.time(), stamps(records)
    assert len({p[0] for p in PLANTS}) == len(PLANTS)
    for guest in want:
        plants = [i for i, p in enumerate(PLANTS) if p[1] == guest and re.search(pattern, p[0])]
        if plants or not pattern and (want is WANT3 or os.path.exists(f"{records}/{guest}/{sub}")):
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
