"""stick-backup-qemu.py's Q38 (refusals): the harness's own logic, no VM.

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import importlib.machinery
import importlib.util
import os
import shutil
import tempfile
import types
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_q38", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu_q38", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()


class Q38RootRunAfterE2Test(unittest.TestCase):
    """HN7/Q2-H5 (2026-12-10): since E2 the ESP copies are mounted on the stick and backed
    up as /run/bko-esp/PARTUUID, nothing over the root's /run, so a file in the root's own
    /run no longer refuses: ubuntu26-raid-onrun is a PASS with the file in the snapshot.  E2's
    fallback, a root with its own /run/bko-esp, is the refusal now (ubuntu26-raid-ownesp)."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-q38-")
        self.addCleanup(shutil.rmtree, self.work, True)
        self.runs = {}      # label -> stack_run's keywords
        self.scripts = {}   # label -> the preparing boot's script
        fakes = (("stack_run", self.stack_run), ("prep_boot", self.prep_boot),
                 ("spike", lambda: types.SimpleNamespace(sha256=lambda p: "h")),
                 ("subprocess", types.SimpleNamespace(run=lambda *a, **k: None)),
                 ("JANITOR", types.SimpleNamespace(done=lambda *a, **k: None)))
        for name, fake in fakes:
            self.addCleanup(setattr, sbq, name, getattr(sbq, name))
            setattr(sbq, name, fake)
        self.checks = []
        res = types.SimpleNamespace(check=lambda case, ok, what: self.checks.append((ok, what)) or ok)
        sbq.q38(argparse.Namespace(work=self.work, luks_dir=os.path.join(self.work, "ubuntu26-luks")), res)

    def stack_run(self, a, res, case, guest, **kw):
        label = kw.get("label") or guest
        self.runs[label] = kw
        if kw.get("prep"):
            kw["prep"]({0: "d0"})
        if label == "ubuntu26-raid-onrun":
            return {"absent": False}, "Also backed up, since the machine boots from it: /dev/nvme1n1p1 at /run/bko-esp/x (..)\n"
        return {}, ""

    def prep_boot(self, a, res, case, who, base, script, ok, cut, keys_from=None, landed=None):
        self.scripts[who] = script
        return True

    def test_onrun_is_a_pass_with_the_file(self):
        kw = self.runs["ubuntu26-raid-onrun"]
        self.assertEqual(kw.get("expect", "PASS"), "PASS")
        self.assertEqual(kw.get("absent"), "/run/bko-q38-onrun")
        self.assertIn("esp_copy", kw.get("want_extra") or ())
        s = self.scripts["ubuntu26-raid-onrun"]
        self.assertIn("/mnt/q38/run/bko-q38-onrun", s)
        self.assertNotIn("bko-esp", s)
        self.assertNotIn("$MORE", s)
        self.assertIn((True, "ubuntu26-raid-onrun: the root's /run/bko-q38-onrun is in the snapshot"), self.checks)
        self.assertIn((True, "ubuntu26-raid-onrun: the ESP copies backed up at /run/bko-esp"), self.checks)

    def test_own_bko_esp_refuses(self):
        kw = self.runs["ubuntu26-raid-ownesp"]
        self.assertEqual(kw.get("expect"), "REFUSED")
        s = self.scripts["ubuntu26-raid-ownesp"]
        self.assertIn("mkdir /mnt/q38/run/bko-esp", s)
        self.assertNotIn("$MORE", s)
        def says(*devs):
            return (f"RESULT: FAIL: the installed system doesn't mount {', '.join(devs)}, so it wouldn't be "
                    "backed up; bko-stick-backup backs up only what the installed system mounts")
        # What the guest's three ESP copies gave on chopin and cinqcent (2026-12-11), and one.
        esps = [f"/dev/nvme{i}n1p1 (vfat)" for i in (3, 1, 2)]
        self.assertRegex(says(*esps), kw["refusal"])
        self.assertRegex(says(esps[0]), kw["refusal"])
        # Only the ESP copies' refusal: not the uncovered ext4's, alone or beside them, nor
        # another reason or none of the devices.
        ext = "/dev/nvme0n1p2 (ext4)"
        for out in (says(ext), says(ext, *esps), says(*esps, ext), says(esps[0], ext, esps[1]), says(),
                    says(*esps).replace("so it wouldn't be backed up", "and it's locked")):
            with self.subTest(out):
                self.assertNotRegex(out, kw["refusal"])


if __name__ == "__main__":
    unittest.main()
