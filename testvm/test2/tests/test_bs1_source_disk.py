"""bs1-restore's source disk (SOURCE_DISK_PY): a backup from another testbed
names its disk otherwise (the A100's nvme0n1, restored onto g3's sda), and
load refused --map sda=/dev/sda ("the layout has no disk sda (it has
nvme0n1)").  The layout's disk goes onto the internal disk only when that is
unambiguous: the layout has a disk of the internal disk's name (the command
line as before), else its one disk, else its one disk that holds anything.
Else it refuses before anything is erased.  The target, --erase and
--only-disk are the internal disk's, by the serial, always.

bs1-restore runs whole against test_bs1_load_wipes' fakes (the internal disk
nvme0n1, the drive sda, the stick sdb).  Nothing touches a disk."""

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_load_wipes as L  # noqa: E402  (its root guard, fakes and setUp)

PY3 = shutil.which("python3") or sys.executable


def disk(name, used=True, **extra):
    d = {"name": name, "size_bytes": 512 * 10**9}
    if used:
        d["partition_table"] = {"type": "gpt", "id": "x"}
        d["partitions"] = [{"name": name + "1", "number": 1}]
    d.update(extra)
    return d


def source_disk_py():
    m = re.search(r"^SOURCE_DISK_PY='(.*?)^'$", L.RESTORE_TEXT, re.M | re.S)
    assert m, "no SOURCE_DISK_PY in bs1-restore"
    return m.group(1)


