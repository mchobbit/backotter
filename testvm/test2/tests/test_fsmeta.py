"""testvm/compare/fsmeta.py's inode-flags judgement (2026-11-18): an m (FS_NOCOMP_FL) a restore
gains alone on Btrfs is Btrfs's own and left out; an m lost, any other flag, or an m on another
file system still differs.  And (script audit, stic-loop-8) a project ID gained, and an extended
attribute that can't be read."""

import errno
import importlib.util
import os
import tempfile
import unittest
from unittest import mock

TESTS = os.path.dirname(os.path.abspath(__file__))
FSMETA = os.path.join(os.path.dirname(os.path.dirname(TESTS)), "compare", "fsmeta.py")
spec = importlib.util.spec_from_file_location("fsmeta_under_test", FSMETA)
fsmeta = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fsmeta)

M = fsmeta.FS_NOCOMP_FL
IMMUTABLE, APPEND, NOCOW, COMPR = 0x10, 0x20, 0x00800000, 0x4


def entry(kind="file", flags=0, btrfs=None):
    e = {"type": kind, "mode": 0o644, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "xattrs": {}, "flags": flags,
         "projid": 0}
    if kind == "file":
        e.update(size=3, blocks=8, sha256="ab", holes=False, hole_blocks=0)
    if btrfs:
        e["btrfs"] = True
    return e


def judged(bflags, aflags, after_btrfs=True, kind="file"):
    before = {"t/f": entry(kind, bflags, btrfs=True)}
    after = {"t/f": entry(kind, aflags, btrfs=after_btrfs)}
    return fsmeta.differences(before, after), fsmeta.nocomp_gained(before, after)


class NocompGained(unittest.TestCase):
    def test_m_gained_on_btrfs_is_left_out_and_named(self):
        for kind in ("file", "dir"):
            for b in (0, NOCOW, IMMUTABLE | COMPR):
                diff, gained = judged(b, b | M, kind=kind)
                self.assertEqual(diff, {}, (kind, hex(b)))
                self.assertEqual(gained, ["t/f"])

    def test_m_gained_beside_ext4s_own_index_flag(self):
        # FLAGS_FS_INTERNAL is never compared: m alone is still what changed.
        diff, gained = judged(fsmeta.FLAGS_FS_INTERNAL, M)
        self.assertEqual((diff, gained), ({}, ["t/f"]))

    def test_m_lost_still_differs(self):
        diff, gained = judged(M, 0)
        self.assertEqual((diff, gained), ({"inode flags": ["t/f"]}, []))
        diff, gained = judged(M | NOCOW, NOCOW)
        self.assertEqual((diff, gained), ({"inode flags": ["t/f"]}, []))

    def test_m_gained_off_btrfs_still_differs(self):
        # An after record without the btrfs mark: f2fs (which has m too), ext4, XFS, an old record.
        diff, gained = judged(0, M, after_btrfs=False)
        self.assertEqual((diff, gained), ({"inode flags": ["t/f"]}, []))

    def test_m_gained_with_another_flag_still_differs(self):
        for other in (IMMUTABLE, APPEND, NOCOW, COMPR):
            diff, gained = judged(0, M | other)
            self.assertEqual((diff, gained), ({"inode flags": ["t/f"]}, []), hex(other))
            diff, gained = judged(other, M)          # m gained, the other lost
            self.assertEqual((diff, gained), ({"inode flags": ["t/f"]}, []), hex(other))

    def test_every_other_flag_still_differs_on_btrfs(self):
        """The planted inode-flag difference: each user-visible flag but m and ext4's index,
        gained or lost, onto Btrfs."""
        bits = [1 << i for i in range(32) if fsmeta.FS_FL_USER_VISIBLE & (1 << i)
                and (1 << i) not in (M, fsmeta.FLAGS_FS_INTERNAL)]
        self.assertGreater(len(bits), 10)
        for bit in bits:
            for b, a in ((0, bit), (bit, 0), (M, M | bit), (M | bit, M)):
                diff, gained = judged(b, a)
                self.assertEqual(diff.get("inode flags"), ["t/f"], (hex(b), hex(a)))
                self.assertEqual(gained, [], (hex(b), hex(a)))

    def test_flags_unknown_on_a_side(self):
        # As before: only where both sides have flags (a file system without the ioctl).
        for b, a in ((None, M), (0, None)):
            diff, gained = judged(b, a)
            self.assertEqual((diff, gained), ({}, []))

    def test_type_changed_is_not_named(self):
        before = {"t/f": entry("file", 0, btrfs=True)}
        after = {"t/f": entry("dir", M, btrfs=True)}
        self.assertEqual(fsmeta.differences(before, after), {"type": ["t/f"]})
        self.assertEqual(fsmeta.nocomp_gained(before, after), [])

    def test_other_kinds_beside_still_count(self):
        before = {"t/f": entry("file", 0, btrfs=True), "t/g": entry("file", 0, btrfs=True)}
        after = {"t/f": entry("file", M, btrfs=True), "t/g": dict(entry("file", M, btrfs=True), mode=0o600)}
        self.assertEqual(fsmeta.differences(before, after), {"mode": ["t/g"]})
        self.assertEqual(fsmeta.nocomp_gained(before, after), ["t/f", "t/g"])


