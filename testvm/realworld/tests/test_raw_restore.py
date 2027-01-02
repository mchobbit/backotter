"""stick-backup-qemu.py's Q43r and Q44r: Q43's and Q44's raw-volume backups restored by
rt_restore, the restored rawvg's LVs against the source's, and (Q43r) judge.py of the two
dumps.  The harness's own logic, no VM:

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import hashlib
import importlib.machinery
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_raw", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu_raw", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()
SHA_A, SHA_B = "a" * 64, "b" * 64


def quiet(test):
    devnull = open(os.devnull, "w")
    test.addCleanup(devnull.close)
    old, sys.stdout = sys.stdout, devnull
    test.addCleanup(setattr, sys, "stdout", old)


def patch(test, name, value):
    test.addCleanup(setattr, sbq, name, getattr(sbq, name))
    setattr(sbq, name, value)


class LvHashesTest(unittest.TestCase):
    def test_parsed(self):
        text = f"lvhash rand {SHA_A} 209715200 data\nlvhash table {SHA_B} 67108864 zeros\nrawhash done\n"
        self.assertEqual(sbq.lv_hashes_of(text), {"rand": (SHA_A, 209715200, "data"),
                                                  "table": (SHA_B, 67108864, "zeros")})

    def test_unfinished_is_none(self):
        self.assertIsNone(sbq.lv_hashes_of(f"lvhash rand {SHA_A} 1 data\n"))

    def test_problems(self):
        src = {"thin": (SHA_A, 100, "data"), "snap": (SHA_A, 100, "data")}
        self.assertEqual(sbq.raw_lv_problems(src, dict(src)), [])
        self.assertEqual(sbq.raw_lv_problems(src, {"thin": (SHA_A, 100, "data"), "snap": (SHA_B, 100, "zeros")},
                                             ("snap",)), [])
        # Q44r's snap must be empty; Q43r's LVs must be the source's.
        self.assertEqual(sbq.raw_lv_problems(src, dict(src), ("snap",)), ["snap isn't all zeros"])
        self.assertEqual(sbq.raw_lv_problems(src, {"thin": (SHA_B, 100, "data"), "snap": (SHA_A, 100, "data")}),
                         [f"thin sha256 {'b' * 16}, the source's {'a' * 16}"])
        self.assertEqual(sbq.raw_lv_problems(src, {"thin": (SHA_A, 90, "data"), "x": (SHA_A, 1, "data")}),
                         ["snap isn't restored", "thin is 90 bytes, the source's 100", "x is new (not in the source)"])


class RawHashScriptTest(unittest.TestCase):
    """RAW_HASH run by bash against stand-ins for LVM: the LV files in a folder of their own,
    vgchange, lvs, udevadm and blockdev on PATH."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="sbq-rawhash-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.bin, self.lvs = os.path.join(self.d, "bin"), os.path.join(self.d, "rawvg")
        os.makedirs(self.bin)
        os.makedirs(self.lvs)
        stubs = {
            "vgchange": f'echo "vgchange $*" >>{self.d}/calls\n',
            "lvs": f'echo "lvs $*" >>{self.d}/calls\nprintf "  rand linear\\n  pool thin-pool\\n  table   linear \\n"\n',
            "udevadm": "exit 0\n",
            "blockdev": '[ -e "$2" ] || exit 1\necho $(wc -c <"$2")\n',
        }
        for n, body in stubs.items():
            p = os.path.join(self.bin, n)
            with open(p, "w") as f:
                f.write("#!/bin/sh\n" + body)
            os.chmod(p, 0o755)
        with open(os.path.join(self.lvs, "rand"), "wb") as f:
            f.write(os.urandom(4096))
        with open(os.path.join(self.lvs, "table"), "wb") as f:
            f.write(bytes(8192))

    def run_it(self):
        script = sbq.RAW_HASH.replace("/dev/rawvg/", self.lvs + "/")
        env = dict(os.environ, PATH=self.bin + os.pathsep + os.environ["PATH"])
        return subprocess.run(["bash", "-c", script], capture_output=True, text=True, env=env, timeout=60)

    def test_each_lv_but_the_pool(self):
        r = self.run_it()
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        got = sbq.lv_hashes_of(r.stdout)
        self.assertEqual(sorted(got), ["rand", "table"])
        self.assertEqual(got["rand"][1:], (4096, "data"))
        self.assertEqual(got["table"], (hashlib.sha256(bytes(8192)).hexdigest(), 8192, "zeros"))
        with open(os.path.join(self.d, "calls")) as f:
            calls = f.read().splitlines()
        # Started with -K (a thin snapshot's activation skip), outside any devices file, and stopped.
        self.assertEqual(calls[0], "vgchange -ay -K rawvg --devicesfile ")
        self.assertEqual(calls[-1], "vgchange -an rawvg --devicesfile ")

    def test_a_missing_lv_ends_it(self):
        os.remove(os.path.join(self.lvs, "table"))
        r = self.run_it()
        self.assertNotEqual(r.returncode, 0)
        self.assertIsNone(sbq.lv_hashes_of(r.stdout))
        self.assertIn(f"rawhash: no {self.lvs}/table", r.stdout)

    def test_scripts_parse(self):
        for name in ("RAW_HASH", "HOLT_DUMP", "RAW_LVS", "RAW_SNAP"):
            with self.subTest(name=name):
                r = subprocess.run(["bash", "-n", "-c", getattr(sbq, name)], capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stderr), (0, ""))


