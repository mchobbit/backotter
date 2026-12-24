"""gate:selftest's key holds every file that git has in testvm/, stick/ and holt/ (script audit
issues 17 and 25).  The unit tests run in that layer alone, and one of them or another reads each:
the Linux stick's own files, HoltTest1's drivers, the guests' installers, bko-holt's corpus and the
rest.  So an edit of any of them makes it due.  No host."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))   # (test_plan.py says why)
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import SCOPE, excluded, keys   # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
LAYERS = "testvm/test2/gate/layers.json"


class Edited(keys.TreeSource):
    """The checkout with one file edited."""
    edited = None

    def read(self, path):
        data = super().read(path)
        return data + b"# edited\n" if path == self.edited else data


def harness(edited=None):
    src = Edited(REPO)
    src.edited = edited
    return keys.resolve("gate:selftest", src, {}, keys.Specs(src), {"set": None, "rustic_set": None}).groups["harness"]


def git(root, *args):
    r = subprocess.run(["git", "-C", root, *args], capture_output=True, text=True)
    if r.returncode != 0:
        raise unittest.SkipTest(f"no git checkout here: {r.stderr.strip()[:200]}")
    return r.stdout


def kept(root):
    """The files of the checkout ROOT that git tracks, or would: not what a build leaves there and
    a .gitignore names, which is in no commit and no dirty map."""
    names = git(root, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *SCOPE).split("\0")
    return sorted({p for p in names if p and not excluded(p) and os.path.lexists(os.path.join(root, p))})


def keyed(root):
    """The files of the checkout ROOT that are in gate:selftest's key."""
    src = keys.TreeSource(root)
    e = keys.Specs(src).get("gate").entry("selftest")
    rx = [keys.glob_re(x.lstrip("?").removeprefix("tree:")) for g in ("harness", "judge") for x in e[g]]
    return [p for p in src.files() if any(r.match(p) for r in rx)]


class Key(unittest.TestCase):
    def test_an_edit_moves_it(self):
        """One file of each kind that the tests read."""
        now = harness()
        self.assertEqual(now, harness())
        for p in ("stick/layer/usr/local/bin/bko-stick-backup", "stick/layer/usr/local/bin/bko-store", "stick/layer/usr/lib/backotter/lowmem-zram",
                  "testvm/holttest1d/ht1.sh", "testvm/holttest1d/ht1-tu.sh", "holt/tests/corpus/oi2610-bios/src.json", "holt/src/load/jsonout.rs",
                  "stick/boot-test.py", "testvm/realworld/backshot1/bs1-common", "testvm/og2/og2-host", "testvm/test2/gate/loop.sh",
                  "testvm/vm-update", "testvm/make-ubuntu.sh", "testvm/ubuntu/user-data", "testvm/mageia/check_luks_boot.py",
                  "testvm/telemetry/telemetry-setup.sh", "testvm/debian-stack/console-boot.py", "testvm/HOSTS.md", "testvm/test2/BATCH.md"):
            self.assertIsNotNone(keys.TreeSource(REPO).read(p), p)
            self.assertNotEqual(harness(p), now, p)

    def test_every_file_is_in_it(self):
        gone = sorted(set(kept(REPO)) - set(keyed(REPO)))
        self.assertEqual(gone[:9], [], f"{len(gone)} files not in gate:selftest's harness ({LAYERS}): a directory there is one tree:testvm/DIR/**")

    def test_what_a_build_leaves_is_no_file_of_it(self):
        """og2 self-test and cargo leave these in a checkout, and git status shows nothing."""
        top = tempfile.mkdtemp(prefix="t2-selftest-key-")
        self.addCleanup(shutil.rmtree, top, True)
        for p in [LAYERS, ".gitignore", "holt/.gitignore", "holt/Cargo.toml"] + [p for p in kept(REPO) if p.startswith("testvm/og2/")]:
            os.makedirs(os.path.dirname(os.path.join(top, p)), exist_ok=True)
            shutil.copy(os.path.join(REPO, p), os.path.join(top, p))
        git(top, "init", "-q")
        before = kept(top)
        self.assertEqual(keyed(top), before)
        self.assertIn("testvm/og2/targets/Cargo.toml", before)
        left = ["testvm/og2/targets/Cargo.lock", "testvm/og2/targets/target/debug/x.json", "testvm/og2/targets/target/x.rs", "testvm/og2/fuzz/target/x.sh",
                "testvm/og2/fuzz/holt/target/x.rs", "testvm/og2/fuzz/holt/corpus/dump/x", "holt/target/debug/x.rs"]
        for p in left:
            os.makedirs(os.path.dirname(os.path.join(top, p)), exist_ok=True)
            with open(os.path.join(top, p), "w", encoding="utf-8") as f:
                f.write("x\n")
        self.assertIn(left[0], keys.TreeSource(top).files())     # (a source of keys has them)
        self.assertEqual((kept(top), keyed(top)), (before, before))
        with open(os.path.join(top, "testvm/og2/new-tool"), "w", encoding="utf-8") as f:
            f.write("x\n")
        self.assertEqual(kept(top), sorted(before + ["testvm/og2/new-tool"]))     # (not committed yet)


if __name__ == "__main__":
    unittest.main()
