"""The strict comparison before the first boot: bs1-manifest --strict, the
restored tree against the baseline with nothing excused that a boot may
change, and the snapshot's own nodes (rustic-bko ls --json --long) telling
what came back wrong from what changed on the running source; and
bs1-restore's step, the whole script run against fakes (test_bs1_load_wipes'):
a check, unless --strict-note; and bs1-verify's, which fails on what that found
restored wrong.  Made-up manifests, listings and trees: no
root, no VM."""

import base64
import contextlib
import datetime
import io
import json
import os
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_load_wipes as lw  # noqa: E402  (its root guard, and bs1-restore against fakes)
import test_bs1_manifest as T  # noqa: E402  (its loader)

BS1 = lw.BS1
M = T.load("bs1_manifest_under_test_strict", BS1 / "bs1-manifest")

LABEL = "security.selinux"
FILE, DIR, LINK = "0o100644", "0o40755", "0o120777"
S = 10**9
DUMPED = 1_790_000_000                                                  # the dump's time, in s
OLD, NEW = (DUMPED - 86400) * S + 123456789, (DUMPED + 90) * S + 5      # before it, and as the backup read the file
TYPES = {stat.S_IFREG: ("file", 0), stat.S_IFDIR: ("dir", 1 << 31), stat.S_IFLNK: ("symlink", 1 << 27), stat.S_IFCHR: ("chardev", 1 << 26 | 1 << 21)}


def row(mode=FILE, uid=0, gid=0, size=4, mtime=OLD, extra=None, links="-", **attrs):
    """A manifest's fields after the path: a regular file's, unless MODE says
    otherwise.  ATTRS: its attributes."""
    reg = stat.S_ISREG(int(mode, 8))
    x = ",".join(f"{k}={base64.b64encode(v).decode()}" for k, v in sorted(attrs.items())) or "-"
    return [mode, str(uid), str(gid), str(size), str(mtime), extra or ("aa" if reg else "-"), x] + ([links, "0x80000"] if reg else [])


def when(ns, east=0):
    """A time as rustic-bko writes it, EAST minutes east of UTC."""
    t = datetime.datetime.fromtimestamp(ns // S + east * 60, datetime.timezone.utc)
    frac = f"{ns % S:09d}".rstrip("0")
    return (t.strftime("%Y-%m-%dT%H:%M:%S") + (f".{frac}" if frac else "")
            + (f"{'+' if east > 0 else '-'}{abs(east) // 60:02d}:{abs(east) % 60:02d}" if east else "Z"))


def node(path, r, ctime=OLD, **over):
    """The snapshot's node of an entry with the row R, last changed at CTIME."""
    mode = int(r[0], 8)
    typ, go = TYPES[stat.S_IFMT(mode)]
    go |= mode & 0o777 | (mode & 0o4000 and 1 << 23) | (mode & 0o2000 and 1 << 22) | (mode & 0o1000 and 1 << 20)
    n = {"path": path, "type": typ, "mode": go, "mtime": when(int(r[4])), "atime": when(OLD), "ctime": when(ctime), "uid": int(r[1]), "gid": int(r[2]),
         "user": "root", "inode": 7, "device_id": 1, "links": int(r[7]) if len(r) > 7 and r[7] != "-" else 1}
    if typ == "file" and r[3] != "0":
        n["size"] = int(r[3])                               # a 0 is left out
    if typ == "symlink":
        n["linktarget"] = r[5]
    if typ == "chardev":
        n["device"] = os.makedev(*map(int, r[5].split(":")[1:]))
    if r[6] != "-":
        n["extended_attributes"] = [dict(zip(("name", "value"), x.partition("=")[::2])) for x in r[6].split(",")]
    return {**n, **over}


def listing(some):
    return "[" + ",".join(json.dumps(n, separators=(",", ":")) for n in some) + "]\n"


BASE = {d: row(DIR) for d in ("etc", "var", "var/lib", "var/lib/x", "var/log", "home", "boot")}


class Case(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def strict(self, old, new, snap, late=(), text=None, without=(), layout=None):
        """strict() of two trees' ROWS by path, with SNAP's as the snapshot's,
        those in LATE changed since the dump; TEXT in place of the listing."""
        for name, rows in (("a.tsv", old), ("b.tsv", new)):
            (self.t / name).write_text("".join("\t".join([p, *map(M.field, r)]) + "\n" for p, r in sorted({**BASE, **rows}.items())))
        if text is None:
            text = listing(node(p, r, NEW if p in late else OLD) for p, r in sorted({**BASE, **snap}.items()))
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = M.strict(str(self.t / "a.tsv"), str(self.t / "b.tsv"), {"generated": when(DUMPED * S), **(layout or {})}, without, io.StringIO(text))
        return rc, out.getvalue()

    def finds(self, *lines, **kw):
        """LINES are the differences, all of them."""
        rc, out = self.strict(**kw)
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.splitlines()[-len(lines) - 1:], [f"differences: {len(lines)}", *lines], out)
        return out

    def passes(self, *said, **kw):
        rc, out = self.strict(**kw)
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines()[-1], "differences: 0", out)
        for s in said:
            self.assertIn(s, out)
        return out