class SourceDiskPy(unittest.TestCase):
    """SOURCE_DISK_PY by itself."""

    def pick(self, disks, target="sda", layout=None):
        t = Path(self.tmp) / "layout.json"
        t.write_text(json.dumps(layout if layout is not None else {"storage": {"disks": disks}}))
        return subprocess.run([PY3, "-c", source_disk_py(), str(t), target], capture_output=True, text=True, timeout=30)

    def setUp(self):
        import tempfile
        self.tmp = tempfile.mkdtemp(prefix="bs1-src-")
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def test_same_name(self):
        r = self.pick([disk("nvme0n1"), disk("sda")])
        self.assertEqual((r.returncode, r.stdout), (0, "sda\n"), r.stderr)

    def test_same_name_even_if_empty(self):
        # As before: the name wins, whatever else the layout holds.
        r = self.pick([disk("sda", used=False), disk("nvme0n1")])
        self.assertEqual((r.returncode, r.stdout), (0, "sda\n"), r.stderr)

    def test_no_disks_as_before(self):
        for layout in ({}, {"storage": {}}, {"storage": {"disks": []}}, {"disks": []}):
            r = self.pick(None, layout=layout)
            self.assertEqual((r.returncode, r.stdout), (0, "sda\n"), (layout, r.stderr))

    def test_one_disk_of_another_name(self):
        r = self.pick([disk("nvme0n1")])
        self.assertEqual((r.returncode, r.stdout), (0, "nvme0n1\n"), r.stderr)

    def test_one_disk_holds_anything(self):
        r = self.pick([disk("nvme0n1"), disk("nvme1n1", used=False), disk("sdb", used=False)])
        self.assertEqual((r.returncode, r.stdout), (0, "nvme0n1\n"), r.stderr)

    def test_whole_disk_content_counts(self):
        r = self.pick([disk("nvme0n1", used=False, content={"type": "zfs_member"}), disk("nvme1n1", used=False)])
        self.assertEqual((r.returncode, r.stdout), (0, "nvme0n1\n"), r.stderr)

    def test_ram_and_zvol_are_no_disks(self):
        r = self.pick([disk("zram0", kind="ram"), disk("zd0", links=["/dev/zvol/rpool/swap"]), disk("nvme0n1")])
        self.assertEqual((r.returncode, r.stdout), (0, "nvme0n1\n"), r.stderr)

    def test_two_used_disks_ambiguous(self):
        r = self.pick([disk("nvme0n1"), disk("nvme1n1")])
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout, "")
        self.assertIn("the layout has no disk sda, and which of its disks (nvme0n1, nvme1n1) is to go onto /dev/sda can not be told: 2 hold something (nvme0n1, nvme1n1)", r.stderr)

    def test_two_empty_disks_ambiguous(self):
        r = self.pick([disk("nvme0n1", used=False), disk("nvme1n1", used=False)])
        self.assertEqual(r.returncode, 1)
        self.assertIn("none holds anything", r.stderr)

    def test_unreadable_layout(self):
        (Path(self.tmp) / "layout.json").write_text("{")
        r = subprocess.run([PY3, "-c", source_disk_py(), str(Path(self.tmp) / "layout.json"), "sda"], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertIn("can not read the layout", r.stderr)


@unittest.skipUnless(L.BASH, "needs bash")
class SourceDisk(unittest.TestCase):
    """bs1-restore whole, the layout's disk named as the internal disk or not."""

    setUp = L.LoadWipes.setUp
    set_plan = L.LoadWipes.set_plan
    restore = L.LoadWipes.restore
    called = L.LoadWipes.called
    committed = L.LoadWipes.committed

    def layout(self, disks):
        text = json.dumps({"storage": {"disks": disks}}) + "\n"
        (self.run_dir / "layout.json").write_text(text)
        (self.run_dir / "PHASE1_OK").write_text(hashlib.sha256(text.encode()).hexdigest() + "\n")

    def loads(self):
        # load's runs on the layout (not its --help).
        return [c for c in self.called("bko-holt") if c.split()[1:3] == ["load", f"{self.run_dir}/layout.json"]]

    def assert_internal_is_the_only_target(self, src):
        loads = self.loads()
        self.assertTrue(loads)
        for c in loads:
            w = c.split()
            self.assertEqual(w[3:7], ["--map", f"{src}=/dev/nvme0n1", "--erase", "/dev/nvme0n1"], c)
            self.assertEqual([w[i + 1] for i, x in enumerate(w) if x == "--map"], [f"{src}=/dev/nvme0n1"], c)
            self.assertEqual([w[i + 1] for i, x in enumerate(w) if x == "--erase"], ["/dev/nvme0n1"], c)
            self.assertEqual([w[i + 1] for i, x in enumerate(w) if x == "--only-disk"], ["nvme0n1"], c)
        # The script's own wipe: the internal disk alone.
        for c in self.called("wipefs") + self.called("blockdev"):
            self.assertIn("/dev/nvme0n1", c)

    def test_same_name_command_line_unchanged(self):
        self.layout([disk("nvme0n1")])
        r = self.restore()
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("RESULT: PASS", self.log)
        want = (f"bko-holt load {self.run_dir}/layout.json --map nvme0n1=/dev/nvme0n1 --erase /dev/nvme0n1"
                f" --repo {self.run_dir}/repo --password-file {self.run_dir}/repo-password"
                f" --snapshot latest:")
        plan = self.loads()[0]
        self.assertTrue(plan.startswith(want), plan)
        self.assertTrue(plan.endswith(" --only-disk nvme0n1"), plan)
        self.assertNotIn("the layout's disk is", self.log)
        self.assert_internal_is_the_only_target("nvme0n1")

    def test_other_name_single_disk(self):
        # The A100's nvme0n1 onto g3's sda, here a layout's vda onto nvme0n1;
        # and one named as this machine's backup drive, sda, which still
        # goes onto the internal disk alone.
        for src in ("vda", "sda"):
            with self.subTest(src=src):
                shutil.rmtree(self.run_dir / "restores", True)
                (self.t / "calls").write_text("")
                self.layout([disk(src)])
                r = self.restore()
                self.assertEqual(r.returncode, 0, self.log[-3000:])
                self.assertIn("RESULT: PASS", self.log)
                self.assertIn(f"the layout's disk is {src}, not nvme0n1 (a backup from another machine): "
                              f"load restores it onto the internal disk, --map {src}=/dev/nvme0n1", self.log)
                self.assert_internal_is_the_only_target(src)
                self.assertTrue(any("--through restore --commit" in c for c in self.committed()))

    def test_other_name_one_used_of_several(self):
        self.layout([disk("nvme1n1", used=False), disk("vda"), disk("zram0", kind="ram")])
        r = self.restore()
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assert_internal_is_the_only_target("vda")

    def test_other_name_load_wipes(self):
        self.layout([disk("vda")])
        doc = L.plan_doc()
        doc["disks"][0]["source"]["name"] = "vda"
        self.set_plan(doc)
        r = self.restore("--load-wipes")
        self.assertEqual(r.returncode, 0, self.log[-3000:])
        self.assertIn("the partition stage wipes /dev/nvme0n1 (the plan: vda -> /dev/nvme0n1 will_erase)", self.log)
        self.assert_internal_is_the_only_target("vda")

    def test_ambiguous_multi_disk_refused(self):
        self.layout([disk("vda"), disk("vdb")])
        r = self.restore()
        self.assertEqual(r.returncode, 1, self.log[-3000:])
        self.assertIn("the layout has no disk nvme0n1, and which of its disks (vda, vdb) is to go onto "
                      "/dev/nvme0n1 can not be told: 2 hold something (vda, vdb); nothing has been erased", self.log)
        self.assertIn("the internal disk has not been wiped", self.log)
        self.assertEqual(self.loads(), [], "load ran after the refusal")
        for prog in ("wipefs", "blockdev", "vgchange", "mdadm", "zpool"):
            self.assertEqual(self.called(prog), [], prog)


if __name__ == "__main__":
    unittest.main()