def recorded(attrs, errors=(), listing=None, fstype=None):
    """fsmeta.record()'s entry of a file with the attributes ATTRS ({name: bytes}), reading those
    in ERRORS ({name: errno}) failing; LISTING: the names of each listing in turn, or an errno; on
    FSTYPE.  What only Linux has is a stand-in (macOS's statfs is bigger than statfs_type()'s buffer)."""
    listing = list(listing or [])

    def listxattr(path, follow_symlinks=True):
        names = (listing.pop(0) if len(listing) > 1 else listing[0]) if listing else list(attrs)
        if isinstance(names, int):
            raise OSError(names, os.strerror(names))
        return names

    def getxattr(path, name, follow_symlinks=True):
        if name in dict(errors) or name not in attrs:
            e = dict(errors).get(name, errno.ENODATA)
            raise OSError(e, os.strerror(e))
        return attrs[name]

    with tempfile.TemporaryDirectory() as d:
        with open(os.path.join(d, "f"), "w") as f:
            f.write("x")
        os.utime(os.path.join(d, "f"), ns=(1, 1))
        dev = os.stat(d).st_dev
        with mock.patch.object(fsmeta.os, "listxattr", listxattr, create=True), \
                mock.patch.object(fsmeta.os, "getxattr", getxattr, create=True), \
                mock.patch.object(fsmeta, "statfs_type", lambda p: None), \
                mock.patch.object(fsmeta, "devices", lambda *t: {dev} if fstype in t else set()):
            return fsmeta.record(d)["f"]


def differ(b, a):
    return fsmeta.differences({"f": b}, {"f": a})


class ProjectId(unittest.TestCase):
    def judged(self, b, a):
        before, after = entry(), entry()
        for e, projid in ((before, b), (after, a)):
            e["projid"] = projid
            if projid == "absent":
                del e["projid"]
        return differ(before, after)

    def test_gained_differs(self):
        self.assertEqual(self.judged(0, 42), {"project ID": ["f"]})

    def test_lost_or_changed_differs(self):
        for b, a in ((42, 0), (42, None), (42, 43)):
            self.assertEqual(self.judged(b, a), {"project ID": ["f"]}, (b, a))

    def test_0_and_none_are_the_same(self):
        for b, a in ((0, 0), (0, None), (None, 0), (None, None), (42, 42)):
            self.assertEqual(self.judged(b, a), {}, (b, a))

    def test_source_unknown_is_not_compared(self):
        # The source's file system has no project IDs, or its record is from before they were kept.
        for b in (None, "absent"):
            self.assertEqual(self.judged(b, 42), {}, b)

    def test_gained_on_bcachefs(self):
        # Its ID is the xattr's, whatever the ioctl says; one of 0 is none.
        name = "bcachefs_effective.project"
        none, zero, five = (recorded(x, fstype="bcachefs") for x in ({}, {name: b"0"}, {name: b"5"}))
        self.assertEqual((none["projid"], zero["projid"], five["projid"]), (0, 0, 5))
        self.assertEqual(differ(none, zero), {})
        for b in (none, zero):
            self.assertEqual(differ(b, five), {"other-xattr": ["f"], "project ID": ["f"]})

    def test_own_id_of_0_on_bcachefs_is_none(self):
        # bcachefs.project: the ID set on the entry itself, beside the one it has.
        own, has = "bcachefs.project", "bcachefs_effective.project"
        none, zero, id42, id43 = (recorded(x, fstype="bcachefs") for x in (
            {}, {own: b"0", has: b"0"}, {own: b"42", has: b"42"}, {own: b"43", has: b"43"}))
        inherited = recorded({has: b"42"}, fstype="bcachefs")
        self.assertEqual((differ(none, zero), differ(zero, none)), ({}, {}))
        for b, a, attrs in ((zero, inherited, 1), (none, id42, 2), (zero, id42, 2), (id42, id43, 2)):
            for x, y in ((b, a), (a, b)):
                self.assertEqual(differ(x, y), {"other-xattr": ["f"] * attrs, "project ID": ["f"]}, (x, y))
        # By the attribute alone too.
        for b, a, differs in ((None, b"0", False), (b"0", b"42", True), (None, b"42", True), (b"42", b"43", True)):
            for x, y in ((b, a), (a, b)):
                e, f = (recorded({} if v is None else {own: v}) for v in (x, y))
                self.assertEqual(differ(e, f), {"other-xattr": ["f"]} if differs else {}, (x, y))