# Where the comparison after the boot excuses a path or used to, and not.
PATHS = ["var/lib/x/secret", "var/log/x", "home/m/.config/x", "root/.cache/x", "etc/cups/cupsd.conf", "boot/grub/grub.cfg", "etc/machine-id", "usr/bin/x"]
WAS = dict(mode="0o104750", uid=1000, gid=100, **{LABEL: b"system_u:object_r:var_t:s0\0", "user.x": b"1"})
CHANGES = [(dict(mode="0o100750"), "mode 0o104750 -> 0o100750"), (dict(uid=0), "uid 1000 -> 0"), (dict(gid=0), "gid 100 -> 0"), (dict(size=5), "size 4 -> 5"),
           (dict(mtime=OLD + 1), f"mtime {OLD} -> {OLD + 1}"), ({"user.x": b"2"}, "user.x b'1' -> b'2'"),
           ({LABEL: b"unlabeled\0"}, f"{LABEL} b'system_u:object_r:var_t:s0\\x00' -> b'unlabeled\\x00'")]


class Strict(Case):
    def test_as_it_was(self):
        tree = {**{p: row(**WAS) for p in PATHS}, "etc/l": row(LINK, extra="a b\tc", size=5), "null": row("0o20666", size=0, extra="dev:1:3"), "tmp": row("0o41777")}
        self.passes(old=tree, new=tree, snap=tree)

    def test_came_back_wrong(self):
        for change, said in CHANGES:
            for p in PATHS:
                with self.subTest(path=p, change=change):
                    was = {p: row(**WAS)}
                    self.finds(f"restored wrong: {p} ({said})", old=was, new={p: row(**{**WAS, **change})}, snap=was)

    def test_came_back_wrong_after_a_change_on_the_source(self):
        p = PATHS[0]
        self.finds(f"restored wrong: {p} (uid 1000 -> 0, 33 in the snapshot)", old={p: row(**WAS)}, new={p: row(**{**WAS, "uid": 0})},
                   snap={p: row(**{**WAS, "uid": 33})}, late=[p])

    def test_changed_on_the_running_source(self):
        p, was = PATHS[0], row(**WAS)
        for change, said in [*CHANGES, (dict(extra="bb"), "content aa -> bb")]:
            with self.subTest(change=change):
                now = {p: row(**{**WAS, **change})}
                self.passes(f"restored as backed up: 1 ({p})\n", old={p: was}, new=now, snap=now, late=[p])
                # Its times say it hadn't: the backup has it wrong.
                self.finds(f"backed up wrong: {p} ({said})", old={p: was}, new=now, snap=now)

    def test_a_hash_by_its_first_digits(self):
        a, b = "0123456789ab" + "0" * 52, "ba9876543210" + "0" * 52
        self.finds("backed up wrong: x (content 0123456789ab -> ba9876543210)", old={"x": row(extra=a)}, new={"x": row(extra=b)}, snap={"x": row()})

    def test_changed_metadata_is_named_first(self):
        logs = {f"var/log/{i:02d}": row() for i in range(12)}
        now = {**{p: row(size=9, mtime=NEW) for p in logs}, "var/zz": row(uid=5)}
        self.passes(": 13 (var/zz, var/log/00, var/log/01, ", "var/log/08, ...)\n", old={**logs, "var/zz": row()}, new=now, snap=now, late=list(now))

    def test_bytes_stored_through_a_mapping(self):
        # Its page was dirty since before the dump, so they gave no new time.
        p = "var/lib/x/db-shm"
        for age, rc in ((40, 0), (90, 1)):
            text = listing([node("var/lib/x", row(DIR)), node(p, row(), (DUMPED - age) * S)])
            got, out = self.strict(old={p: row()}, new={p: row(extra="bb")}, snap={}, text=text)
            self.assertEqual(got, rc, out)

    def test_a_file_that_grew_as_it_was_read(self):
        # The node has the size it began with; what was read came back.
        p = "var/log/x"
        kw = dict(old={p: row()}, new={p: row(size=9, mtime=NEW)}, snap={p: row(size=6, mtime=NEW)})
        self.passes(f": 1 ({p})\n", **kw, late=[p])

    def test_came_or_went(self):
        d, f = "var/lib/x", "var/lib/x/f"
        # A directory moved there has new times itself, what is in it hasn't;
        # and the one it is in changed when f went.
        moved = {f"{d}/new": row(DIR), f"{d}/new/a": row(), f"{d}/new/b": row(DIR), f"{d}/new/b/c": row()}
        self.passes(": 5 (", old={f: row()}, new=moved, snap=moved, late=[d, f"{d}/new"])
        self.finds(f"backed up wrong: {f} (not in the baseline)", old={}, new={f: row()}, snap={f: row()})
        self.finds(f"backed up wrong: {f} (missing)", old={f: row()}, new={}, snap={})
        self.finds(f"restored wrong: {f} (missing, though the snapshot has it)", old={f: row()}, new={}, snap={f: row()}, late=[d])
        self.finds(f"restored wrong: {f} (not in the baseline, nor in the snapshot)", old={}, new={f: row()}, snap={}, late=[d])
        # The root has no node to say whether it changed.
        self.passes(": 1 (f)\n", old={}, new={"f": row()}, snap={"f": row()}, late=["f"])
        self.finds("not told apart: f (missing)", old={"f": row()}, new={}, snap={})

    def test_what_came_is_held_to_its_node(self):
        """It has no row in the baseline, so the snapshot's node is all that
        says how it was: a restore that got it wrong isn't a source's change."""
        d, p = "var/lib/x", "var/lib/x/new"
        self.passes(": 1 (", old={}, new={p: row(**WAS)}, snap={p: row(**WAS)}, late=[p])
        for change, said in CHANGES:
            k, was, _, now = [x.strip() for x in said.replace(" -> ", " | -> | ").replace(" ", "|", 1).split("|")]
            with self.subTest(change=change):
                # A size too, where the file didn't change as it was read.
                late = [d] if k == "size" else [p]
                self.finds(f"restored wrong: {p} (not in the baseline; {k} {was} in the snapshot, {now} restored)",
                           old={}, new={p: row(**{**WAS, **change})}, snap={p: row(**WAS)}, late=late)
        self.finds(f"restored wrong: {p} (not in the baseline; mode 0o100600 in the snapshot, 0o100644 restored; uid 1000 in the snapshot, 0 restored; "
                   f"{LABEL} b'a' in the snapshot, (none) restored)", old={}, new={p: row()}, snap={p: row("0o100600", uid=1000, **{LABEL: b"a"})}, late=[p])
        self.finds(f"restored wrong: {p} (not in the baseline; user.x (none) in the snapshot, b'1' restored)",
                   old={}, new={p: row(**{"user.x": b"1"})}, snap={p: row()}, late=[p])
        # One that grew as it was read has the size before in its node.
        self.passes(": 1 (", old={}, new={p: row(size=9)}, snap={p: row(size=6)}, late=[p])
        self.finds(f"restored wrong: {p} (not in the baseline; type symlink in the snapshot, file restored)",
                   old={}, new={p: row()}, snap={p: row(LINK, extra="a", size=1)}, late=[p])
        a, b = (row(LINK, extra=x, size=1) for x in "ab")
        self.finds(f"restored wrong: {p} (not in the baseline; content a in the snapshot, b restored)", old={}, new={p: b}, snap={p: a}, late=[p])
        a, b = (row("0o20666", size=0, extra=f"dev:1:{x}") for x in "35")
        self.finds(f"restored wrong: {p} (not in the baseline; content dev:1:3 in the snapshot, dev:1:5 restored)", old={}, new={p: b}, snap={p: a}, late=[p])
        self.finds(f"restored wrong: {p} (not in the baseline; mode 0o40700 in the snapshot, 0o40755 restored)",
                   old={}, new={p: row(DIR, size=80)}, snap={p: row("0o40700", size=4096)}, late=[p])

    def test_what_a_node_of_what_came_cant_say(self):
        """What isn't compared of an entry both sides have isn't of this one."""
        # The compression a restore gives a file with the compress flag.
        p = "home/m/new"
        squeezed = row(**{M.BTRFS_COMPRESSION: b"zstd"})
        squeezed[8] = "0x4"
        self.passes(": 1 (", old={}, new={p: squeezed}, snap={p: row()}, late=[p])
        # A FAT's modes, FreeBSD's names of its attributes, an ostree's links.
        lay = {"storage": {"fstab": [{"file": "/boot/efi", "type": "vfat"}]}}
        esp = {"boot/efi": row(DIR)}
        self.passes(": 1 (", old=esp, new={**esp, "boot/efi/x": row("0o100700", uid=7)}, snap={**esp, "boot/efi/x": row()}, late=["boot/efi/x"], layout=lay)
        self.finds(f"restored wrong: boot/efi/x (not in the baseline; mtime {OLD} in the snapshot, {OLD + S} restored)",
                   old=esp, new={**esp, "boot/efi/x": row(mtime=OLD + S)}, snap={**esp, "boot/efi/x": row()}, late=["boot/efi/x"], layout=lay)
        bsd = {M.FREEBSD_SOURCE: row()}
        self.passes(": 1 (", old=bsd, new={**bsd, p: row(**{"user.x": b"1"})}, snap={**bsd, p: row(**{"user.y": b"1"})}, late=[p])
        o = "ostree/repo/objects/aa/new.file"
        self.passes(": 1 (", old={}, new={o: row(links="2")}, snap={o: row(links="1")}, late=[o])

    def test_directories_links_and_devices(self):
        d = "home/m"
        self.finds(f"restored wrong: {d} (mode 0o40700 -> 0o40755; uid 1000 -> 0; mtime {OLD} -> {NEW})",
                   old={d: row("0o40700", uid=1000)}, new={d: row(DIR, mtime=NEW)}, snap={d: row("0o40700", uid=1000)})
        # A directory's size says how big it has ever been.
        self.passes(old={d: row(DIR, size=4096)}, new={d: row(DIR, size=80)}, snap={})
        a, b = row(LINK, extra="a", size=1), row(LINK, extra="b", size=1)
        self.finds("restored wrong: etc/l (content a -> b)", old={"etc/l": a}, new={"etc/l": b}, snap={"etc/l": a})
        self.passes(old={"etc/l": a}, new={"etc/l": b}, snap={"etc/l": b}, late=["etc/l"])
        self.finds("restored wrong: etc/l (type symlink -> file)", old={"etc/l": a}, new={"etc/l": row()}, snap={"etc/l": a})
        n = row("0o20666", size=0, extra="dev:1:3")
        self.finds("restored wrong: null (content dev:1:3 -> dev:1:5)", old={"null": n}, new={"null": row("0o20666", size=0, extra="dev:1:5")}, snap={"null": n})

    def test_an_attribute_lost(self):
        p, cap = "usr/bin/ping", {"security.capability": b"\1\2"}
        lost = f"{p} (security.capability b'\\x01\\x02' -> (none))"
        self.finds(f"restored wrong: {lost}", old={p: row(**cap)}, new={p: row()}, snap={p: row(**cap)})
        self.finds(f"backed up wrong: {lost}", old={p: row(**cap)}, new={p: row()}, snap={p: row()})

    def test_what_a_side_couldnt_read(self):
        p, label = "srv/x", {LABEL: b"a\0"}
        self.finds(f"backed up wrong: {p} (content unreadable:5 -> aa)", old={p: row(extra="unreadable:5")}, new={p: row()}, snap={p: row()})
        lost = row(**label)
        lost[6] = "unreadable:5"
        self.finds(f"restored wrong: {p} ({LABEL} b'a\\x00' -> (none); unreadable:5 (none) -> (none))",
                   old={p: row(**label)}, new={p: lost}, snap={p: row(**label)})

    def test_times_at_the_epoch(self):
        # An ostree object's mtime is 0.
        p = "ostree/repo/objects/aa/b.file"
        self.finds(f"restored wrong: {p} (mtime 0 -> {NEW})", old={p: row(mtime=0)}, new={p: row(mtime=NEW)}, snap={p: row(mtime=0)})

    def test_link_counts_under_ostree(self):
        p = "ostree/repo/objects/aa/b.file"
        self.finds(f"restored wrong: {p} (links 3 -> 1)", old={p: row(links="3")}, new={p: row(links="1")}, snap={p: row(links="3")})
        self.passes(old={p: row(links="3")}, new={p: row(links="2")}, snap={p: row(links="2")}, late=[p])

    def test_without(self):
        why = [("run/bko-be", "a mount point"), ("save/work/", "scratch")]
        old = {"save/work": row(DIR), "save/work/x": row()}
        self.passes("\nleft out: run/bko-be (2 paths): a mount point\n", "\nleft out: save/work/ (1 paths): scratch\n",
                    old=old, new={"save/work": row(DIR), "run/bko-be": row(DIR), "run/bko-be/x": row(DIR)}, snap={}, without=why)
        # With the slash, not the directory itself; and never one whose name
        # only begins so.
        self.finds("restored wrong: run/bko-be2 (not in the baseline, nor in the snapshot)", "restored wrong: save/work (mode 0o40755 -> 0o40700)",
                   old=old, new={"save/work": row("0o40700"), "run/bko-be2": row()}, snap=old, without=why)

    def test_a_fats_modes_are_its_mounts(self):
        esp, f = "boot/efi", "boot/efi/EFI/x.efi"
        was = {esp: row("0o40700", mtime=NEW, **{LABEL: b"x"}), f: row("0o100700", **{LABEL: b"dosfs_t"})}
        for storage in ({"backup_sources": [{"path": "/", "fstype": "ext4"}, {"path": "/boot/efi", "fstype": "vfat"}], "fstab": [{"file": "/etc", "type": "vfat"}]},
                        {"fstab": [{"file": "/", "type": "ufs"}, {"file": "/boot/efi", "type": "msdosfs"}]}):    # FreeBSD's dump
            kw = dict(old=was, snap=was, layout={"storage": storage})
            with self.subTest(storage=storage):
                # The root's time is nowhere on it.
                self.passes("\nleft out: modes, owners and attributes on the FAT at boot/efi: ", new={esp: row(DIR, mtime=0), f: row(uid=7)}, **kw)
                self.finds(f"restored wrong: {f} (mtime {OLD} -> {OLD + 2 * S})", new={esp: row(DIR), f: row(mtime=OLD + 2 * S)}, **kw)
        self.finds(f"restored wrong: {esp} (mode 0o40700 -> 0o40755; mtime {NEW} -> 0; {LABEL} b'x' -> (none))", old=was, new={**was, esp: row(DIR, mtime=0)}, snap=was)

    def test_what_the_kernel_writes_in_place(self):
        lay = {"storage": {"swaps": [{"file": "/dev/dm-1", "type": "partition"}, {"file": "/swap/file", "type": "file"}]}}
        kw = dict(old={"swap/file": row("0o100600")}, snap={"swap/file": row("0o100600")}, layout=lay)
        self.passes("\nleft out: the content of swap/file: ", new={"swap/file": row("0o100600", extra="bb")}, **kw)
        self.finds("restored wrong: swap/file (mode 0o100600 -> 0o100644)", new={"swap/file": row(extra="bb")}, **kw)
        # FreeBSD's journal on a UFS: 132 MB, its mtime newfs's (15.1's and
        # 15.2's rehearsals: other bytes each time, the same mtime).
        j, bsd = {".sujournal": row("0o100400")}, {M.FREEBSD_SOURCE: row()}
        now = {".sujournal": row("0o100400", extra="bb")}
        self.passes("\nleft out: the content of .sujournal: ", old={**bsd, **j}, new={**bsd, **now}, snap={**bsd, **j})
        self.finds("backed up wrong: .sujournal (content aa -> bb)", old=j, new=now, snap=j)
        # load leaves the backup's out: the new one has newfs's time and size,
        # but still its mode, and no other file on FreeBSD may differ so.
        fresh = {".sujournal": row("0o100400", size=9, mtime=NEW, extra="bb")}
        self.passes("\nleft out: the time and size of .sujournal: ", old={**bsd, **j}, new={**bsd, **fresh}, snap={**bsd, **j})
        self.finds("restored wrong: .sujournal (mode 0o100400 -> 0o100644)", old={**bsd, **j}, new={**bsd, ".sujournal": row(size=9, mtime=NEW, extra="bb")}, snap={**bsd, **j})
        self.finds(f"restored wrong: sujournal (mtime {OLD} -> {NEW})", old={**bsd, "sujournal": row()}, new={**bsd, "sujournal": row(mtime=NEW)}, snap={**bsd, "sujournal": row()})

    def test_a_directory_with_two_paths(self):
        # The walk lists it at the one it met first, which can be the other.
        old = {"a": row(DIR), "a/f": row(), "b": row(DIR, extra="alias:a")}
        new = {"b": row(DIR), "b/f": row(), "a": row(DIR, extra="alias:b")}
        self.passes("\nleft out: 2 paths under a directory with two paths", old=old, new=new, snap={**old, "b/f": row()})

    def test_btrfs_compression_gained(self):
        # The flag without the property, as no restore can make it again.
        was, now = row(), row(**{M.BTRFS_COMPRESSION: b"zstd"})
        was[8] = now[8] = f"{M.FS_COMPR_FL:#x}"
        self.passes("\nleft out: the btrfs.compression that 1 files with the compress flag gained", old={"usr/x": was}, new={"usr/x": now}, snap={"usr/x": was})
        was[8] = "0x0"
        self.finds("restored wrong: usr/x (btrfs.compression (none) -> b'zstd')", old={"usr/x": was}, new={"usr/x": now}, snap={"usr/x": was})

    def test_steamos_marks(self):
        # What an origin names on the restored disk is load's boot stage's to
        # mend; its bytes come back.
        steam, p = {M.STEAMOS_SOURCE: row()}, "var/lib/overlays/etc/upper/x"
        was = row(**{M.OVL_ORIGIN: b"own", M.OVL_MARK: b"lower"})
        kw = dict(old={**steam, p: was}, snap={**steam, p: row(**{M.OVL_ORIGIN: b"own"})})
        self.passes(f"\nleft out: {M.OVL_MARK}, ", new={**steam, p: row(**{M.OVL_ORIGIN: b"own", M.OVL_MARK: b"unknown"})}, **kw)
        self.finds(f"restored wrong: {p} ({M.OVL_ORIGIN} b'own' -> b'other')", new={**steam, p: row(**{M.OVL_ORIGIN: b"other", M.OVL_MARK: b"unknown"})}, **kw)

    def test_freebsds_attributes(self):
        # Its rows name them as the nodes don't.
        bsd = {M.FREEBSD_SOURCE: row()}
        kw = dict(old={**bsd, "x": row(**{"bsd.flags": b"0x800"})}, new={**bsd, "x": row()}, snap={**bsd, "x": row()})
        self.finds("not told apart: x (bsd.flags b'0x800' -> (none))", **kw)
        self.passes(": 1 (x)\n", **kw, late=["x"])
        self.finds("restored wrong: x (uid 0 -> 5)", old={**bsd, "x": row()}, new={**bsd, "x": row(uid=5)}, snap={**bsd, "x": row()})

    def test_a_baseline_without_attributes(self):
        old = {**{p: r[:6] for p, r in BASE.items()}, "x": row()[:6]}
        x = {"x": row(**{"user.x": b"1"})}
        self.passes("\nxattrs: this baseline has none, so they weren't compared\n", old=old, new=x, snap=x)

    def test_a_listing_cut_short(self):
        p, q = "etc/a", "var/lib/x/q"
        kw = dict(old={p: row(), q: row()}, new={p: row(uid=5), q: row(uid=5)}, snap={})
        whole = listing([node(p, row()), node(q, row())])
        cut = whole[:whole.index(',{"path"') + 9]
        self.finds(f"restored wrong: {p} (uid 0 -> 5)", f"not told apart: {q} (uid 0 -> 5)", **kw, text=cut)
        for text in ("", "[", "[\n", "error: no such snapshot\n"):
            with self.subTest(text=text):
                out = self.finds(f"not told apart: {p} (uid 0 -> 5)", f"not told apart: {q} (uid 0 -> 5)", **kw, text=text)
                self.assertIn("\nthe snapshot's listing can't be read whole (it ends early)\n", out)
        # Came, with the directory it is in not listed any more.
        self.finds("not told apart: var/lib/x/new (not in the baseline)", old={}, new={"var/lib/x/new": row()}, snap={},
                   text=listing([node("var/lib/x/new", row())])[:-2])
        # It isn't needed where nothing differs.
        self.passes(old={p: row()}, new={p: row()}, snap={}, text="")

    def test_a_layout_without_its_time(self):
        p = "etc/a"
        kw = dict(old={p: row()}, layout={"generated": None})
        self.finds(f"not told apart: {p} (uid 0 -> 5)", new={p: row(uid=5)}, snap={p: row(uid=5)}, **kw)
        self.finds(f"restored wrong: {p} (uid 0 -> 5)", new={p: row(uid=5)}, snap={p: row()}, **kw)