class FakeVM:
    def __init__(self, phase):
        self.phase = phase


class RawRestoreFlowTest(unittest.TestCase):
    """q43 and q44 with RESTORE: what they ask stack_run, prep_boot and rt_restore for, and
    how Q43r's and Q44r's checks come out."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-rawflow-")
        self.addCleanup(shutil.rmtree, self.work, True)
        quiet(self)
        self.res = sbq.Results(self.work)
        self.gdir = os.path.join(self.work, "vms", "ubuntu26-luks")
        os.makedirs(self.gdir)
        self.a = argparse.Namespace(work=self.work, luks_dir=self.gdir, vms=os.path.join(self.work, "other"))
        self.runs, self.preps, self.restores = [], [], []
        self.facts = {"id": "abc", "absent": False, "snapshots": 1, "tags": ["excluded:rawvg/snap"]}
        self.hashes = {}            # phase -> lv_hashes' answer
        self.judge_rc = 0
        patch(self, "stack_run", self.stack_run)
        patch(self, "prep_boot", self.prep_boot)
        patch(self, "rt_restore", self.rt_restore)
        patch(self, "lv_hashes", lambda vm, res, case, who: self.hashes.get(vm.phase))
        patch(self, "holt_dump", self.holt_dump)
        patch(self, "rt_stick0", lambda a: os.path.join(a.work, "rt-stick0.qcow2"))
        judge = os.path.join(self.work, "judge.py")
        with open(judge, "w") as f:
            f.write("import os, sys\nprint('3 differences, 0 unexpected, of 99 fields')\n"
                    "sys.exit(int(os.environ.get('FAKE_JUDGE_RC', '0')))\n")
        patch(self, "JUDGE", judge)
        self.addCleanup(os.environ.pop, "FAKE_JUDGE_RC", None)

    def stack_run(self, a, res, case, guest, **kw):
        self.runs.append((case, guest, kw))
        if kw.get("prep"):
            kw["prep"]({0: "d0"})
        out = ("the 2 raw image(s) are in the snapshot, each of its volume's size\n"
               "the volume rawvg/snap (100 MiB): you left it out, and a restore gives it back EMPTY\n")
        return (dict(self.facts) if kw.get("expect") != "REFUSED" else {}), out

    def prep_boot(self, a, res, case, who, base, script, ok, cut, keys_from=None, landed=None, extra=None,
                  after=None):
        self.preps.append({"case": case, "script": script, "keys_from": keys_from, "after": after, "extra": extra})
        return True if after is None else after(FakeVM("source")) is not False

    def rt_restore(self, a, res, case, g, **kw):
        self.restores.append((a, case, g, kw))
        kw["after"](FakeVM("restored"), f"{g} onto 0,9")
        return ""

    def holt_dump(self, vm, res, case, who, dest):
        with open(dest, "w") as f:
            f.write("{}\n")
        return True

    def fails(self, case):
        return self.res.fails.get(case)

    def test_q43_alone_is_as_before(self):
        sbq.q43(self.a, self.res)
        (case, g, kw), = self.runs
        self.assertEqual((case, g, kw["stick_base"]), ("Q43", "ubuntu26-luks", None))
        self.assertEqual((self.preps[0]["keys_from"], self.preps[0]["after"]), (None, None))
        self.assertEqual(self.restores, [])
        self.assertEqual(self.fails("Q43"), [])
        self.assertIsNone(self.fails("Q43r"))

    def test_q43r_restores_q43s_backup(self):
        src = {"rand": (SHA_A, 209715200, "data"), "table": (SHA_B, 67108864, "data")}
        self.hashes = {"source": src, "restored": dict(src)}
        sbq.q43(self.a, self.res, True)
        (_, _, kw), = self.runs
        self.assertEqual(kw["stick_base"], os.path.join(self.work, "rt-stick0.qcow2"))
        self.assertEqual(self.preps[0]["keys_from"], self.gdir)
        (sub, case, g, kw), = self.restores
        self.assertEqual((case, g, kw["stick_case"], kw["label"], kw["extra_blank"], kw["pre"]),
                         ("Q43r", "ubuntu26-luks", "Q43", None, {9: 512 << 20}, ""))
        # The guest from LUKS_GUEST_DIR's parent, as Q42's restore takes it.
        self.assertEqual(sub.vms, os.path.join(self.work, "vms"))
        self.assertEqual(self.a.vms, os.path.join(self.work, "other"))
        self.assertEqual(self.fails("Q43r"), [])
        self.assertTrue(os.path.exists(os.path.join(self.work, "q43r-ubuntu26-luks-src-dump.json")))
        self.assertTrue(os.path.exists(os.path.join(self.work, "q43r-ubuntu26-luks-dst-dump.json")))

    def test_q43r_another_hash_fails(self):
        src = {"rand": (SHA_A, 209715200, "data"), "table": (SHA_B, 67108864, "data")}
        self.hashes = {"source": src, "restored": dict(src, rand=(SHA_B, 209715200, "data"))}
        sbq.q43(self.a, self.res, True)
        bad = self.fails("Q43r")
        self.assertEqual(len(bad), 1, bad)
        self.assertIn("FOUND: rand sha256", bad[0])

    def test_q43r_judge_fails(self):
        src = {"rand": (SHA_A, 1, "data"), "table": (SHA_B, 1, "data")}
        self.hashes = {"source": src, "restored": dict(src)}
        os.environ["FAKE_JUDGE_RC"] = "1"
        sbq.q43(self.a, self.res, True)
        bad = self.fails("Q43r")
        self.assertEqual(len(bad), 1, bad)
        self.assertIn("judge.py finds nothing outside IGNORED", bad[0])
        self.assertIn("exit 1, 3 differences", bad[0])

    def test_q43r_without_source_hashes_restores_nothing(self):
        self.hashes = {}
        sbq.q43(self.a, self.res, True)
        self.assertEqual(self.restores, [])
        self.assertTrue(any("hashed in the preparing boot" in w for w in self.fails("Q43r")))

    def test_q43r_without_a_backup(self):
        self.hashes = {"source": {"rand": (SHA_A, 1, "data"), "table": (SHA_B, 1, "data")}}
        self.facts = {}
        sbq.q43(self.a, self.res, True)
        self.assertEqual(self.restores, [])
        self.assertTrue(any("Q43's backup passed" in w for w in self.fails("Q43r")))

    def test_q44r_restores_the_left_out_backup(self):
        src = {"thin": (SHA_A, 104857600, "data"), "snap": (SHA_A, 104857600, "data")}
        self.hashes = {"source": src, "restored": {"thin": src["thin"], "snap": (SHA_B, 104857600, "zeros")}}
        sbq.q44(self.a, self.res, True)
        rt0 = os.path.join(self.work, "rt-stick0.qcow2")
        self.assertEqual([(kw.get("label"), kw.get("expect"), kw["stick_base"]) for _, _, kw in self.runs],
                         [(None, "REFUSED", rt0), ("ubuntu26-luks-leftout", "PARTIAL", rt0)])
        (_, case, g, kw), = self.restores
        self.assertEqual((case, kw["stick_case"], kw["label"], kw["extra_blank"], kw["pre"]),
                         ("Q44r", "Q44", "ubuntu26-luks-leftout", {9: 512 << 20}, "y\n"))
        self.assertIn("--accept-empty: rawvg/snap come back empty", kw["want"])
        self.assertEqual(self.fails("Q44r"), [])
        self.assertEqual(self.fails("Q44"), [])
        # No dump for Q44r.
        self.assertFalse([f for f in os.listdir(self.work) if f.startswith("q44r-")])

    def test_q44r_snap_with_data_fails(self):
        src = {"thin": (SHA_A, 100, "data"), "snap": (SHA_A, 100, "data")}
        self.hashes = {"source": src, "restored": dict(src)}
        sbq.q44(self.a, self.res, True)
        bad = self.fails("Q44r")
        self.assertEqual(len(bad), 1, bad)
        self.assertIn("snap isn't all zeros", bad[0])


class RtRestoreNamesTest(unittest.TestCase):
    """rt_restore's boot B for Q43r: the stick and files named after Q43's backup, and the
    blank second disk beside the guest's."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-rtnames-")
        self.addCleanup(shutil.rmtree, self.work, True)
        quiet(self)
        ovmf = os.path.join(self.work, "ovmf")
        os.makedirs(ovmf)
        open(os.path.join(ovmf, sbq.VARS), "w").close()
        self.made, self.overlays, self.booted = [], [], None
        for name, value in (("OVMF", ovmf), ("qimg", lambda *args: self.made.append(args)),
                            ("virtual_size", lambda p: 1000), ("guest_uefi", lambda gdir: True),
                            ("vmrun_nic_addr", lambda gdir: 3), ("overlay", self.overlay), ("VM", self.vm),
                            ("spike", lambda: argparse.Namespace(guest_disks=lambda gdir, g: ["d0.qcow2"],
                                                                 KEY_FILES=()))):
            patch(self, name, value)
        self.a = argparse.Namespace(work=self.work, vms=self.work)

    def overlay(self, path, backing, size=None):
        self.overlays.append((os.path.basename(path), os.path.basename(backing)))
        return path

    def vm(self, a, name, disks, **kw):
        self.booted = (name, disks)
        raise StopIteration

    def boot_b(self, case, **kw):
        with self.assertRaises(StopIteration):
            sbq.rt_restore(self.a, sbq.Results(self.work), case, "g", **kw)
        return self.booted

    def test_q43r(self):
        name, disks = self.boot_b("Q43r", stick_case="Q43", extra_blank={9: 512 << 20})
        self.assertEqual(name, "Q43r-g-restore")
        self.assertEqual(self.overlays, [("q43-g-onto09-stick.qcow2", "q43-g-stick.qcow2")])
        self.assertEqual([m[-2:] for m in self.made],
                         [(f"{self.work}/q43-g-onto09-r0.qcow2", "1000"),
                          (f"{self.work}/q43-g-onto09-r9.qcow2", str(512 << 20))])
        self.assertIn("nvme,drive=d9,serial=BKOS1D9", disks[-1])

    def test_q44r_label(self):
        self.boot_b("Q44r", stick_case="Q44", label="g-leftout", extra_blank={9: 512 << 20})
        self.assertEqual(self.overlays, [("q44-g-leftout-onto09-stick.qcow2", "q44-g-leftout-stick.qcow2")])

    def test_others_as_before(self):
        name, disks = self.boot_b("Q40")
        self.assertEqual(name, "Q40-g-restore")
        self.assertEqual(self.overlays, [("q40-g-onto0-stick.qcow2", "q40-g-stick.qcow2")])
        self.assertEqual(len(disks), 2)


class CasesTest(unittest.TestCase):
    def run_script(self, *args):
        return subprocess.run([sys.executable, SCRIPT, *args], capture_output=True, text=True, timeout=60)

    def test_room(self):
        # The part holding Q43's backup and its restore: 10.5 -> 12.
        p = self.run_script("--room", "--cases", "Q43,Q43r,Q44,Q44r")
        self.assertEqual((p.returncode, p.stdout), (0, f"12 {sbq.ROOM_MEM_GIB}\n"), p.stderr)

    def test_restore_needs_its_backup_case(self):
        d = tempfile.mkdtemp(prefix="sbq-cases-")
        self.addCleanup(shutil.rmtree, d, True)
        for cases, c in (("Q43r", "Q43"), ("Q43,Q44r", "Q44")):
            with self.subTest(cases=cases):
                p = self.run_script(d, d, d, os.path.join(d, "work"), "--cases", cases)
                self.assertEqual(p.returncode, 2)
                self.assertIn(f"{c}r needs {c} (the backup it restores is {c}'s)", p.stderr)


if __name__ == "__main__":
    unittest.main()
