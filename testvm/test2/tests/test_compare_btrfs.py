"""compare.py's btrfs (btrfs_mkfs_cmd, btrfs_check): a restore's is made with the source's features,
each asked for by name, on or off, never the mkfs.btrfs's own defaults (block-group-tree became one
in btrfs-progs 6.19).  A stand-in for `btrfs inspect-internal dump-super` and mkfs.btrfs, with the
feature tables of the versions in use (btrfs-progs' common/fsfeatures.c).  No disks, no root."""

import importlib.util
import re
import subprocess
import sys
import unittest
from pathlib import Path
from unittest import mock

TESTVM = Path(__file__).resolve().parents[2]
SRC, DST = "/dev/nbd0p2", "/dev/nbd1p2"

# name: (incompat, compat_ro, the rest of its list-all line); the bits as in holt/src/probe/btrfs.rs
FEATS = {
    "mixed-bg": (0x4, 0, "mixed data and metadata block groups (compat=2.6.37, safe=2.6.37)"),
    "quota": (0, 0, "hierarchical quota group support (qgroups) (compat=3.4)"),
    "extref": (0x40, 0, "increased hardlink limit per file to 65536 (compat=3.7, safe=3.12, default=3.12)"),
    "raid56": (0x80, 0, "raid56 extended format (compat=3.9)"),
    "skinny-metadata": (0x100, 0, "reduced-size metadata extent refs (compat=3.10, safe=3.18, default=3.18)"),
    "no-holes": (0x200, 0, "no explicit hole extents for files (compat=3.14, safe=4.0, default=5.15)"),
    "fst": (0, 0x3, "alias of free-space-tree"),
    "free-space-tree": (0, 0x3, "free space tree, improved space tracking (space_cache=v2) (compat=4.5, safe=4.9, default=5.15)"),
    "raid1c34": (0x800, 0, "RAID1 with 3 or 4 copies (compat=5.5)"),
    "zoned": (0x1000, 0, "support zoned (SMR/ZBC/ZNS) devices (compat=5.12)"),
    "bgt": (0, 0x8, "alias of block-group-tree"),
    "block-group-tree": (0, 0x8, "block group tree, more efficient block group tracking to reduce mount time "
                                 "(compat=6.1, safe=6.6, default=6.19)"),
    "squota": (0x10000, 0, "squota support (simple accounting qgroups) (compat=6.7)"),
}
NEW = list(FEATS)
OLD = ["mixed-bg", "extref", "raid56", "skinny-metadata", "no-holes", "raid1c34", "zoned"]      # 5.16's -O
ALWAYS = 0x1 | 0x20                                 # mixed_backref, big_metadata
BASE = ["extref", "skinny-metadata", "no-holes", "free-space-tree"]
# version: (-O's names, -R's, the defaults)
PROGS = {
    "5.16": (OLD, ["quota", "free-space-tree"], BASE),
    "6.11": (NEW, ["quota", "free-space-tree"], BASE),
    "7.1": (NEW, ["quota", "free-space-tree"], BASE + ["block-group-tree"]),
}


def dump_super(incompat, compat_ro):
    return ("superblock: bytenr=65536, device=/dev/x\n"
            "---------------------------------------------------------\n"
            "csum_type\t\t0 (crc32c)\nnodesize\t\t16384\ncompat_flags\t\t0x0\n"
            f"compat_ro_flags\t\t{compat_ro:#x}\n\t\t\t( FREE_SPACE_TREE |\n\t\t\t  FREE_SPACE_TREE_VALID )\n"
            f"incompat_flags\t\t{incompat:#x}\n\t\t\t( MIXED_BACKREF |\n\t\t\t  NO_HOLES )\n")


def load_compare():
    with mock.patch.object(sys, "argv", ["compare.py"]):
        spec = importlib.util.spec_from_file_location("compare_under_btrfs_test", TESTVM / "compare/compare.py")
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
    return m


