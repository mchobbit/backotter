#!/usr/bin/env python3
"""tesp.py's and tesp.sh's own test: no guest, no root, no host; image files in a temporary folder.

    python3 testvm/twin-esp/tesp-test.py
"""

import argparse
import copy
import importlib.util
import inspect
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout

HERE = os.path.dirname(os.path.realpath(__file__))
spec = importlib.util.spec_from_file_location("tesp", f"{HERE}/tesp.py")
tesp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tesp)


def lines_of(whose: dict) -> str:
    """LIST's output on disks where partition P holds the files of WHOSE[P] (none: "")."""
    out = []
    for p, (partuuid, volume) in tesp.ESPS.items():
        out.append(f"part {p} {volume} {partuuid}")
        if o := whose[p]:
            sha = o.replace(".", "") * 32
            out += [f"file {p} {sha}  ./EFI/tesp/only-on-{o}.txt", f"file {p} {sha}  ./EFI/tesp/on-each.txt"]
    return "\n".join(out + ["tesp end"]) + "\n"


OWN = {p: p for p in tesp.ESPS}
GOOD = {"source": tesp.listed(lines_of(OWN)), "backup": True, "backup_failed": [], "restore_exit": 0,
        "restore_result": "RESULT: PASS", "restored": tesp.listed(lines_of(OWN))}


def nots(side: str, **changed) -> list[str]:
    return [t for ok, t in tesp.table(side, copy.deepcopy(GOOD) | changed) if not ok]


class Disks(unittest.TestCase):
    def test_the_disks_are_as_the_table_says(self):
        with tempfile.TemporaryDirectory() as d:
            seen = []
            for disk in (8, 9):
                path = f"{d}/{disk}.raw"
                tesp.make_disk(path, disk)
                self.assertEqual(os.listdir(d).count(f"{disk}.raw.fs"), 0)
                j = json.loads(subprocess.run([tesp.tool("sfdisk"), "-J", path], capture_output=True, text=True, check=True).stdout)
                for i, p in enumerate(j["partitiontable"]["partitions"], 1):
                    partuuid, volume = tesp.ESPS[f"{disk}.{i}"]
                    self.assertEqual((p["type"], p["uuid"].lower()), (tesp.ESP_TYPE, partuuid))
                    at = f"{path}@@{p['start'] * 512}"
                    r = subprocess.run(["mdir", "-b", "-/", "-i", at, "::/"], capture_output=True, text=True, check=True).stdout
                    self.assertEqual(sorted(x for x in r.split() if x.endswith(".txt")),
                                     ["::/EFI/tesp/on-each.txt", f"::/EFI/tesp/only-on-{disk}-{i}.txt"])
                    self.assertIn(volume, subprocess.run(["mdir", "-i", at, "::/"], capture_output=True, text=True).stdout)
                    seen.append(subprocess.run(["mtype", "-i", at, "::/EFI/tesp/on-each.txt"], capture_output=True, check=True).stdout)
            self.assertEqual(len(set(seen)), 4)


class Table(unittest.TestCase):
    def test_fix(self):
        self.assertEqual(nots("fix"), [])
        for whose in ({"9.1": "8.1"}, {"9.1": ""}, {"8.2": "9.2", "9.2": "8.2"}):
            self.assertEqual(len(nots("fix", restored=tesp.listed(lines_of(OWN | whose)))), 1, whose)
        self.assertEqual(len(nots("fix", restore_exit=1)), 1)
        self.assertEqual(len(nots("fix", backup_failed=["x"])), 1)
        self.assertEqual(len(nots("fix", error="x")), 1)
        other = copy.deepcopy(GOOD["restored"])
        other["8.1"]["ids"][1] = "0000-0000"
        self.assertEqual(nots("fix", restored=other), ["each ESP has its PARTUUID and volume ID again (NOT: 8.1)"])

    def test_base_must_show_both_faults(self):
        self.assertEqual(len(nots("base")), 2)
        self.assertEqual(len(nots("base", restored=tesp.listed(lines_of(OWN | {"8.1": "9.1"})))), 1)
        self.assertEqual(nots("base", restored=tesp.listed(lines_of(OWN | {"8.1": "9.1", "9.2": ""}))), [])

    def test_nothing_is_no_result(self):
        for side in ("base", "fix"):
            self.assertGreaterEqual(len(nots(side, restored={})), 2)
            self.assertFalse(any(ok for ok, t in tesp.table(side, {}) if "report" not in t))
        # A source that isn't as made proves nothing.
        self.assertEqual(len(nots("fix", source=tesp.listed(lines_of(OWN | {"9.1": "8.1"})))), 2)

    def test_a_list_cut_short(self):
        self.assertEqual(tesp.listed(lines_of(OWN).replace("tesp end\n", "")), {})
        self.assertEqual(tesp.holds("8.1", GOOD["source"], tesp.listed("part 8.1 A B\nunread 8.1\ntesp end")), "unreadable")