class UnreadableXattrs(unittest.TestCase):
    ATTRS = {"security.selinux": b"label", "system.posix_acl_access": b"acl", "user.a": b"1"}

    def test_the_others_are_kept(self):
        e = recorded(self.ATTRS, {"system.posix_acl_access": errno.EIO})
        self.assertEqual(e["xattrs"], {"security.selinux": b"label".hex(), "user.a": b"1".hex(),
                                       "system.posix_acl_access": fsmeta.UNREADABLE + b"EIO".hex()})

    def test_another_attribute_lost_beside_is_seen(self):
        # Unreadable at the source, the restore losing the label: both, not just the ACL.
        b = recorded(self.ATTRS, {"system.posix_acl_access": errno.EIO})
        a = recorded({k: v for k, v in self.ATTRS.items() if k != "security.selinux"})
        self.assertEqual(differ(b, a), {"selinux": ["f"], "acl": ["f"]})

    def test_unreadable_on_one_side_differs(self):
        good, bad = recorded(self.ATTRS), recorded(self.ATTRS, {"user.a": errno.EIO})
        self.assertEqual(differ(good, bad), {"user-xattr": ["f"]})
        self.assertEqual(differ(bad, good), {"user-xattr": ["f"]})

    def test_unreadable_against_none_differs(self):
        self.assertEqual(differ(recorded({"user.a": b"1"}, {"user.a": errno.EIO}), recorded({})), {"user-xattr": ["f"]})

    def test_the_same_error_on_both_sides_differs(self):
        # Two errors don't show that the values agree.
        bad = recorded(self.ATTRS, {"user.a": errno.EIO})
        self.assertEqual(differ(bad, bad), {"user-xattr": ["f"]})

    def test_gone_since_the_listing_is_none(self):
        e = recorded({"user.a": b"1"}, listing=[["user.a", "user.gone"], ["user.a"]])
        self.assertEqual(e["xattrs"], {"user.a": b"1".hex()})

    def test_no_value_but_still_listed_is_unreadable(self):
        e = recorded({"user.a": b"1"}, listing=[["trusted.x", "user.a"]])
        self.assertEqual(e["xattrs"], {"user.a": b"1".hex(), "trusted.x": fsmeta.UNREADABLE + b"ENODATA".hex()})

    def test_a_list_that_fails(self):
        self.assertEqual(recorded({}, listing=[errno.ENOTSUP])["xattrs"], {})      # a file system without any
        bad = recorded({}, listing=[errno.E2BIG])
        self.assertEqual(bad["xattrs"], {"(list)": fsmeta.UNREADABLE + b"E2BIG".hex()})
        self.assertEqual(differ(bad, bad), {"other-xattr": ["f"]})

    def test_an_older_record_still_compares(self):
        # One from before, of a file whose attributes all read: nothing new.
        old = dict(recorded(self.ATTRS), xattrs={k: v.hex() for k, v in self.ATTRS.items()})
        self.assertEqual(differ(old, recorded(self.ATTRS)), {})


if __name__ == "__main__":
    unittest.main()
