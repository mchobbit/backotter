"""rg l3 (RescueGrind1's L3, the stick flows; build step RG1-5): the case list held to
stick-backup-qemu.py's own; the stick command and its log's results block; the toram modes'
results; the cross-restore lines (one line each, no single quote, sh -n clean) and their judge;
the verdict and the classes; and the whole `rg l3` with stand-in cmp-run.sh, stick-backup-qemu.py,
boot-modes.sh and boot-test.py.  Nothing boots."""
import importlib.machinery
import importlib.util
import json
import os
import re
import subprocess
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_rg   # noqa: E402 (the grind-world fixture)
from test_rg import rg, write, REPO   # noqa: E402

L3 = os.path.join(HERE, "..", "l3.py")
_l = importlib.machinery.SourceFileLoader("rg_l3_under_test", L3)
_s = importlib.util.spec_from_loader("rg_l3_under_test", _l)
l3 = importlib.util.module_from_spec(_s)
_l.exec_module(l3)

_ql = importlib.machinery.SourceFileLoader("sbq_for_l3", os.path.join(REPO, "testvm", "realworld",
                                                                     "stick-backup-qemu.py"))
_qs = importlib.util.spec_from_loader("sbq_for_l3", _ql)
sbq = importlib.util.module_from_spec(_qs)
_ql.exec_module(sbq)

# A stand-in stick-backup-qemu.py: --room prints "D M"; a run prints a results block in which
# Q8 fails and records its argv.
FAKE_SBQ = r'''#!/usr/bin/env python3
import os, sys
a = sys.argv[1:]
if "--room" in a:
    print("6 8"); sys.exit(0)
cases = a[a.index("--cases") + 1].split(",")
work = a[3]
os.makedirs(work, exist_ok=True)
open(os.path.join(work, "argv.txt"), "w").write(" ".join(a))
open(os.path.join(work, "results.txt"), "w").write("Q8 FAIL wrong password refused, exit 0\n")
print("12:00:00 == results")
for c in cases:
    print("12:00:01 " + c + (": FAIL: wrong password refused, exit 0" if c == "Q8" else ": PASS"))
sys.exit(1 if "Q8" in cases else 0)
'''
FAKE_BOOT_MODES = r'''#!/usr/bin/env bash
# boot-modes.sh --width W PLAT IMG DIR MODE...: uefi-toram-repo fails
shift 2; P=$1 IMG=$2 D=$3; shift 3
mkdir -p "$D"
for m; do
  if [[ $m == uefi-toram-repo ]]; then echo 1 >"$D/boot-$m.rc"; echo "check stick-back FAIL no partition" >"$D/boot-$m.out"
  else echo 0 >"$D/boot-$m.rc"; echo ok >"$D/boot-$m.out"; fi
done
'''
FAKE_BOOT_TEST = r'''#!/usr/bin/env python3
import sys
a = sys.argv[1:]
log = a[a.index("--log") + 1]
open(log, "wb").write(b"BKO-CHECK l3-cross-setup ok tree made, with xattr\n"
                      b"BKO-CHECK l3-cross-rustic-to-restic ok nodes agree (9 nodes)\n"
                      b"BKO-CHECK l3-cross-restic-to-rustic FAIL > l 777 0 0 1 1700000000.123456789 f ./sl\n")
'''


class Lists(unittest.TestCase):
    def test_cases_are_the_scripts(self):
        self.assertEqual(list(l3.STICK_CASES), sbq.ALL)
        self.assertEqual(list(l3.STACK_CASES), list(sbq.STACK_CASES))
        self.assertEqual(len(l3.ALL_CASES), 44)
        self.assertEqual(sorted(l3.ALL_CASES, key=lambda c: int(c[1:])), [f"Q{i}" for i in range(1, 45)])

    def test_console_cases_come_early(self):
        # (CLAUDE.md: runs that need a typed passphrase or a console go first in a series)
        last_console = max(l3.ALL_CASES.index(c) for c in ("Q5", "Q21", "Q22", "Q24"))
        self.assertLess(last_console, l3.ALL_CASES.index("Q1"))

    def test_want_cases(self):
        self.assertEqual(l3.want_cases("all"), list(l3.ALL_CASES))
        self.assertEqual(l3.want_cases("Q3,Q1,Q35"), ["Q1", "Q3", "Q35"])
        with self.assertRaisesRegex(ValueError, "Q99"):
            l3.want_cases("Q1,Q99")
        with self.assertRaisesRegex(ValueError, "Q21"):
            l3.want_cases("Q22")

    def test_toram_modes_are_boot_modes(self):
        with open(os.path.join(REPO, "stick", "boot-modes.sh")) as f:
            text = f.read()
        for m in l3.TORAM_MODES:
            self.assertIn(m, text)