class Btrfs(unittest.TestCase):
    def setUp(self):
        self.C = load_compare()
        self.supers, self.asked = {}, []
        self.guest = self.host = "7.1"
        for p in (mock.patch.object(self.C, "run", self.run_), mock.patch.object(self.C, "tools_root", lambda r: r)):
            p.start()
            self.addCleanup(p.stop)

    def run_(self, cmd, check=True, quiet=False, **kw):
        """btrfs's dump-super of self.supers, and mkfs.btrfs: the guest's in a chroot, or the host's."""
        done = lambda rc=0, out="", err="": subprocess.CompletedProcess(cmd, rc, out, err)
        if cmd[:3] == ["btrfs", "inspect-internal", "dump-super"]:
            sb = self.supers[cmd[3]]
            return done(out=sb if isinstance(sb, str) else dump_super(*sb))
        progs = self.host
        if cmd[0] == "chroot":
            self.assertEqual(cmd[1], str(self.C.SRC_MP))
            cmd, progs = cmd[2:], self.guest
        self.assertEqual(cmd[0], "mkfs.btrfs")
        if progs is None:
            return done(127, err="chroot: failed to run command 'mkfs.btrfs': No such file or directory\n")
        fs, runtime, on = PROGS[progs]
        known = {"-O": fs, "-R": runtime}
        if cmd[2] == "list-all":
            self.asked.append(cmd[1])
            return done(err=f"{'Filesystem' if cmd[1] == '-O' else 'Runtime'} features available:\n"
                        + "".join(f"{n:<20}- {FEATS[n][2]}\n" for n in known[cmd[1]]))
        inc, ro = ALWAYS, 0
        on = set(on)
        for opt in ("-O", "-R"):
            for n in cmd[cmd.index(opt) + 1].split(",") if opt in cmd else ():
                self.assertIn(n.lstrip("^"), known[opt])
                on = on - {n[1:]} if n[0] == "^" else on | {n}
        if not {"no-holes", "free-space-tree"} <= on:
            on.discard("block-group-tree")              # with a warning only
        for n in on:
            inc, ro = inc | FEATS[n][0], ro | FEATS[n][1]
        self.supers[cmd[-1]] = (inc, ro)
        return done()

    def make(self, incompat, compat_ro, kde=False, **f):
        """The mkfs command for a source with those flags, run, and its btrfs read back."""
        self.supers[SRC] = (incompat, compat_ro)
        f = {"TYPE": "btrfs", "UUID": "u"} | f
        if kde:
            cmd = self.C.kdelinux_mkfs_cmd(SRC, f, DST)
            self.C.run(cmd)
        else:
            cmd = self.C.mkfs_cmd(SRC, f, DST)
            self.C.in_src(cmd)
        self.C.btrfs_check(SRC, DST)
        return cmd

    def test_the_source_lacks_a_new_default(self):
        """guix15-bios and steamos3's rootfs-A: made before 6.19, their own progs 7.x now."""
        cmd = self.make(0x361, 0x3, LABEL="guixroot")
        self.assertEqual(cmd, ["mkfs.btrfs", "-q", "-f", "-U", "u", "-L", "guixroot", "-O",
                               "extref,^raid56,skinny-metadata,no-holes,^raid1c34,^zoned,^squota,free-space-tree,"
                               "^block-group-tree", DST])
        self.assertEqual(self.supers[DST], (0x361, 0x3))

    def test_the_source_has_what_isnt_a_default(self):
        """void-musl: block-group-tree, its own progs 6.11."""
        self.guest = "6.11"
        self.assertIn("free-space-tree,block-group-tree", self.make(0x361, 0xb)[6])
        self.assertEqual(self.supers[DST], (0x361, 0xb))

    def test_a_mkfs_that_doesnt_know_the_name(self):
        self.guest = "5.16"
        # left out where the source lacks it, and free-space-tree by the option this one has it under
        self.assertEqual(self.make(0x361, 0x3)[5:], ["-O", "extref,^raid56,skinny-metadata,no-holes,^raid1c34,^zoned",
                                                     "-R", "free-space-tree", DST])
        self.assertEqual(self.make(0x361, 0x0)[7:9], ["-R", "^free-space-tree"])
        with self.assertRaisesRegex(SystemExit, f"{SRC}'s btrfs has block-group-tree, which the guest's mkfs.btrfs can't"):
            self.make(0x361, 0xb)
        self.host = "5.16"
        with self.assertRaisesRegex(SystemExit, "has block-group-tree, squota, which this host's mkfs.btrfs can't"):
            self.make(0x10361, 0xb, kde=True)

    def test_an_unnamed_feature(self):
        with self.assertRaisesRegex(SystemExit, "has incompat_flags 0x20000, which"):
            self.make(0x20361, 0x3)

    def test_kde_linux(self):
        self.assertEqual(self.make(0x10371, 0xb, kde=True, LABEL="KDELinux"),
                         ["mkfs.btrfs", "-q", "-f", "-U", "u", "-L", "KDELinux", "-O",
                          "extref,^raid56,skinny-metadata,no-holes,^raid1c34,^zoned,squota,free-space-tree,block-group-tree",
                          "-n", "16384", DST])
        self.assertIn("^squota", self.make(0x371, 0xb, kde=True)[6])           # GNOME OS
        self.supers[SRC] = dump_super(0x371, 0xb).replace("nodesize", "x")
        with self.assertRaisesRegex(SystemExit, "gave no nodesize"):
            self.C.kdelinux_mkfs_cmd(SRC, {"TYPE": "btrfs", "UUID": "u"}, DST)

    def test_what_mkfs_doesnt_choose(self):
        """default_subvol, compression, metadata_uuid, mixed block groups, verity: no concern."""
        plain = self.make(0x361, 0x3)
        self.assertEqual(self.make(0x361 | 0x2 | 0x4 | 0x8 | 0x10 | 0x400, 0x7), plain)

    def test_no_flags_line(self):
        for word in ("compat_ro_flags", "incompat_flags"):
            self.supers[SRC] = dump_super(0x361, 0x3).replace(f"{word}\t", "x\t")
            with self.assertRaisesRegex(SystemExit, f"dump-super {SRC} gave no {word}"):
                self.C.mkfs_cmd(SRC, {"TYPE": "btrfs", "UUID": "u"}, DST)

    def test_no_list(self):
        self.guest = None
        with self.assertRaisesRegex(SystemExit, "listed no features: chroot: failed to run"):
            self.make(0x361, 0x3)

    def test_the_read_back(self):
        self.supers.update({SRC: (0x361, 0x3), DST: (0x371, 0x1)})             # compress_zstd: no matter
        self.C.btrfs_check(SRC, DST)
        self.supers[DST] = (0x161, 0xb)
        with self.assertRaisesRegex(SystemExit, f"made {DST} unlike {SRC}: without no-holes; with block-group-tree$"):
            self.C.btrfs_check(SRC, DST)
        # what mkfs.btrfs drops with a warning only
        with self.assertRaisesRegex(SystemExit, "without block-group-tree$"):
            self.make(0x361, 0x8)

    def test_recreate_uses_it(self):
        t = (TESTVM / "compare/compare.py").read_text()
        r = t[t.index("def recreate("):t.index("def recreate_pool(")]
        self.assertRegex(r, r"mkfs_cmd\(src, f, dev\):\n +mkfs\(cmd\)\n")
        self.assertRegex(r, r'\n            if fs == "btrfs":\n                btrfs_check\(src, dev\)\n')

    def test_the_bits_are_holts(self):
        """Each bit's name in the probe, and load's name for it, against this table."""
        holt = TESTVM.parent / "holt/src"
        probe = (holt / "probe/btrfs.rs").read_text()
        table = lambda head: {n: int(b, 16) for b, n in re.findall(
            r"\((0x[0-9a-f]+), \"(\w+)\"\)", probe[probe.index(head):].split("];")[0])}
        bits = {"incompat_flags": table('(0x1, "mixed_backref")'), "compat_ro_flags": table('(0x1, "free_space_tree")')}
        load = (holt / "load/commands/mkfs.rs").read_text()
        load = re.findall(r'\("(\w+)", "([\w-]+)"\)', load[load.index("const BTRFS_FEATURES"):].split("];")[0])
        self.assertEqual(len(load), 9)
        mine = {name: (w, bit) for w, bit, name in self.C.BTRFS_FEATURES}
        for sb, name in load:
            w, bit = mine[name]
            self.assertEqual(bits[w][sb], bit, name)
        for w, names in bits.items():                   # each bit is either chosen or left out on purpose
            chosen = sum(bit for x, bit, _ in self.C.BTRFS_FEATURES if x == w)
            self.assertEqual(chosen & self.C.BTRFS_IGNORED[w], 0)
            self.assertEqual(chosen | self.C.BTRFS_IGNORED[w], sum(names.values()), w)


if __name__ == "__main__":
    unittest.main()