class Boots(unittest.TestCase):
    """both_boots on the harness's own functions, with a VM that starts nothing."""

    def run_it(self, tmp: str, **answers) -> tuple[dict, list]:
        sbq, made = tesp.load_sbq(), []

        class NoVM:
            running: list = []

            def __init__(self, a, name, disks, uefi=True, vars_file=None, **kw):
                made.append((name, disks))
                self.a, self.name = a, name

            def wait_ssh(self):
                return answers.get("up", True)

            def inject(self):
                pass

            def stop(self):
                pass

            def root(self, command, timeout=300, check=False):
                return argparse.Namespace(stdout=lines_of(answers.get("whose", OWN)), stderr="", returncode=0)

            def restore_tool(self, case, args, answers_, timeout):
                return 0, "...\nRESULT: PASS\n"

        def stack_run(a, res, case, guest, **kw):
            inspect.signature(real).bind(a, res, case, guest, **kw)
            kw["during"](NoVM(a, "A", kw["extra"]), [])
            return ({"id": "abc"} if answers.get("backup", True) else {}), ""

        real = sbq.stack_run
        sbq.VM, sbq.stack_run = NoVM, stack_run
        sbq.log = sbq.qimg = tesp.make_stick = lambda *a: None
        sbq.OVMF, sbq.VARS = tmp, "vars"
        open(f"{tmp}/vars", "w").close()
        gdir = f"{tmp}/vms/{tesp.GUEST}"
        os.makedirs(gdir)
        open(f"{gdir}/{tesp.GUEST}.qcow2", "w").close()
        sbq.virtual_size = lambda p: 1 << 30
        rec: dict = {}
        tesp.both_boots(sbq, argparse.Namespace(work=tmp, vms=f"{tmp}/vms", vars=f"{tmp}/vars.fd"), rec)
        return rec, made

    def test_whole(self):
        with tempfile.TemporaryDirectory() as d:
            rec, made = self.run_it(d)
            self.assertEqual([ok for ok, _ in tesp.table("fix", rec)].count(False), 0)
            serials = [w.split("serial=")[1].split(",")[0] for dev in made[1][1] for w in dev if "serial=" in w]
            self.assertEqual(serials, ["BKOSTICK", "BKOS1D0", "BKOS1D8", "BKOS1D9"])

    def test_no_backup_no_restore(self):
        with tempfile.TemporaryDirectory() as d:
            rec, made = self.run_it(d, backup=False)
            self.assertEqual((rec["backup"], len(made)), (False, 1))

    def test_the_harness_has_what_we_use(self):
        sbq = tesp.load_sbq()
        for n in ("ADD_KEY", "put_holt", "qimg", "bkos", "usb", "spike", "virtual_size", "Results"):
            self.assertTrue(hasattr(sbq, n), n)
        inspect.signature(sbq.VM.restore_tool).bind(None, "c", "args", "ERASE\n", 3600)


class Shell(unittest.TestCase):
    def test_scripts(self):
        self.assertEqual(subprocess.run(["bash", "-n"], input=tesp.LIST, text=True).returncode, 0)
        self.assertEqual(subprocess.run(["bash", "-n", f"{HERE}/tesp.sh"]).returncode, 0)

    def test_refusals(self):
        for args in ([], ["run"], ["run", "both"], ["go", "fix"], ["run", "fix"], ["build", "base"]):
            r = subprocess.run([f"{HERE}/tesp.sh", *args], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stdout), (2, ""), args)

    def test_run_refuses_a_work_folder_that_is_there(self):
        with tempfile.TemporaryDirectory() as d:
            for n in ("img", "holt", "work/keep"):
                os.makedirs(os.path.dirname(f"{d}/{n}"), exist_ok=True)
                open(f"{d}/{n}", "w").close()
            with self.assertRaises(FileExistsError):
                tesp.main(["run", f"{d}/img", f"{d}/holt", f"{d}/work", f"{d}/logs", "--port", "1"])
            self.assertTrue(os.path.exists(f"{d}/work/keep"))

    def test_table_without_a_record(self):
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(tesp.main(["table", "fix", "/nonexistent"]), 1)
        self.assertIn("no record", out.getvalue())


if __name__ == "__main__":
    sys.exit(unittest.main())