class Stick(unittest.TestCase):
    def test_argv_leaves_out_q17_q18_without_images(self):
        argv, run, skipped = l3.stick_argv("/t", "/r/test.img", "/v", "/r/w", ["Q1", "Q17", "Q18", "Q40"],
                                           roundtrip="ubuntu26-luks", work_max=12.0)
        self.assertEqual(run, ["Q1", "Q40"])
        self.assertEqual(skipped, ["Q17", "Q18"])
        self.assertIn("/v/ubuntu26-uefi", argv)
        self.assertIn("/v/ubuntu26-luks", argv)
        self.assertEqual(argv[argv.index("--cases") + 1], "Q1,Q40")
        self.assertEqual(argv[argv.index("--work-max") + 1], "12")
        self.assertNotIn("--other-img", argv)
        argv, run, _ = l3.stick_argv("/t", "/r/test.img", "/v", "/r/w", ["Q18"], other_img="/r/other.img")
        self.assertEqual(argv[argv.index("--other-img") + 1], "/r/other.img")

    def test_parse_log(self):
        log = ("09:00:00 Q1 ok first run\n09:10:00 == results\n09:10:00 Q1: PASS\n"
               "09:10:00 Q8: FAIL: wrong password refused, exit 0; prints\n09:10:00 Q3: not run\n"
               "09:10:00 Q17: SKIP (its image wasn't given)\n")
        r = l3.parse_stick_log(log, ["Q1", "Q8", "Q3", "Q17", "Q4"])
        self.assertEqual(r["Q1"]["verdict"], "PASS")
        self.assertEqual(r["Q8"], {"verdict": "FAIL", "why": "wrong password refused, exit 0; prints"})
        self.assertEqual(r["Q3"]["verdict"], "NOT-RUN")
        self.assertEqual(r["Q17"]["verdict"], "SKIP")
        self.assertEqual(r["Q4"]["verdict"], "NOT-RUN")
        # a script that died before its results block: every case NOT-RUN, the tail as why
        r = l3.parse_stick_log("x\nTraceback: boom\n", ["Q1"])
        self.assertEqual(r["Q1"]["verdict"], "NOT-RUN")
        self.assertIn("boom", r["Q1"]["why"])

    def test_room_is_the_scripts(self):
        d, m = l3.stick_room(REPO, ["Q1", "Q2"])
        self.assertGreater(d, 0)
        self.assertEqual(m, sbq.ROOM_MEM_GIB)


class Cross(unittest.TestCase):
    def test_lines_are_one_line_checks_without_single_quotes(self):
        lines = l3.cross_lines().splitlines()
        names = []
        for ln in lines[1:]:
            m = re.match(r"check (\S+) '(.*)'\Z", ln)
            self.assertTrue(m, ln)
            names.append(m.group(1))
            self.assertNotIn("'", m.group(2))
            p = subprocess.run(["sh", "-n", "-c", m.group(2)], capture_output=True, text=True)
            self.assertEqual(p.returncode, 0, p.stderr)
        self.assertEqual(tuple(names), l3.CROSS_CHECKS)
        self.assertIn("rustic-bko -r $X/ru", lines[2])
        self.assertIn("restic-bko -r $X/ru --no-cache restore", lines[2])
        self.assertIn("rustic-bko -r $X/re --no-cache --no-progress restore", lines[3])
        # node values judged, hard-link counts not
        self.assertIn("%y %m %U %G %s %T@ %l %p", lines[2])
        self.assertNotIn("%n", lines[2])

    def test_judge(self):
        log = (b"BKO-CHECK l3-cross-setup ok tree made\r\nBKO-CHECK l3-cross-rustic-to-restic ok nodes agree\n"
               b"BKO-CHECK l3-cross-restic-to-rustic FAIL > f 644 ...\n")
        r = l3.judge_cross(log, 0)
        self.assertEqual([r[c]["verdict"] for c in l3.CROSS_CHECKS], ["PASS", "PASS", "FAIL"])
        r = l3.judge_cross(b"", 1)
        self.assertTrue(all(v["verdict"] == "FAIL" and "exit 1" in v["why"] for v in r.values()))

    def test_classify(self):
        res = {"stick": {"Q1": {"verdict": "PASS"}, "Q8": {"verdict": "FAIL", "why": "w"},
                         "Q17": {"verdict": "SKIP"}, "Q4": {"verdict": "NOT-RUN", "why": "died"}},
               "cross": {"l3-cross-setup": {"verdict": "PASS"}, "l3-cross-restic-to-rustic": {"verdict": "FAIL"}},
               "toram": {"uefi-toram": {"verdict": "FAIL", "why": "t"}}}
        self.assertEqual(l3.verdict_of(res), "FAIL")
        kinds = {(p, n): k for p, n, k, _ in l3.classify(res)}
        self.assertEqual(kinds, {("stick", "Q8"): "case", ("stick", "Q4"): "harness",
                                 ("cross", "l3-cross-restic-to-rustic"): "cross", ("toram", "uefi-toram"): "toram"})
        self.assertEqual(l3.verdict_of({"stick": {"Q1": {"verdict": "PASS"}, "Q17": {"verdict": "SKIP"}}}), "PASS")