class Listing(unittest.TestCase):
    def test_times(self):
        for s, ns in (("2001-09-09T01:46:40Z", 10**18), ("2001-09-09T01:46:40.123456789Z", 10**18 + 123456789), ("2001-09-09T03:46:40.5+02:00", 10**18 + 5 * 10**8),
                      ("2001-09-08T20:16:40-05:30", 10**18), ("1970-01-01T00:00:00Z", 0), ("1969-12-31T23:59:59.75Z", -S // 4),
                      (None, None), ("", None), ("never", None)):
            with self.subTest(time=s):
                self.assertEqual(M.node_time(s), ns)

    def test_nodes_from_pieces(self):
        # A read ends anywhere: in a name, a number, an escape.
        want = [{"path": p, "size": n} for n, p in enumerate(["a", 'b"]},{[', "c\\", "d\n\t", "\u00e9\U0001f9a6", "", "e" * 3000])]
        for text in (json.dumps(want) + "\n", json.dumps(want, separators=(",", ":"), ensure_ascii=False), json.dumps(want, indent=1)):
            for n in (1, 2, 7, 1 << 20):
                src = io.StringIO(text)
                self.assertEqual(list(M.nodes(type("Pieces", (), {"read": lambda self, _, n=n, src=src: src.read(n)})())), want)
        self.assertEqual(list(M.nodes(io.StringIO("[]\n"))), [])
        with self.assertRaises(ValueError):
            list(M.nodes(io.StringIO('[{"path":"a"},')))

    def test_what_a_node_has(self):
        for mode in (0o100644, 0o104755, 0o102755, 0o100000, 0o41777, 0o42775, 0o120777, 0o20666):
            r = row(oct(mode), extra={stat.S_IFLNK: "x", stat.S_IFCHR: "dev:1:3"}.get(stat.S_IFMT(mode)))
            self.assertEqual(M.in_node(node("p", r), "mode"), oct(mode))
        n = {"path": "p", "type": "file", "mtime": "1970-01-01T00:00:00Z"}
        got = {k: M.in_node(n, k) for k in ("type", "mode", "uid", "size", "mtime", "links", "content", "user.x")}
        self.assertEqual(got, {"type": "file", "mode": "0o100000", "uid": "?", "size": "0", "mtime": "0", "links": "?", "content": "?", "user.x": None})
        # A target that isn't UTF-8 comes in base64 too.
        n = node("p", row(LINK, extra="x"), linktarget="x\ufffd", linktarget_raw=base64.b64encode(b"x\xff").decode())
        self.assertEqual(M.in_node(n, "content"), "x\udcff")


RAN = "comparing the restored tree with the baseline, before its first boot"
SAID = "the strict comparison, before the first boot: "


class Restore(lw.LoadWipes):
    """bs1-restore, whole: the strict comparison after its diff has passed and
    before load's boot stage.  The restored tree is a directory here."""

    def setUp(self):
        super().setUp()
        t, self.tree = self.t, self.t / "tree"
        self.secret = self.tree / "var/lib/x/secret"
        self.secret.parent.mkdir(parents=True)
        self.secret.write_text("s")
        for p in (self.here / "bs1-restore", t / "fake" / "findmnt"):
            text = p.read_text()
            self.assertIn("/mnt/bko-target", text)
            lw.exe(p, text.replace("/mnt/bko-target", str(self.tree)))
        # Python logs each run of bs1-manifest, whose listing rustic-bko has;
        # not every Mac has a timeout.
        (t / "fake/python3").unlink()
        lw.exe(t / "fake/python3", f"""#!/bin/sh
case $1 in *bs1-manifest) echo "$*" | sed 's,^[^ ]*/,,' >>"$T/calls" ;; esac
exec "{sys.executable}" "$@"
""")
        lw.exe(t / "fake/timeout", '#!/bin/sh\nshift\nexec "$@"\n')
        diff = '  *" diff "*)'
        self.assertEqual(lw.FAKE_RUSTIC.count(diff), 1)
        lw.exe(self.here / "bin" / lw.RUSTIC, lw.FAKE_RUSTIC.replace(diff, f'  *" ls "*) cat "$T/ls.json"; echo "rustic-bko grumbles" >&2; exit "$(cat "$T/ls.rc")" ;;\n{diff} [ ! -e "$T/diff.txt" ] || exec cat "$T/diff.txt";'))
        (t / "ls.rc").write_text("0\n")
        # macOS's Python has no os.listxattr: no attributes there.
        text, main = (BS1 / "bs1-manifest").read_text(), '\n\nif __name__ == "__main__":\n'
        self.assertEqual(text.count(main), 1)
        lw.exe(self.here / "bs1-manifest", text.replace(main, '\n\nif not hasattr(os, "listxattr"):\n    def xattrs(path):\n        return "-"\n' + main))
        for f in ("ostree_paths.py", "holttest1d/judge.py"):
            shutil.copy(BS1.parent.parent / f, self.here)
        self.baseline = self.run_dir / "baseline" / "manifest.tsv"
        self.baseline.parent.mkdir()
        self.list(self.manifest(self.baseline))

    def manifest(self, out):
        """The tree's manifest as it is now, into OUT, and its rows."""
        with contextlib.nullcontext() if hasattr(os, "listxattr") else mock.patch.object(M, "xattrs", lambda path: "-"):
            M.write(str(self.tree), str(out))
        return M.read(str(out))[0]

    def list(self, rows, ctime=OLD):
        """ROWS for the snapshot's listing, last changed at CTIME (OLD:
        before the time of the run's layout, 2026-12-14T10:00:00Z)."""
        (self.t / "ls.json").write_text(listing(node(p, r, ctime) for p, r in rows.items()))

    def closed(self):
        return [i for i, c in enumerate(self.calls) if c.startswith("bko-holt ") and "--through close --commit" in c]

    def goes_on(self, said, *opts):
        r = self.restore(*opts)
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn(SAID + said, self.log)
        # bs1-verify reads it there, whatever it was.
        self.assertTrue((self.attempt / "strict.txt").read_text().splitlines(True)[-1].startswith(SAID + said))
        self.assertIn("RESULT: PASS", self.log)
        self.assertNotIn("FAIL", self.log)
        self.assertTrue(self.closed() and (self.attempt / "RESTORED").exists())

    def stops(self, said):
        r = self.restore()
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertIn(f'STOPPED during "{RAN}": {SAID}{said}', self.log)
        self.assertIn(f'RESULT: FAIL during "{RAN}"; the internal disk has been wiped', self.log)
        self.assertEqual(self.closed(), [])

    def test_as_it_was(self):
        self.goes_on("no differences\n")
        self.assertIn("\ndifferences: 0\n", (self.attempt / "strict.txt").read_text())
        self.assertFalse((self.attempt / "manifest-restored.tsv").exists(), "kept for nothing")
        # A listing nothing needed isn't read, and rustic-bko's word of that is no matter.
        self.assertNotIn("rustic-bko grumbles", self.log)
        # The tree is read while its mounts are noatime (else load's boot
        # stage has each atime to put back), and all of it before that stage.
        at = [next(i for i, c in enumerate(self.calls) if c.startswith(what)) for what in
              (f"mount -o remount,noatime {self.tree}", f"bs1-manifest {self.tree} ", f"mount -o remount,atime,relatime {self.tree}", "bs1-manifest --strict ")]
        self.assertEqual(at, sorted(at))
        self.assertLess(at[-1], self.closed()[0])

    def test_a_difference_is_a_note_when_asked(self):
        self.secret.chmod(0o666)
        note = "1 differences (strict.txt, manifest-restored.tsv); a note, which stops nothing\n"
        self.goes_on(note, "--strict-note")
        self.assertIn(" --strict-note: the strict comparison before the first boot is a note for this restore", self.log)
        self.assertIn("\nrestored wrong: var/lib/x/secret (mode ", self.log)
        self.assertTrue((self.attempt / "manifest-restored.tsv").stat().st_size)
        # And again at the end, which the driver shows.
        self.assertIn(SAID + note, "\n".join(self.log.splitlines()[-4:]))

    def test_a_difference_stops_it(self):
        self.secret.chmod(0o666)
        self.stops("1 differences (strict.txt, manifest-restored.tsv)\n")
        self.assertIn("\nrestored wrong: var/lib/x/secret (mode ", self.log)
        self.assertNotIn("--strict-note: ", self.log)
        # What verify and bs1-list take for a restore that ended isn't there.
        self.assertFalse((self.attempt / "RESTORED").exists())

    def test_what_it_says_when_it_stops(self):
        """In the 30 lines that phase2 shows: what is left, where to look, and
        load's own command that lets go of the disk, as it can be typed."""
        self.secret.chmod(0o666)
        self.stops("1 differences (")
        end = "\n".join(self.log.splitlines()[-30:])
        for said in ("the files are restored, but not the boot loader: don't boot this system", f"look at {self.attempt}: strict.txt",
                     f"BS1_STRICT_NOTE=1 backshot1 --on TESTBED phase2 {lw.RUN}, with this restore's other options"):
            self.assertIn(said, end)
        cmd = shlex.split(re.search(r" first let go of the disk, here as root: (.*)$", end, re.M)[1])
        ran = next(shlex.split(c) for c in self.calls if c.startswith("bko-holt load ") and "--through restore --commit" in c)
        self.assertEqual(cmd[1:], ran[1:-3] + ["--only", "close", "--commit"])
        self.assertTrue(os.access(cmd[0], os.X_OK), cmd[0])

    def test_what_the_running_source_changed_is_no_difference(self):
        self.secret.chmod(0o600)
        self.list(self.manifest(self.t / "now.tsv"), M.node_time("2026-12-14T10:01:30Z"))
        self.goes_on("no differences\n")
        self.assertIn("restored as backed up: 1 (var/lib/x/secret)\n", self.log)

    def test_a_second_boot_environments_mount_points(self):
        run = self.tree / "run"
        run.mkdir()
        self.list(self.manifest(self.baseline))
        was = run.stat()
        (run / "bko-be/old").mkdir(parents=True)
        os.utime(run, ns=(was.st_atime_ns, was.st_mtime_ns))        # load makes them before the restore, which puts /run's times back
        (self.t / "diff.txt").write_text('+    "run/bko-be"\n+    "run/bko-be/old"\nDirs    : 9 =, 2 +, 0 -, 0 M, 0 U\n')
        self.goes_on("no differences\n")
        self.assertIn("\nleft out: run/bko-be (2 paths): load's mount points for a second boot environment", self.log)

    def test_a_listing_that_fails_is_a_note(self):
        self.secret.chmod(0o666)
        (self.t / "ls.json").write_text("[")
        (self.t / "ls.rc").write_text("1\n")
        self.goes_on("1 differences (", "--strict-note")
        self.assertIn("\nnot told apart: var/lib/x/secret (mode ", self.log)
        self.assertIn("\nrustic-bko grumbles\n", self.log)

    def test_a_baseline_it_cant_read(self):
        self.baseline.write_text("no manifest\n")
        self.goes_on("couldn't be made (strict.err); a note, which stops nothing\n", "--strict-note")

    def test_a_baseline_it_cant_read_stops_it(self):
        self.baseline.write_text("no manifest\n")
        self.stops("couldn't be made (strict.err)\n")

    def test_a_tree_it_cant_read(self):
        lw.exe(self.here / "bs1-manifest", "import sys\nsys.exit('it broke')\n")
        self.goes_on("couldn't be made: no manifest of the restored tree; a note, which stops nothing\n", "--strict-note")
        self.assertIn("\nit broke\n", self.log)

    def test_a_tree_it_cant_read_stops_it(self):
        lw.exe(self.here / "bs1-manifest", "import sys\nsys.exit('it broke')\n")
        self.stops("couldn't be made: no manifest of the restored tree\n")
        self.assertIn("\nit broke\n", self.log)

    def test_left_out_without_a_baseline(self):
        self.baseline.unlink()
        self.goes_on("left out (the run has no baseline/manifest.tsv)\n")
        self.assertEqual(self.called("bs1-manifest"), [])

    def test_left_out_where_a_filesystem_changes(self):
        self.goes_on("left out (--reformat: ", "--reformat", "/=xfs")
        self.assertEqual(self.called("bs1-manifest"), [])


for _n in [n for n in vars(lw.LoadWipes) if n.startswith("test_")]:
    setattr(Restore, _n, None)              # test_bs1_load_wipes.py runs those


class Verify(unittest.TestCase):
    """bs1-verify's step on the restore's strict.txt."""

    NOTE = "; a note, which stops nothing"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)

    def step(self, text=None):
        """What the step prints of a strict.txt with TEXT, how many checks
        failed, and what is said again before the result."""
        v = (BS1 / "bs1-verify").read_text()
        if text is not None:
            (self.t / "strict.txt").write_text(text)
        script = "\n".join((
            "set -uo pipefail", f"ATTEMPT={self.t} LOG={self.t}/verify.log fails=0", re.search(r"(?m)^say\(\) .*$", (BS1 / "bs1-common").read_text())[0],
            *(re.search(rf"(?ms)^{f}\(\) .*?^\}}$", v)[0] for f in ("check", "strict_found")),
            "strict_found", 'echo "fails: $fails"', 'echo "last: $strict_out"'))
        r = subprocess.run([shutil.which("bash"), "-c", script], capture_output=True, text=True, stdin=subprocess.DEVNULL)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        *out, fails, last = re.sub(r"(?m)^\d\d:\d\d:\d\d ", "", r.stdout).splitlines()
        self.assertTrue(last.startswith("last: " + SAID), last)
        self.assertEqual(out[-1][8:], last[6:])                 # after its "  note  " or "  FAIL  "
        return out, int(fails.removeprefix("fails: "))

    def test_restored_wrong_fails(self):
        wrong = [f"restored wrong: var/lib/{i:02d} (uid 26 -> 0)" for i in range(45)]
        text = "\n".join(["strict: 9 paths, the restored tree's before any boot against the baseline's", "differences: 47", "backed up wrong: etc/a (gid 1 -> 2)",
                          *wrong, "not told apart: etc/z (missing)", f"{SAID}47 differences (strict.txt, manifest-restored.tsv){self.NOTE}"]) + "\n"
        out, fails = self.step(text)
        self.assertEqual(fails, 1)
        self.assertEqual(out, [*("        " + x for x in wrong[:40]), f"  FAIL  {SAID}47 differences (strict.txt, manifest-restored.tsv): "
                               "45 restored wrong, 2 backed up wrong or not told apart"])

    def test_other_differences_are_said(self):
        text = f"differences: 2\nbacked up wrong: etc/a (gid 1 -> 2)\nnot told apart: etc/z (missing)\n{SAID}2 differences (strict.txt, manifest-restored.tsv){self.NOTE}\n"
        self.assertEqual(self.step(text), (["        backed up wrong: etc/a (gid 1 -> 2)", "        not told apart: etc/z (missing)",
                                            f"  note  {SAID}2 differences (strict.txt, manifest-restored.tsv): 0 restored wrong, 2 backed up wrong or not told apart"], 0))

    def test_a_long_line_is_whole(self):
        """What is wrong with a path comes after it, however long that is."""
        wrong = f"restored wrong: {'/'.join(['d' * 100] * 4)} (uid 26 -> 0)"
        out, fails = self.step(f"differences: 1\n{wrong}\n{SAID}1 differences (strict.txt, manifest-restored.tsv){self.NOTE}\n")
        self.assertEqual((out[0], fails), ("        " + wrong, 1))

    def test_nothing_found_or_not_made(self):
        for text, said in ((f"strict: 9 paths\ndifferences: 0\n{SAID}no differences\n", "no differences"),
                           (f"{SAID}couldn't be made (strict.err){self.NOTE}\n", "couldn't be made (strict.err)"),
                           (f"{SAID}left out (--reformat: another filesystem)\n", "left out (--reformat: another filesystem)"),
                           ("strict: 9 paths\n", "with no word of how it ended"),
                           (None, "none with this restore (no strict.txt: from before bs1-restore made it)")):
            with self.subTest(said=said):
                (self.t / "strict.txt").unlink(missing_ok=True)
                self.assertEqual(self.step(text), ([f"  note  {SAID}{said}"], 0))

    def test_a_name_is_no_line(self):
        # One in a file's name is quoted (shown), and one begins its line.
        text = f"changed on the running source meanwhile, and restored as backed up: 1 (restored wrong: x)\ndifferences: 0\n{SAID}no differences\n"
        self.assertEqual(self.step(text)[1], 0)

    def test_run_for_every_restore_and_said_before_the_result(self):
        v = (BS1 / "bs1-verify").read_text()
        self.assertIn('\nstep "the restored tree before its first boot, as the restore found it"\nstrict_found\n', v)
        self.assertRegex(v, r'\nsay "\$strict_out"\n(?:say .*\n)*if \[\[ \$fails -eq 0 \]\]; then r=PASS; ')

if __name__ == "__main__":
    unittest.main()
