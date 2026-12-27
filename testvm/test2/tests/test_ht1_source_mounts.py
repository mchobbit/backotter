"""ht1.sh's backup phase holds what vm-mount mounted to the source dump's storage.backup_sources
(script audit, issue 44): a filesystem vm-mount skipped is in neither fsmeta record, so the
comparison alone doesn't notice.  phase_backup runs in bash up to its first stage after the mounts,
with stubs for vm-mount and findmnt: no VM, no root, no host."""

import json
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))
from t2lib import rows_holt  # noqa: E402
from test_ht1_cmp import HT1, STUBS, bash, function  # noqa: E402

# findmnt -rno TARGET as it is; the mount and what comes after the check, stubs.
WORLD = """
VARIANT= gpass= extra_src=(--degraded) src=(src-0.qcow2) SRC_MP=$R/mp S=$R/share
for f in tinyhat_env easyos_env gnomeos_env mx_env tu_mount_root; do eval "$f() { :; }"; done
findmnt() { [[ "$*" == "-Rrno TARGET $SRC_MP" && -s $R/targets ]] && cat "$R/targets"; }
rawpart_stage() { echo "ON WITH THE BACKUP"; return 1; }
"""


def source(path, fstype="ext4", **kw):
    return dict({"path": path, "from": path, "device": "vda1", "fstype": fstype, "source": "/dev/vda1", "subvol": None}, **kw)


class Mounts(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ht1-mounts-")
        self.addCleanup(t.cleanup)
        self.r = Path(t.name)
        for d in ("logs", "dumps", "share", "t"):
            (self.r / d).mkdir()
        for name in ("vm-mount", "vm-umount"):
            (self.r / "t" / name).write_text(f'#!/bin/sh\necho "{name} here"\n')
            (self.r / "t" / name).chmod(0o755)

    def backup(self, sources, mounted, dump=None):
        """phase_backup's lines for a dump with SOURCES and a tree with MOUNTED (paths of the guest)."""
        if dump is None:
            dump = json.dumps({"storage": {"backup_sources": sources}}, ensure_ascii=False)
        (self.r / "dumps/src.json").write_text(dump)
        (self.r / "targets").write_text("".join(f"{self.r}/mp{'' if m == '/' else m}\n" for m in mounted))
        text = HT1.read_text()
        checks = [function(HT1, f) for f in ("unmounted_sources", "source_mounts_check") if f"\n{f}() {{" in text]
        p = bash(f"R={self.r} T={self.r}/t\n" + STUBS + WORLD + "".join(checks) + function(HT1, "phase_backup") + "phase_backup\n")
        self.assertEqual(p.stderr, "")
        self.assertEqual((self.r / "logs/backup-mount.log").read_text(), "vm-mount here\nvm-umount here\n", "unmounted again")
        lines = p.stdout.splitlines()
        self.assertEqual(lines.pop(0), "== backup")
        return lines

    def good(self, *a, **kw):
        self.assertEqual(self.backup(*a, **kw), ["ON WITH THE BACKUP"])

    def left_out(self, paths, *a, **kw):
        lines = self.backup(*a, **kw)
        self.assertEqual(lines, [f"HARNESS mount the source: vm-mount left out {paths}, listed in its dump's backup sources "
                                 "(logs/backup-mount.log)"])
        self.assertEqual(rows_holt.need_of(lines[0][8:]), "backup-mount")

    def test_every_source_is_mounted(self):
        self.good([source("/"), source("/boot"), source("/home")], ["/", "/boot", "/home"])
        # (More in the tree than the dump lists is no loss: Tiny Hat's /, which its dump has no source for.)
        self.good([source("/persist", "xfs")], ["/", "/persist"])

    def test_a_source_that_is_not(self):
        self.left_out("/home", [source("/"), source("/boot"), source("/home")], ["/", "/boot"])
        self.left_out("/boot /boot/efi", [source("/", "zfs"), source("/boot", "zfs"), source("/boot/efi", "vfat")], ["/", "/home"])
        self.left_out("/", [source("/"), source("/home")], ["/home"])
        # (a path that only begins as one)
        self.left_out("/srv", [source("/"), source("/srv")], ["/", "/srv2"])

    def test_what_has_no_mount_of_its_own(self):
        self.good([source("/"), source("/.bko-holt/raw/vg/lv.img", "raw", **{"from": None}), source("/tmp", "tmpfs")], ["/"])

    def test_the_test_s_own_share(self):
        # qubes43's dom0 has no network: its dump is made through a 9p share of the host (run t2h-20261227T1504-d969).
        share = source("/mnt", "9p", device=None, source="bkoshare")
        self.good([source("/"), source("/boot"), share], ["/", "/boot"])
        self.left_out("/boot", [source("/"), source("/boot"), share], ["/"])
        # (a filesystem of the guest's at that path)
        self.left_out("/mnt", [source("/"), source("/mnt")], ["/"])

    def test_a_subvolume_that_the_root_shows(self):
        # microos: each slot's /etc is a subvolume inside the slot's.
        root = source("/", "btrfs", subvol="/@/.snapshots/5/snapshot")
        etc = source("/etc", "btrfs", subvol="/@/.snapshots/5/snapshot/etc")
        var = source("/var", "btrfs", subvol="/@/var")
        self.good([root, etc, var], ["/", "/var"])
        self.left_out("/var", [root, etc, var], ["/"])
        self.left_out("/", [root, etc, var], ["/var"])
        # Another slot's, another disk's, and one that lies elsewhere in /'s (fedora44's run land1).
        self.left_out("/etc", [root, dict(etc, subvol="/@/.snapshots/6/snapshot/etc")], ["/"])
        self.left_out("/etc", [root, dict(etc, device="vdb1")], ["/"])
        self.left_out("/var/www", [source("/", "btrfs", subvol="/root"), source("/var/www", "btrfs", subvol="/root/var/www/html")], ["/"])

    def test_a_name_findmnt_escapes(self):
        # Every byte of a character that isn't ASCII, also in a UTF-8 locale.
        self.good([source("/"), source("/srv/a b"), source("/srv/é x")], ["/", r"/srv/a\x20b", r"/srv/\xc3\xa9\x20x"])
        self.left_out("/srv/é x", [source("/"), source("/srv/é x")], ["/", r"/srv/\xc3\xa8\x20x"])
        # bko-holt's dump has U+FFFD for what isn't UTF-8.
        self.good([source("/"), source("/srv/caf\ufffd")], ["/", r"/srv/caf\xe9"])

    def test_what_cannot_be_read_is_the_harness_s(self):
        for kw in ({"dump": "{"}, {"dump": '{"storage": {}}'}, {"mounted": []}):
            with self.subTest(**kw):
                (line,) = self.backup([source("/")], **dict({"mounted": ["/"]}, **kw))
                self.assertTrue(line.startswith("HARNESS mount the source: its mounts couldn't be held to its dump's backup sources: "), line)


if __name__ == "__main__":
    unittest.main()