class Run(test_rg.Base):
    """The whole `rg l3`, in-process, with stand-ins."""

    def setUp(self):
        super().setUp()
        st = os.path.join(self.tree, "stick")
        write(os.path.join(self.tree, l3.STICK_SCRIPT), FAKE_SBQ, 0o755)
        write(os.path.join(st, "boot-modes.sh"), FAKE_BOOT_MODES, 0o755)
        write(os.path.join(st, "boot-test.py"), FAKE_BOOT_TEST)
        write(os.path.join(st, "linux", "checks.sh"), "# checks\ncheck kernel 'uname -s'\n")
        self.saved = dict(os.environ)
        os.environ.update(self.env, RG_TEST_RESERVE=os.path.join(self.t, "res"))

    def tearDown(self):
        os.environ.clear()
        os.environ.update(self.saved)
        super().tearDown()

    def grind_linux(self, w):
        d = os.path.join(w.images, "linux")
        for k, sub in (("release", ""), ("test", "test")):
            img = os.path.join(d, sub, "backotter-live-linux-x-amd64.img")
            write(img, f"{k} image")
            write(os.path.join(d, sub, "SHA256SUMS"), f"{rg.sha256_file(img)}  {os.path.basename(img)}\n")
        write(os.path.join(d, "done.exit"), "0\n")

    def test_dry_run_and_refusals(self):
        w = self.init()
        self.grind_linux(w)
        plan = rg.l3_plan(w, "linux", "r1", cases="Q1,Q18")
        said = []
        self.assertEqual(rg.do_layer(w, plan, dry=True, out=said.append), 0)
        self.assertFalse(os.path.exists(plan["out"]))
        self.assertFalse(os.path.exists(plan["ram_dir"]))
        self.assertEqual(plan["mem_gib"], 9)   # toram's two guests over the stick part's 8
        argv = plan["argv"]
        self.assertEqual(argv[argv.index("--other-img") + 1], os.path.join(
            self.real, "images", "linux", "test", "backotter-live-linux-real-amd64.img"))
        self.assertEqual(argv[argv.index("--work-max") + 1], "6")
        self.assertIn("WEAR_TAG=rg1:r1:l3.linux", "\n".join(said))
        with self.assertRaisesRegex(rg.Refused, "Linux's"):
            rg.l3_plan(w, "haiku", "r1")
        with self.assertRaisesRegex(rg.Refused, "--parts"):
            rg.l3_plan(w, "linux", "r1", parts="stick,usb")
        with self.assertRaisesRegex(rg.Refused, "Q99"):
            rg.l3_plan(w, "linux", "r1", cases="Q99")
        rc, out, err = self.cli("l3", "linux", "--label", "t", "--tree", self.tree, "--dry-run", "--parts", "cross")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("rg l3 linux", out)

    def test_run_records_and_classifies(self):
        w = self.init()
        self.grind_linux(w)
        before = rg.real_state(w.real_images, hash_plats=rg.PLATS)
        plan = rg.l3_plan(w, "linux", "r2", cases="Q1,Q8,Q17,Q18")
        said = []
        rc = rg.do_layer(w, plan, out=said.append)
        text = "\n".join(said)
        self.assertEqual(rc, 1, text)   # Q8, a toram mode and a cross check fail
        with open(os.path.join(self.t, "res")) as f:
            d, m, tag = f.read().split()
        self.assertEqual(tag, "WEAR_TAG=rg1:r2:l3.linux")
        with open(os.path.join(plan["out"], "results.json")) as f:
            res = json.load(f)
        self.assertEqual(res["stick"]["Q1"]["verdict"], "PASS")
        self.assertEqual(res["stick"]["Q8"]["verdict"], "FAIL")
        self.assertEqual(res["stick"]["Q17"]["verdict"], "SKIP")
        self.assertEqual(res["stick"]["Q18"]["verdict"], "PASS")
        self.assertEqual(res["toram"]["uefi-toram-repo"]["verdict"], "FAIL")
        self.assertEqual(res["cross"]["l3-cross-restic-to-rustic"]["verdict"], "FAIL")
        self.assertIn(["cross", "l3-cross-restic-to-rustic", "cross", "> l 777 0 0 1 1700000000.123456789 f ./sl"],
                      res["findings"])
        self.assertTrue(os.path.isfile(os.path.join(plan["out"], "stick", "results.txt")))
        if test_rg.LINUX:   # (rm --one-file-system: GNU's)
            self.assertFalse(os.path.exists(plan["ram_dir"]))   # the RAM dir is gone
        with open(os.path.join(w.out, "l3.jsonl")) as f:
            rec = json.loads(f.read().splitlines()[-1])
        self.assertEqual((rec["verdict"], rec["layer"], rec["real_unchanged"]), ("FAIL", "l3", True))
        self.assertEqual(rec["cases"]["Q8"], "FAIL")
        self.assertEqual(rg.real_state(w.real_images, hash_plats=rg.PLATS), before)
        self.assertIn("l3 linux stick Q8: FAIL", text)
        with self.assertRaisesRegex(rg.Refused, "this run's linux ran"):
            rg.do_layer(w, rg.l3_plan(w, "linux", "r2", cases="Q1"), out=lambda s: None)


if __name__ == "__main__":
    unittest.main()
