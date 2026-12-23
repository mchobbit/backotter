"""stacks-d11-compare.py: vfat's SELinux label is not a difference (E5, 2026-12-10), nor
systemd-boot's loader/random-seed (rewritten at every boot) and its `loader` dir's mtime.

The D11 run of leap16 (2026-12-10) failed on one difference only: the running
system read security.selinux dosfs_t on every ESP path (its policy's genfscon
label; vfat stores no xattrs), and the stick's backup held none.  The user's
decision E5: ignore SELinux labels on vfat.  Every other difference still
counts.  No VM, no restore:

    python3 -m unittest discover -s testvm/realworld/tests
"""

import importlib.machinery
import importlib.util
import os
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stacks-d11-compare.py")
FSMETA = os.path.join(os.path.dirname(os.path.dirname(HERE)), "compare", "fsmeta.py")


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, path)
    spec = importlib.util.spec_from_loader(name, loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


d11 = load("stacks_d11_compare", SCRIPT)
fsmeta = load("fsmeta", FSMETA)


def entry(**over):
    e = {"type": "file", "mode": 0o700, "uid": 0, "gid": 0, "mtime": 1, "atime": 1, "size": 3,
         "blocks": 8, "sha256": "x", "holes": False, "hole_blocks": 0, "xattrs": {}, "flags": None,
         "projid": 0, "dosflags": None}
    e.update(over)
    return e


DOSFS_T = b"system_u:object_r:dosfs_t:s0\0".hex()


class VfatDifferencesTest(unittest.TestCase):
    def test_selinux_label_only_on_running_side_is_ignored(self):
        running = {"EFI/BOOT/BOOTX64.EFI": entry(xattrs={"security.selinux": DOSFS_T}, atime=5)}
        stick = {"EFI/BOOT/BOOTX64.EFI": entry()}
        counted, ignored = d11.vfat_differences(fsmeta.differences(running, stick))
        self.assertEqual(counted, {})
        self.assertIn("selinux", ignored)
        self.assertIn("atime", ignored)

    def test_other_differences_still_count(self):
        running = {"a": entry(xattrs={"security.selinux": DOSFS_T, "user.x": "00"}, mode=0o755, mtime=2)}
        stick = {"a": entry()}
        counted, ignored = d11.vfat_differences(fsmeta.differences(running, stick))
        self.assertEqual(sorted(counted), ["mode", "mtime", "user-xattr"])
        self.assertEqual(sorted(ignored), ["selinux"])

    def test_missing_path_counts(self):
        counted, _ = d11.vfat_differences(fsmeta.differences({"a": entry(), "b": entry()}, {"a": entry()}))
        self.assertEqual(counted, {"missing": ["b"]})


class SystemdBootRandomSeedTest(unittest.TestCase):
    """arch-gptauto's D11 run (chopin, 20261210b): systemd-boot rewrote loader/random-seed
    during stacks-d11-running.sh's own boot of the guest (content and mtime 18:59:34, its
    `loader` dir's mtime with it); the stick's copy kept the disk's (18:10:42)."""

    def test_random_seed_and_loader_mtime_are_volatile(self):
        running = {".": entry(type="dir"), "loader": entry(type="dir", mtime=9),
                   "loader/random-seed": entry(mtime=9, sha256="new"), "loader/loader.conf": entry()}
        stick = {".": entry(type="dir"), "loader": entry(type="dir"),
                 "loader/random-seed": entry(), "loader/loader.conf": entry()}
        counted, ignored = d11.vfat_differences(fsmeta.differences(running, stick))
        self.assertEqual(counted, {})
        self.assertEqual(sorted(ignored["volatile"]),
                         ["loader (mtime (dirs))", "loader/random-seed (content)", "loader/random-seed (mtime)"])

    def test_random_seed_other_differences_still_count(self):
        running = {"loader": entry(type="dir", mode=0o755), "loader/random-seed": entry(mode=0o755, uid=1),
                   "loader/loader.conf": entry(mtime=9), "EFI/loader/random-seed": entry(sha256="new")}
        stick = {"loader": entry(type="dir"), "loader/random-seed": entry(),
                 "loader/loader.conf": entry(), "EFI/loader/random-seed": entry()}
        counted, ignored = d11.vfat_differences(fsmeta.differences(running, stick))
        self.assertEqual(counted, {"mode": ["loader", "loader/random-seed"], "owner": ["loader/random-seed"],
                                   "mtime": ["loader/loader.conf"], "content": ["EFI/loader/random-seed"]})
        self.assertNotIn("volatile", ignored)

    def test_random_seed_missing_still_counts(self):
        counted, _ = d11.vfat_differences(fsmeta.differences(
            {"loader": entry(type="dir"), "loader/random-seed": entry()}, {"loader": entry(type="dir")}))
        self.assertEqual(counted, {"missing": ["loader/random-seed"]})


if __name__ == "__main__":
    unittest.main()
