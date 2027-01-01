"""P5's unit tests (contract U5.1-U5.3): rows_holt over fixture records of all three
drivers, the todo (order, variants, pins), holt.run against fake hosts, spec.json,
and ht1-lib.sh's ht_t2_row hook (where a bash 4 or newer is at hand).

No host, no VM: python3 -m unittest discover testvm/test2/tests (Python 3.9+).
The fixture records (fixtures/p5/k/) are copies of r4all's on Chopin (report.txt
and logs/ only, no dumps) and two made in their format (an overrun, a swept run).
"""

import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
WT = os.path.dirname(os.path.dirname(T2))
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

import shtools  # noqa: E402

# build-holt.sh runs on the Linux hosts with GNU's realpath: its in_shared takes
# realpath -m (BSD's has no -m: an empty path, whose dirname is ".", never "/", so it
# loops for ever).  On a Mac, Homebrew's grealpath first.
shtools.gnu_first("realpath")

import t2lib  # noqa: E402
from t2lib import holt, keys, rows_holt  # noqa: E402

# The hosts FakeRemote knows: the run's two, and the other default hosts, where
# holt.all_hosts() also looks for a bko-holt build and ships one (plan.DEFAULT_HOSTS;
# the small hosts joined them 2026-11-14).  A run of two hosts is still a run of two.
RUN_HOSTS = ("chopin", "cinqcent")
FAKE_HOSTS = RUN_HOSTS + tuple(h for h in t2lib.DEFAULT_HOSTS if h not in RUN_HOSTS)

try:
    from t2lib import ledger
except ImportError:   # P1's writer isn't built: its checks are skipped
    ledger = None
try:
    from t2lib import facts_host
except ImportError:
    facts_host = None

FX = os.path.join(HERE, "fixtures", "p5", "k")
_SAVED, _TMP = {}, None


def setUpModule():
    """No test here may reach a host or a default root: every root is a temporary
    directory's, and an ssh that slips past the fakes fails at once (hostrun's T2_SSH)."""
    global _TMP
    _TMP = tempfile.mkdtemp(prefix="t2-p5-roots-")
    env = {"T2_MAC_ROOT": os.path.join(_TMP, "mac"), "T2_HOST_ROOT": os.path.join(_TMP, "host"),
           "T2_COPY_ROOT": os.path.join(_TMP, "copy"), "T2_SSH": "false"}
    for k, v in env.items():
        _SAVED[k] = os.environ.get(k)
        os.environ[k] = v
    for k in ("T2_LEDGER", "T2_CELLS", "T2_RUN", "T2_WORK", "HT_WORK", "HT_RECORDS"):
        _SAVED[k] = os.environ.pop(k, None)


def tearDownModule():
    for k, v in _SAVED.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    shutil.rmtree(_TMP, True)
OLD_ROOT = "/home/m/backotter-work"
GEN = "0c453f0127b0a3151883b4bd971a90558aa3312d2cb00f85e0a333d5b7ecb425"
RUSTIC = {"linux": "886ef2281a118c55d084295e17d286f7360cd1511a95b73be5d15b15784857f8",
          "freebsd": "f6411bf9e2560599c050f1e2890118e35a19eaea74a8fe4b355f08ad25c99201"}
RESCUER = "ddc4bd53fdfc05b432929fa1c3be766fcf415aae04cc98aed8212964e04638e3"
DEBS = {"f2fs-tools_1.16.0-1.1+b1_amd64.deb": "2470227305f92e0399147bd5f74a4b1c423d081a61ce705c0e689f2b408ead9e",
        "jfsutils_1.1.15-6_amd64.deb": "a454f4d57a1fe0af4be7cf9de50f0a30de1d2245f40f690fb6efcb1993de6751",
        "bcachefs": "ee95b52870a885949383d88ed4af1d08b7541ba3b19317ecf051c1a8b46e3728"}


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def wr(path, text):
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def jload(path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def jdump(obj, path):
    with open(path, "w", encoding="utf-8") as f:
        json.dump(obj, f)


def sha(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def facts_for(guests, host="chopin", uefi_rescuer=True):
    """A host's facts as facts_host.py gives them, synthetic."""
    g = {}
    for name in guests:
        g[name] = {"generation": GEN, "files": {n: "absent" for n in keys.GUEST_FILES}, "firmware": "bios",
                   "disks": [], "imgsum": None}
    images = {"rescuer.qcow2": {"sha256": RESCUER, "imgsum": None}}
    if uefi_rescuer:
        images["rescuer-uefi.qcow2"] = {"sha256": "1" * 64, "imgsum": None}
    images["rescuer-arm64.qcow2"] = {"sha256": "4" * 64, "imgsum": None}   # (the arm64 sources': A6)
    for n in ("openbsd8-newduid.qcow2", "dragonfly6-newfsid.qcow2", "omnios60-reguid.qcow2"):
        images[n] = {"sha256": None, "imgsum": "img:" + "2" * 64}
    return {"host": host, "versions": {"kernel": "6.12.115+deb13.1-amd64", "zfs": "2.4.0-1", "qemu": "QEMU 10.0.13",
                                       "ovmf": "2025.02-8", "pkgs": {}},
            "guests": g, "rescuers": {"images": images, "bin": dict(DEBS)},
            "sets": {"bko-bin": {"sums": {f"{p}/rustic-bko": RUSTIC.get(p) or hashlib.sha256(p.encode()).hexdigest()
                                          for p in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos",
                                                    "haiku", "linux-arm64")}, "digests": {}}},
            "plumbing": {"shared:cmp-run.sh": "a" * 64, "shared:testvm/compare/iolog.sh": "b" * 64},
            "host_inputs": {"~/backotter-work/tools/redox/bin": "dir:" + "3" * 64}}


class FakeHostCtx:
    """What t2-host gives a row builder (hostrun.HostCtx), with synthetic facts."""

    def __init__(self, work, host_root, facts, tree=None):
        self.host, self.work, self.host_root, self._facts = "chopin", work, host_root, facts
        self.tree = tree or {"commit": "7a322d1", "committed": True, "dirty": {}, "copy": "synced"}   # r4all's tree

    def facts(self, want=None):
        return self._facts

    def tree_info(self, base):
        return dict(self.tree, path=base)


class RecordsMixin:
    """Fixture records in a temporary K, their manifest made to name this checkout (its
    files' sha256s as they are now) and a guest image of the temporary directory's."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-p5-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.work = os.path.join(self.tmp, "work")
        os.makedirs(self.work)
        for v in ("T2_CELLS", "T2_RUN", "WEAR_TAG"):
            os.environ.pop(v, None)

    def k(self, name, env=None, drop_env=(), seeded=False, changed=None, holt_bin=None):
        self.nk = getattr(self, "nk", 0) + 1
        k = os.path.join(self.tmp, f"K{self.nk}-{name}")
        shutil.copytree(os.path.join(FX, name), k)
        mp = os.path.join(k, "logs", "manifest.txt")
        if os.path.exists(mp):
            out = []
            for line in rd(mp).splitlines():
                line = line.replace(OLD_ROOT + "/testvm/", WT + "/testvm/")
                m = re.match(r"sha256 ([0-9a-f]{64}) (\S+)$", line)
                if m and m.group(2).startswith(WT + "/") and os.path.isfile(m.group(2)):
                    h = sha(m.group(2))
                    if changed and m.group(2).endswith(changed):
                        h = "0" * 64
                    line = f"sha256 {h} {m.group(2)}"
                m = re.match(r"image (\S+/vms/(\S+?)/\S+) \d+ \d+ \d+(.*)$", line)
                if m:
                    img = os.path.join(self.work, "vms", m.group(2), os.path.basename(m.group(1)))
                    os.makedirs(os.path.dirname(img), exist_ok=True)
                    wr(img, "qcow2")
                    s = os.stat(img)
                    line = f"image {img} {s.st_size} {int(s.st_mtime)} {s.st_ino}{m.group(3)}"
                if line.startswith("env ") and line[4:].split("=")[0] in drop_env:
                    continue
                if seeded and line.startswith("driver "):
                    line += " seeded from /bkoscratch/holttest1d/r4all/debian13.1"
                if holt_bin and line.startswith("sha256 ") and line.endswith("/bin/bko-holt"):
                    line = line.replace("/bkoscratch/holttest1d/bin/bko-holt", holt_bin + "/bko-holt")
                out.append(line)
            for k_, v in (env or {}).items():
                out.insert(2, f"env {k_}={v}")
            wr(mp, "\n".join(out) + "\n")
        return k

    def build(self, k, gv, driver="ht1.sh", rc=0, code=0, run="r4all", now="2026-11-08T03:10:00Z", extra=(),
              facts=None, guests=None, tree=None):
        ctx = FakeHostCtx(self.work, self.tmp, facts or facts_for(guests or [gv.split("-")[0], "freebsd15-ufs",
                                                                              "netbsd11", "haiku6", gv]), tree)
        argv = ["--k", k, "--r", "/mnt/bko-ram/x", "--run", run, "--gv", gv, "--driver", driver, "--rc", str(rc),
                "--code", str(code), "--now", now] + list(extra)
        return rows_holt.build(argv, ctx)

    def complete_ok(self, row):
        if ledger is None:
            return row
        c = ledger.complete(row, host="chopin")
        self.assertEqual(ledger.validate(c), [], c)
        return c


class U51RowsHolt(RecordsMixin, unittest.TestCase):
    def test_linux_pass_test1(self):
        row = self.build(self.k("linux-pass"), "debian13")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"], row["cell"], row["rule"], row["kind"]),
                         ("PASS", "pass", "holt:debian13", "test1", "run"))
        self.assertTrue(row["valid"], row["note"])
        self.assertEqual(row["origin"], "ht1:r4all:debian13:1:20261108T025034Z")   # a Test1 run's: with its start
        self.assertEqual(row["word"], "HoltTest1 r4all")
        self.assertIsNone(row["planned_key"])
        self.assertEqual(row["start"], "2026-11-08T02:50:34Z")
        self.assertEqual(row["wall_s"], 1166)   # 02:50:34 to the row's 03:10:00
        self.assertEqual(row["ram_peak_kib"], 2072352)
        self.assertEqual(row["counts"], {"PASS": 22, "FAIL": 0, "LIMIT": 0})
        self.assertTrue({n for n, v in row["needs"].items() if v == "PASS"} >= {
            "refuse-nomap", "refuse-root", "refuse-decoy", "first-last-mib", "fsmeta", "boots-by-itself",
            "boot-state", "health", "dump-judge", "stage:close", "no-write-without-commit"}, row["needs"])
        b = row["inputs"]["bin"]
        self.assertEqual(b["linux/bko-holt"], "sha256:f341270ccedbbe34446f9d4e11595150a7c7cf5a82c63c7458a2d8ed478d661d")
        self.assertEqual(b["linux/rustic-bko"], "sha256:" + RUSTIC["linux"])
        self.assertEqual(row["inputs"]["rescuer"]["rescuer/rescuer.qcow2"], "sha256:" + RESCUER)
        self.assertEqual(row["inputs"]["guest"]["debian13:generation"], "gen:" + GEN)
        self.assertIn("testvm/holttest1d/ht1.sh", row["inputs"]["harness"])
        self.assertIn("testvm/holttest1d/judge.py", row["inputs"]["judge"])
        self.assertIn("shared:cmp-run.sh", row["inputs"]["plumbing"])
        self.assertEqual(row["key"], keys.key("holt:debian13", row["inputs"]))
        self.assertEqual(row["meta"]["bin"]["linux/rustic-bko"]["set"], "bko-bin")
        self.assertEqual(row["meta"]["dumps"], {})   # the fixtures keep no dumps (R8)
        self.assertEqual(row["logs"].split(":", 1)[1], row["logs"][row["logs"].index(":") + 1:])

    def test_bsd_pass(self):
        row = self.build(self.k("bsd-pass"), "freebsd15", driver="ht1-bsd.sh")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["cell"], row["meta"]["kind"]), ("PASS", "holt:freebsd15", "bsd"))
        self.assertTrue(row["valid"], row["note"])
        self.assertIn("freebsd/bko-holt", row["inputs"]["bin"])
        self.assertEqual(row["inputs"]["bin"]["freebsd/rustic-bko"], "sha256:" + RUSTIC["freebsd"])
        self.assertEqual(row["inputs"]["rescuer"], {"freebsd15-ufs:generation": "gen:" + GEN})
        self.assertIn("testvm/holttest1d/ht1-bsd.sh", row["inputs"]["harness"])
        self.assertEqual(row["needs"]["fsmeta"], "PASS")   # mtree's line

    def test_offline_pass(self):
        row = self.build(self.k("offline-pass"), "sculpt2610", driver="ht1-offline.sh")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["meta"]["kind"]), ("PASS", "offline"))
        self.assertTrue(row["valid"], row["note"])
        h = row["inputs"]["harness"]
        for p in ("testvm/holttest1d/ht1-offline.sh", "testvm/sculpt-check.sh", "testvm/haiku/drive.py"):
            self.assertIn(p, h)
        self.assertEqual(list(row["inputs"]["rescuer"]), ["rescuer/rescuer.qcow2"])

    def test_linux_fail_early_stop_is_valid(self):
        row = self.build(self.k("linux-fail"), "fedora44-raid", rc=1, code=1, guests=["fedora44-raid"],
                         tree={"commit": "6fff54b", "committed": True, "dirty": {}, "copy": "synced"})
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"]), ("FAIL", "fail"))
        self.assertEqual(row["fails"], ["mount the source read-only"])
        self.assertEqual(row["needs"]["backup-mount"], "FAIL")
        self.assertTrue(row["valid"], row["note"])   # asked for all four phases, stopped after backup

    def test_term_is_lost(self):
        row = self.build(self.k("bsd-term"), "freebsd15-geli", driver="ht1-bsd.sh", rc=143, code=143,
                         guests=["freebsd15-geli", "freebsd15-ufs"])
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"]), ("LOST", "lost"))
        self.assertEqual(row["needs"].get("harness"), "FAIL")

    def test_overrun_is_harness(self):
        row = self.build(self.k("linux-overrun"), "mint22", rc=143, code=1, run="t2h-20261108T0500-0a1b")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"]), ("HARNESS", "harness"))
        self.assertIn("over its reservation", row["note"])

    def test_records_its_reserve(self):
        # The manifest's "reserved 3" (ht1-queue.sh's --reserve D), for the report's note on a peak over it
        row = self.complete_ok(self.build(self.k("linux-pass"), "debian13"))
        self.assertEqual(row["extra"]["reserve_gib"], [3.0, None])
        from t2lib import report
        self.assertIsNone(report.over_reserve(row))   # 2072352 KiB, under 3 GiB

    def test_swept_is_lost(self):
        # (No exit: LOST from kept.txt's swept: alone, not from a signal's exit code.)
        k = self.k("linux-swept")
        argv = ["--k", k, "--run", "t2h-20261108T0500-0a1b", "--gv", "arch", "--driver", "ht1.sh",
                "--now", "2026-11-08T03:10:00Z"]
        row = rows_holt.build(argv, FakeHostCtx(self.work, self.tmp, facts_for(["arch"])))
        self.complete_ok(row)
        self.assertIsNone(row["extra"]["rc"])
        self.assertEqual((row["verdict"], row["class"]), ("LOST", "lost"))
        self.assertIn("swept", row["note"])

    def test_overrun_after_result_is_pass(self):
        # ht_end: stopped over its reservation only after its RESULT line, "that verdict stands".
        k = self.k("linux-pass")
        wr(os.path.join(k, "logs", "kept.txt"), "overrun: records only, 2026-11-08T02:53:12Z; harness: RAM disk "
                                                "use 3.1 GiB over the 3 GiB reserved; deleted share\n")
        row = self.build(k, "debian13")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"]), ("PASS", "pass"))
        self.assertTrue(row["valid"], row["note"])
        self.assertIn("overran its reservation after its RESULT line", row["note"])

    def test_phases_unknown_is_invalid(self):
        k = self.k("linux-pass")
        rep_ = os.path.join(k, "report.txt")
        wr(rep_, "\n".join(x for x in rd(rep_).splitlines() if not x.startswith("HoltTest1 ")) + "\n")
        row = self.build(k, "debian13")
        self.assertEqual(row["verdict"], "PASS")
        self.assertFalse(row["valid"])
        self.assertIn("the phases it ran are unknown", row["note"])

    def test_holt_commit_only_for_a_code_build(self):
        # A HoltTest1 run's bko-holt is bin/'s, built by hand: the tree's commit isn't its source,
        # so plan.py's version-only rule must never read it as one (R14).
        row = self.build(self.k("linux-pass"), "debian13")
        self.assertEqual((row["meta"]["holt"]["code"], row["meta"]["holt"]["commit"]), (None, None))
        self.assertEqual(row["commit"], "7a322d1")

    def test_refused_and_lost(self):
        # (--k K given but a refusal reads no records: a dead run's R may still be there.)
        row = self.build(self.k("linux-fail"), "debian13", rc=2, code=2, extra=["--refused"])
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"], row["needs"]), ("HARNESS", "harness", {}))
        self.assertIn("refused before any phase", row["note"])
        self.assertEqual((row["start"], row["fails"], row["counts"]["PASS"]), ("2026-11-08T03:10:00Z", [], 0))
        row = self.build(os.path.join(self.tmp, "nothing"), "debian13", rc=1, code=1, extra=["--lost"])
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"]), ("LOST", "lost"))

    def cells(self, gv, planned=None, attempt=1, flake=None, cell=None, run="t2h-20261108T0300-abcd"):
        doc = {"run": run, "word": "HoltTest2 debian13", "attempt": attempt,
               "copy": {"id": "6fff54b", "path": WT, "commit": "6fff54b" + "0" * 33, "dirty": {}},
               "cells": {gv: {"cell": cell or rows_holt.cell_of(gv), "rule": "holt:code",
                              "reasons": ["holt code changed: holt/src/load/exec.rs"], "planned_key": planned,
                              "attempt": attempt, "rerun_of": "chopin-20261108T030000Z-0123abcd" if attempt == 2 else None,
                              "flake": flake, "limits_classed": []}}}
        p = os.path.join(self.tmp, f"cells-{attempt}.json")
        jdump(doc, p)
        os.environ["T2_CELLS"] = p
        os.environ["T2_RUN"] = run
        self.addCleanup(os.environ.pop, "T2_CELLS", None)
        self.addCleanup(os.environ.pop, "T2_RUN", None)
        return p

    def test_t2_row_planned_key(self):
        k = self.k("linux-pass")
        first = self.build(k, "debian13")
        self.cells("debian13", planned=first["key"])
        row = self.build(k, "debian13", run="t2h-20261108T0300-abcd")
        self.complete_ok(row)
        self.assertEqual(row["origin"], "ht1:t2h-20261108T0300-abcd:debian13:1")   # R7's: no start
        self.assertEqual((row["rule"], row["word"], row["run"]), ("holt:code", "HoltTest2 debian13",
                                                                  "t2h-20261108T0300-abcd"))
        self.assertEqual(row["planned_key"], row["key"])
        self.assertTrue(row["valid"], row["note"])
        self.cells("debian13", planned="f" * 64)
        row = self.build(k, "debian13", run="t2h-20261108T0300-abcd")
        self.assertFalse(row["valid"])
        self.assertIn("key differs from the plan's", row["note"])

    def test_attempt_two(self):
        k = self.k("linux-pass")
        self.cells("debian13", attempt=2)
        row = self.build(k, "debian13", run="t2h-20261108T0300-abcd-r2")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"], row["attempt"]), ("FLAKY-FAIL", "fail", 2))
        self.assertEqual(row["origin"], "ht1:t2h-20261108T0300-abcd-r2:debian13:2")
        self.assertEqual(row["run"], "t2h-20261108T0300-abcd")
        self.assertEqual(row["extra"]["rerun_of"], "chopin-20261108T030000Z-0123abcd")
        self.cells("debian13", attempt=2, flake={"why": "a known flake"})
        row = self.build(k, "debian13", run="t2h-20261108T0300-abcd-r2")
        self.assertEqual((row["verdict"], row["class"]), ("PASS", "known-flake"))

    def test_a_run_that_made_its_rescuer(self):
        # (ht1-bsd.sh's note names the copy; holt.run reruns the cell at its sum, and that
        # attempt 2's pass is a PASS, not a FLAKY-FAIL.)
        made = "/bkoscratch/holttest1d/rescuer/dragonfly6-newfsid.qcow2"
        k = self.k("bsd-pass")
        with open(os.path.join(k, "report.txt"), "a", encoding="utf-8") as f:
            f.write(f"note: made the one-time rescuer {made} (980M on /bkoscratch)\n")
        row = self.build(k, "freebsd15", driver="ht1-bsd.sh")
        self.assertEqual(row["extra"]["rescuer_made"], [made])
        self.assertEqual(row["verdict"], "PASS")
        row = self.build(self.k("bsd-pass"), "freebsd15", driver="ht1-bsd.sh")
        self.assertNotIn("rescuer_made", row["extra"])
        p = self.cells("freebsd15", attempt=2)
        doc = jload(p)
        doc["cells"]["freebsd15"]["rerun_why"] = "rescuer-made"
        jdump(doc, p)
        row = self.build(k, "freebsd15", driver="ht1-bsd.sh", run="t2h-20261108T0300-abcd-r2")
        self.complete_ok(row)
        self.assertEqual((row["verdict"], row["class"], row["attempt"]), ("PASS", "pass", 2))
        self.assertIn("attempt 1 made the one-time rescuer", row["note"])
        self.assertEqual(row["extra"]["rerun_why"], "rescuer-made")

    def test_classify_attempt_two(self):
        rep = {"result": "RESULT: PASS"}
        self.assertEqual(rows_holt.classify(rep, None, 0, 0, 2)[:2], ("FLAKY-FAIL", "fail"))
        self.assertEqual(rows_holt.classify(rep, None, 0, 0, 2, flake=True)[:2], ("PASS", "known-flake"))
        self.assertEqual(rows_holt.classify(rep, None, 0, 0, 2, rerun_why="rescuer-made"),
                         ("PASS", "pass", "attempt 1 made the one-time rescuer"))
        self.assertEqual(rows_holt.classify(rep, None, 0, 0, 1, rerun_why="rescuer-made")[:2], ("PASS", "pass"))
        self.assertEqual(rows_holt.classify({"result": "RESULT: FAIL (2 of 30)"}, None, 1, 1, 2,
                                            rerun_why="rescuer-made")[:2], ("FAIL", "fail"))

    # A shell error in a phase ends the driver's loop over them all, and a driver whose
    # ht1-lib.sh doesn't count them (test_ht1_phases.py) says RESULT: PASS (2026-12-23).
    def broken_off(self, name, began, ended):
        """NAME's records with the report of the phases BEGAN alone, and the phases.tsv rows of ENDED."""
        k = self.k(name)
        rep_, tsv = os.path.join(k, "report.txt"), os.path.join(k, "logs", "phases.tsv")
        out, phase = [], None
        for line in rd(rep_).splitlines(True):
            phase = line.split()[1].rstrip(":") if line.startswith("== ") else None if line.startswith("RAM disk") else phase
            if phase is None or phase in began:
                out.append(line)
        wr(rep_, "".join(out))
        wr(tsv, "".join(x for x in rd(tsv).splitlines(True) if x.split("\t")[0] in ("phase",) + ended))
        return k

    def test_a_pass_of_phases_that_never_ended_is_harness(self):
        for name, gv, driver in (("linux-pass", "debian13", "ht1.sh"), ("bsd-pass", "freebsd15", "ht1-bsd.sh"),
                                 ("offline-pass", "sculpt2610", "ht1-offline.sh")):
            with self.subTest(driver=driver):
                all4 = tuple(rows_holt.ALL_PHASES)
                row = self.build(self.broken_off(name, all4, all4), gv, driver=driver)
                self.assertEqual((row["verdict"], row["valid"]), ("PASS", True), row["note"])
                row = self.build(self.broken_off(name, all4[:3], all4[:2]), gv, driver=driver)
                self.complete_ok(row)
                self.assertEqual((row["extra"]["result"], row["verdict"], row["class"]), ("RESULT: PASS", "HARNESS", "harness"))
                self.assertIn("RESULT: PASS, but phase rebuild never ended; phase verify never ran", row["note"])
                self.assertEqual(row["needs"]["harness"], "FAIL")

    def test_a_pass_without_its_phases_tsv_is_harness(self):
        for text in (None, "", "\0\0\0"):
            k = self.k("linux-pass")
            tsv = os.path.join(k, "logs", "phases.tsv")
            os.remove(tsv) if text is None else wr(tsv, text)
            row = self.build(k, "debian13")
            self.assertEqual(row["verdict"], "HARNESS")
            self.assertIn("; ".join(f"phase {p} never ended" for p in rows_holt.ALL_PHASES), row["note"])

    def test_a_refusal_variants_two_phases(self):
        two = ("source", "rebuild")
        for ended, want in ((two, "PASS"), (("source",), "HARNESS")):
            k = self.broken_off("linux-pass", two, ended)
            rep_ = os.path.join(k, "report.txt")
            wr(rep_, rd(rep_).replace("phases: source backup rebuild verify", "phases: source rebuild"))
            row = self.build(k, "debian13-nearfull")
            self.assertEqual(row["verdict"], want, row["note"])
            self.assertNotIn("not source and rebuild", row["note"] or "")

    def test_a_rerun_in_k_is_judged_by_its_own_phases(self):
        # HT_RAM=0: a rerun of later phases adds its rows to phases.tsv, and ht1-bsd.sh its lines to
        # report.txt too: the row is the last run's, never the attempt's before it.
        for driver, name, gv in (("ht1-bsd.sh", "bsd-pass", "freebsd15"), ("ht1.sh", "linux-pass", "debian13")):
            with self.subTest(driver=driver):
                k = self.k(name)
                rep_, tsv = os.path.join(k, "report.txt"), os.path.join(k, "logs", "phases.tsv")
                first = rd(rep_).replace("PASS the dumps agree", "FAIL the dumps differ").replace("RESULT: PASS", "RESULT: FAIL (1)")
                self.assertIn("FAIL the dumps differ", first)
                again = (f"HoltTest1 {gv}, run r4all, 2026-11-08T03:00:00Z, phases: verify\n== verify\nPASS the dumps agree (0 fields)\n"
                         "RAM disk: peak 0.1 GiB, reserved 3 GiB; memory: not measured (no reservation's scope)\nRESULT: PASS\n")
                wr(rep_, (first if driver == "ht1-bsd.sh" else "") + again)
                row = self.build(k, gv, driver=driver)   # (the rerun's own verify broke off: the row there is the first's)
                self.assertEqual(row["verdict"], "HARNESS")
                self.assertIn("RESULT: PASS, but phase verify never ended", row["note"])
                wr(tsv, rd(tsv) + "verify\t2026-11-08T03:00:01Z\t60\t1024\t1024\t3\tdisk\t0\n")
                row = self.build(k, gv, driver=driver)
                self.complete_ok(row)
                self.assertEqual((row["verdict"], row["valid"], row["start"]), ("PASS", False, "2026-11-08T03:00:00Z"))
                self.assertIn("phases verify, not all four", row["note"])
                self.assertEqual((row["counts"]["PASS"], row["counts"]["FAIL"], row["fails"]), (1, 0, []))

    def test_phase_gaps(self):
        def gaps(asked, began, ended, start="2026-11-08T02:00:00Z"):
            rep = rows_holt.parse_report(f"HoltTest1 x, run r, 2026-11-08T02:00:00Z, phases: {asked}\n"
                                         + "".join(f"== {p}: x\n" for p in began.split()) + "RESULT: PASS\n")
            return rows_holt.phase_gaps(rep, [{"phase": p, "start_utc": start} for p in ended.split()])
        four = "source backup rebuild verify"
        self.assertIsNone(gaps(four, four, four))
        self.assertEqual(gaps(four, four, "source backup rebuild"), "RESULT: PASS, but phase verify never ended")
        self.assertEqual(gaps(four, "source backup rebuild", four), "RESULT: PASS, but phase verify never ran")
        # (A run from source has every row: a clock set back as it began takes none away.)
        self.assertIsNone(gaps(four, four, four, start="2026-11-08T01:59:59Z"))
        self.assertIsNotNone(gaps("verify", "verify", "verify", start="2026-11-08T01:59:59Z"))
        # Phases asked for twice (by hand).
        twice = "source live rebuild verify rebuild verify"
        self.assertIsNone(gaps(twice, twice, twice))
        self.assertEqual(gaps(twice, "source live rebuild verify rebuild", "source live rebuild verify"),
                         "RESULT: PASS, but phase rebuild never ended; phase verify never ran")
        self.assertIsNone(rows_holt.phase_gaps(rows_holt.parse_report("RESULT: PASS\n"), []))   # (no header: invalid, build() says)

    def test_classify_gaps(self):
        rep, why = {"result": "RESULT: PASS"}, "RESULT: PASS, but phase verify never ran"
        for attempt, kw in ((1, {}), (2, {}), (2, {"flake": True}), (2, {"rerun_why": "host-lost"})):
            self.assertEqual(rows_holt.classify(rep, "pass: records only", 0, 0, attempt, gaps=why, **kw), ("HARNESS", "harness", why))
        self.assertEqual(rows_holt.classify(rep, "overrun: records only; harness: x", 0, 0, gaps=why), ("HARNESS", "harness", why))
        # A run that says no PASS is what it was: its phases weren't all to run.
        self.assertEqual(rows_holt.classify({"result": "RESULT: FAIL (1)"}, None, 1, 1, gaps=why)[:2], ("FAIL", "fail"))
        self.assertEqual(rows_holt.classify(rep, "swept: records only", None, None, gaps=why)[:2], ("LOST", "lost"))
        self.assertEqual(rows_holt.classify(rep, None, 143, 143, gaps=why)[:2], ("LOST", "lost"))

    def test_the_pins_image_line_is_checked_under_its_key_name(self):
        # (+img keys the pin as rescuer/img-PLAT, keys.py's @image: a re-pin during the run is seen)
        self.assertEqual(rows_holt.rescuer_name("/bkoscratch/test2/img-pin/netbsd/rescuer.img"), "rescuer/img-netbsd")
        self.assertEqual(rows_holt.rescuer_name("/bkoscratch/holttest1d/rescuer/rescuer.qcow2"), "rescuer/rescuer.qcow2")
        self.assertEqual(rows_holt.rescuer_name("/x/img-pin/linux/rescuer.img.tmp.1"), "rescuer/rescuer.img.tmp.1")

    def test_invalid_runs(self):
        row = self.build(self.k("linux-pass", env={"HT_QUICK": "1"}), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("HT_QUICK=1", row["note"])
        row = self.build(self.k("linux-pass", seeded=True), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("earlier attempt", row["note"])
        row = self.build(self.k("linux-pass", changed="testvm/vm-mount"), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("changed during the run: testvm/vm-mount", row["note"])
        rep = os.path.join(self.k("linux-pass"), "report.txt")
        t = rd(rep).replace("phases: source backup rebuild verify", "phases: rebuild verify")
        wr(rep, t)
        row = self.build(os.path.dirname(rep), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("phases rebuild verify, not all four", row["note"])
        # A refusal variant's whole run is source and rebuild.
        t = rd(rep).replace("phases: rebuild verify", "phases: source rebuild")
        wr(rep, t)
        self.assertIn("phases source rebuild, not all four", self.build(os.path.dirname(rep), "debian13")["note"])
        self.assertNotIn("phases", self.build(os.path.dirname(rep), "debian13-nearfull")["note"] or "")
        self.assertEqual(rows_holt.cell_of("debian13-nearfull"), "holt:debian13+nearfull")

    def test_reformat(self):
        """HT_REFORMAT: a +reformat-TYPE cell's own /=TYPE counts (ht1.sh sets it from HT_VARIANT);
        on a plain run, or another than its cell's, it is a by-hand run's, which never counts."""
        self.assertTrue(self.build(self.k("linux-pass"), "debian13")["valid"])
        row = self.build(self.k("linux-pass", env={"HT_REFORMAT": "/=ext4"}), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("HT_REFORMAT=/=ext4", row["note"])
        self.assertEqual(rows_holt.cell_of("debian13-reformat-ext4", "reformat-ext4"), "holt:debian13+reformat-ext4")

    def test_nvram_and_boot_each_disk(self):
        """HT_NVRAM=1 loads without --no-nvram (proxmox.md P6's pve6-6..9): debug.  HT_BOOT_EACH_DISK=0
        drops a check, so it is too; =1 only adds one, so that row counts."""
        self.assertTrue(self.build(self.k("linux-pass"), "debian13")["valid"])
        row = self.build(self.k("linux-pass", env={"HT_NVRAM": "1"}), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("set for debugging or tests: HT_NVRAM=1", row["note"])
        row = self.build(self.k("linux-pass", env={"HT_BOOT_EACH_DISK": "0"}), "debian13")
        self.assertFalse(row["valid"])
        self.assertIn("HT_BOOT_EACH_DISK=0", row["note"])
        row = self.build(self.k("linux-pass", env={"HT_BOOT_EACH_DISK": "1"}), "debian13")
        self.assertTrue(row["valid"], row["note"])

    def test_stall_limits(self):
        """The watchdog's limits (ht1-lib.sh): any HT_STALL_MIN, 0 too, and the tests' HT_STALL_SEC,
        HT_STALL_TICK and HT_STALL_CPU make a by-hand run's row, which never counts."""
        for k, v in (("HT_STALL_MIN", "0"), ("HT_STALL_MIN", "30"), ("HT_STALL_SEC", "12"),
                     ("HT_STALL_TICK", "2"), ("HT_STALL_CPU", "2")):
            row = self.build(self.k("linux-pass", env={k: v}), "debian13")
            self.assertFalse(row["valid"], k)
            self.assertIn(f"set for debugging or tests: {k}={v}", row["note"])

    def test_code_dir_and_variant(self):
        code = "c" * 64
        hb = os.path.join(self.tmp, "holt-bin", code)
        os.makedirs(hb)
        k = self.k("linux-pass", env={"HT_HOLT_BIN": hb, "HT_VARIANT": "oneshot"}, drop_env=("HT_VARIANT",),
                   holt_bin=hb)
        wr(os.path.join(hb, "SHA256SUMS"),
           "f341270ccedbbe34446f9d4e11595150a7c7cf5a82c63c7458a2d8ed478d661d *bko-holt\n")
        row = self.build(k, "debian13-oneshot", guests=["debian13"])
        self.complete_ok(row)
        self.assertEqual(row["cell"], "holt:debian13+oneshot")
        self.assertEqual(row["inputs"]["bin"]["linux/bko-holt"], "code:" + code)
        self.assertEqual(row["meta"]["holt"]["code"], code)
        self.assertTrue(row["valid"], row["note"])
        base = self.build(self.k("linux-pass"), "debian13")
        self.assertNotEqual(row["key"], base["key"])
        wr(os.path.join(hb, "bko-holt"), "another build")   # the set's binary, replaced during the run
        row = self.build(k, "debian13-oneshot", guests=["debian13"])
        self.assertFalse(row["valid"])
        self.assertIn("bko-holt changed during the run", row["note"])
        os.remove(os.path.join(hb, "bko-holt"))
        wr(os.path.join(hb, "SHA256SUMS"), "e" * 64 + " *bko-holt\n")
        row = self.build(k, "debian13-oneshot", guests=["debian13"])
        self.assertFalse(row["valid"])
        self.assertIn("SHA256SUMS", row["note"])
        wr(os.path.join(hb, "SHA256SUMS"), "")   # no line for the platform: nothing vouches for the binary
        row = self.build(k, "debian13-oneshot", guests=["debian13"])
        self.assertFalse(row["valid"])
        self.assertIn("has no SHA256SUMS line for linux/bko-holt", row["note"])

    def test_plan_and_row_keys_agree(self):
        # The planner's key (plan.py's opts for holt: rustic_set bko-bin, CODE from the tree)
        # and the row's (HT_HOLT_BIN=.../CODE) on the same facts: equal, or every HoltTest2 row
        # would be invalid.
        src = keys.TreeSource(WT)
        code = keys.holt_code(src)
        hb = os.path.join(self.tmp, "holt-bin", code)
        os.makedirs(hb)
        wr(os.path.join(hb, "SHA256SUMS"),
           "f341270ccedbbe34446f9d4e11595150a7c7cf5a82c63c7458a2d8ed478d661d *bko-holt\n")
        facts = facts_for(["debian13"])
        for cell, gv, var in (("holt:debian13", "debian13", None), ("holt:debian13+oneshot", "debian13-oneshot", "oneshot")):
            env = {"HT_HOLT_BIN": hb}
            if var:
                env["HT_VARIANT"] = var
            k = self.k("linux-pass", env=env, drop_env=("HT_VARIANT",), holt_bin=hb)
            row = self.build(k, gv, facts=facts)
            planned = keys.resolve(cell, src, facts, keys.Specs(src), {"rustic_set": "bko-bin"})
            self.assertEqual(row["inputs"], planned.inputs, cell)
            self.assertEqual(row["key"], planned.key, cell)
            self.assertEqual(row["meta"]["holt"]["code"], code)

    def test_row_key_has_the_build_kind_its_set_records(self):
        """img-speed.md I12: the row keys the build kind CODE/build-PLAT.json records for the
        binary used, as the plan keys builds.json's: a cross build's row has the cross key."""
        src = keys.TreeSource(WT)
        code = keys.holt_code(src)
        hb = os.path.join(self.tmp, "holt-bin", code)
        os.makedirs(hb)
        used = "f341270ccedbbe34446f9d4e11595150a7c7cf5a82c63c7458a2d8ed478d661d"
        wr(os.path.join(hb, "SHA256SUMS"), used + " *bko-holt\n")
        facts = facts_for(["debian13"])
        k = self.k("linux-pass", env={"HT_HOLT_BIN": hb}, holt_bin=hb)
        kind = "cross:1.94.1:x@0123456789ab"
        for info, want, ok in (({"sha256": used}, {}, True),                                # a VM build's info
                               ({"sha256": used, "kind": "cross", "build": kind}, {"linux": kind}, True),
                               ({"sha256": "0" * 64, "kind": "cross", "build": kind}, None, False)):
            wr(os.path.join(hb, "build-linux.json"), json.dumps(info))
            row = self.build(k, "debian13", facts=facts)
            if not ok:
                self.assertFalse(row["valid"])
                self.assertIn("build-linux.json doesn't name the bko-holt used", row["note"])
                continue
            planned = keys.resolve("holt:debian13", src, facts, keys.Specs(src),
                                   {"rustic_set": "bko-bin", **({"holt_build": want} if want else {})})
            self.assertEqual(row["key"], planned.key, info)
            self.assertEqual("linux/bko-holt-build" in row["inputs"]["bin"], bool(want))

    def test_an_img_row_checks_the_pins_bko_holt_against_the_key(self):
        pin = "/bkoscratch/test2/img-pin/linux/bko-holt"
        f = facts_for(["debian13", "freebsd15-ufs", "netbsd11", "haiku6"])
        f["images"] = {"linux": {"bins": {"bko-holt": "a" * 64, "rustic-bko": RUSTIC["linux"], "restic-bko": "d" * 64},
                                 "pin": {"sha256": "c" * 64, "current": True, "bins_stale": False}}}
        for used, bad in (("a" * 64, False), ("0" * 64, True)):
            k = self.k("linux-pass", env={"HT_VARIANT": "img", "HT_HOLT": pin}, drop_env=("HT_VARIANT",))
            mp = os.path.join(k, "logs", "manifest.txt")
            wr(mp, rd(mp) + f"sha256 {used} {pin}\n")
            row = self.build(k, "debian13-img", facts=f)
            self.assertEqual(row["cell"], "holt:debian13+img")
            self.assertEqual(row["inputs"]["bin"]["linux/bko-holt"], "sha256:" + "a" * 64)
            if bad:
                self.assertFalse(row["valid"])
                self.assertIn("isn't the image's aaaaaaaaaaaa", row["note"])
            else:
                self.assertNotIn("isn't the image's", row["note"] or "")

    # --- +rescue (docs/design/rescue-tui.md "The +rescue cells") ---

    USED = {"linux": "f341270ccedbbe34446f9d4e11595150a7c7cf5a82c63c7458a2d8ed478d661d"}    # the fixtures' bko-holt
    PIN = "/bkoscratch/test2/img-pin"

    def rescue_facts(self, plat, rescue="5" * 64):
        """A host whose rescue-bin has bko-rescue RESCUE, and PLAT's image another and another bko-holt."""
        f = facts_for(["debian13", "freebsd15", "freebsd15-ufs", "netbsd11", "haiku6"])
        f["rescue_bin"] = {"sums": {plat: rescue}, "commits": {}}
        f["images"] = {plat: {"bins": {"bko-holt": "a" * 64, "bko-rescue": "b" * 64, "rustic-bko": RUSTIC[plat]},
                              "pin": {"sha256": "c" * 64, "current": True, "bins_stale": False}}}
        return f

    def rescue_k(self, plat, rescue="5" * 64, holt=None, now=True, drove=None, code=True):
        """(K, CODE) of a +rescue run: its manifest, and logs/rescue-image.txt as the drivers write it
        (ht1.sh sha256sum's lines, ht1-bsd.sh "PATH HEX") with the image's two binaries before and, NOW,
        as the run drove them.  Not CODE: a run by hand, on the pin's own two."""
        name, bsd = ("linux-pass", False) if plat == "linux" else ("bsd-pass", True)
        if bsd:
            text = rd(os.path.join(FX, name, "logs", "manifest.txt"))
            self.USED = dict(self.USED, **{plat: re.search(r"(?m)^sha256 ([0-9a-f]{64}) /bkoscratch/\S+/bko-holt$", text).group(1)})
        code = keys.holt_code(keys.TreeSource(WT)) if code else None
        hb = os.path.join(self.tmp, "holt-bin", code) if code else f"{self.PIN}/{plat}"
        rfile = f"/home/m/backotter-work/rescue-bin/{plat}/bko-rescue" if code else f"{self.PIN}/{plat}/bko-rescue"
        hfile = f"{hb}/{plat}/bko-holt" if code and bsd else f"{hb}/bko-holt"
        env = {"HT_VARIANT": "rescue", "HT_RUSTIC": f"{self.PIN}/{plat}/rustic-bko"}
        if not code:
            env["HT_HOLT"] = hfile
        else:
            env.update(HT_HOLT_BIN=hb, HT_RESCUE_BIN=rfile, HT_RESCUE_HOLT=hfile)
            os.makedirs(hb, exist_ok=True)
            wr(os.path.join(hb, "SHA256SUMS"), f"{self.USED[plat]} *{plat + '/' if bsd else ''}bko-holt\n")
        k = self.k(name, env=env, drop_env=("HT_VARIANT", "HT_HOLT", "HT_RUSTIC"))
        mp = os.path.join(k, "logs", "manifest.txt")
        wr(mp, rd(mp) + f"sha256 {self.USED[plat]} {hfile}\nsha256 {rescue} {rfile}\n")
        line = (lambda h, p: f"{p} {h}") if bsd else (lambda h, p: f"{h}  {p}")
        both = lambda r, h: [line(r, "/usr/local/bin/bko-rescue"), line("9" * 64, "/usr/lib/backotter/console"),
                             line(h, "/usr/local/bin/bko-holt")]
        text = ["image: bko-rescue 0.1.0"] + ["holt: bko-holt 0.2.6"] * bsd + both("b" * 64, "a" * 64)
        if now:
            text += ["now: bko-rescue 0.1.1"] + ["holt now: bko-holt 0.2.7"] * bsd + both(drove or rescue, holt or self.USED[plat])
        wr(os.path.join(k, "logs", "rescue-image.txt"), "\n".join(text) + "\n")
        return k, code

    def test_a_rescue_row_names_the_binaries_its_run_drove(self):
        src = keys.TreeSource(WT)
        for plat, g, drv in (("linux", "debian13", "ht1.sh"), ("freebsd", "freebsd15", "ht1-bsd.sh")):
            k, code = self.rescue_k(plat)
            f = self.rescue_facts(plat)
            row = self.build(k, f"{g}-rescue", driver=drv, facts=f)
            self.complete_ok(row)
            self.assertEqual((row["verdict"], row["cell"]), ("PASS", f"holt:{g}+rescue"))
            self.assertTrue(row["valid"], row["note"])
            self.assertEqual(row["inputs"]["bin"], {f"{plat}/bko-holt": "code:" + code, f"{plat}/bko-rescue": "sha256:" + "5" * 64})
            self.assertEqual(row["meta"]["rescue"], {"sha256": "5" * 64, "version": "bko-rescue 0.1.1", "ui": "plain",
                                                     "src": f"/home/m/backotter-work/rescue-bin/{plat}/bko-rescue"})
            self.assertEqual(row["meta"]["holt"]["sha256"], {plat: self.USED[plat]})
            self.assertEqual(row["meta"]["img"]["sha256"], "c" * 64)
            self.assertEqual(row["inputs"]["rescuer"][f"rescuer/img-{plat}"], "sha256:" + "c" * 64)
            # the plan's key is the row's: a HoltTest2 run's row is valid
            planned = keys.resolve(row["cell"], src, f, keys.Specs(src), {"rustic_set": "bko-bin"})
            self.assertEqual(row["inputs"], planned.inputs)
            self.assertEqual(row["key"], planned.key)

    def test_a_rescue_row_of_another_bko_rescue_than_planned(self):
        """rescue-bin refreshed between the plan and the run: the row names what the run drove, not the plan's."""
        k, _ = self.rescue_k("linux", rescue="6" * 64)
        row = self.build(k, "debian13-rescue", facts=self.rescue_facts("linux"))
        self.assertEqual(row["inputs"]["bin"]["linux/bko-rescue"], "sha256:" + "6" * 64)
        planned = keys.resolve(row["cell"], keys.TreeSource(WT), self.rescue_facts("linux"), None, {"rustic_set": "bko-bin"})
        self.assertNotEqual(row["key"], planned.key)

    def test_a_rescue_pass_that_cant_say_what_it_drove_is_invalid(self):
        for kw, why in (({"now": False}, "no bko-rescue sha256 in logs/rescue-image.txt"),
                        ({"holt": "0" * 64}, "the image ran bko-holt 000000000000, not the run's")):
            k, _ = self.rescue_k("linux", **kw)
            row = self.build(k, "debian13-rescue", facts=self.rescue_facts("linux"))
            self.assertFalse(row["valid"], kw)
            self.assertIn(why, row["note"])
        # (a run that ended before the rebuild names the one it was to put there: the manifest's)
        k, _ = self.rescue_k("linux", now=False)
        os.remove(os.path.join(k, "logs", "rescue-image.txt"))
        rp = os.path.join(k, "report.txt")
        wr(rp, rd(rp).replace("RESULT: PASS", "FAIL source boots: no SSH\nRESULT: FAIL (1)"))
        row = self.build(k, "debian13-rescue", rc=1, code=1, facts=self.rescue_facts("linux"))
        self.assertEqual((row["verdict"], row["inputs"]["bin"]["linux/bko-rescue"]), ("FAIL", "sha256:" + "5" * 64))
        self.assertTrue(row["valid"], row["note"])
        # and a refusal the host's rescue-bin's, as planned
        row = self.build(k, "debian13-rescue", rc=2, code=2, extra=["--refused"], facts=self.rescue_facts("linux"))
        self.assertEqual((row["verdict"], row["inputs"]["bin"]["linux/bko-rescue"]), ("HARNESS", "sha256:" + "5" * 64))

    def test_a_rescue_run_by_hand_tests_the_pins_own_two(self):
        """HoltTest1's, with no HT_RESCUE_BIN or HT_RESCUE_HOLT: evidence for that image's own pair."""
        k, _ = self.rescue_k("linux", rescue="b" * 64, code=False)
        row = self.build(k, "debian13-rescue", facts=self.rescue_facts("linux"))
        self.complete_ok(row)
        self.assertEqual((row["cell"], row["rule"], row["valid"]), ("holt:debian13+rescue", "test1", True), row["note"])
        self.assertEqual(row["inputs"]["bin"], {"linux/bko-holt": "sha256:" + self.USED["linux"],
                                                "linux/bko-rescue": "sha256:" + "b" * 64})
        self.assertEqual(row["meta"]["rescue"]["src"], self.PIN + "/linux/bko-rescue")

    def test_tree_moved(self):
        # The manifest's tree 7a322d1 against the tree's commit now.
        row = self.build(self.k("linux-pass"), "debian13", tree={"commit": "6ad28d7", "committed": True, "dirty": {},
                                                               "copy": "synced"})
        self.assertFalse(row["valid"])
        self.assertIn("the tree changed during the run (tree 7a322d1 at its start, 6ad28d7 now)", row["note"])
        row = self.build(self.k("linux-pass"), "debian13", tree={"commit": "7a322d1" + "0" * 33, "committed": True,
                                                               "dirty": {}, "copy": "7a322d1"})
        self.assertTrue(row["valid"], row["note"])

    def test_dirty_copy(self):
        tree = {"commit": "7a322d1" + "0" * 33, "committed": False, "dirty": {"testvm/holttest1d/ht1.sh": "d" * 64},
                "copy": "7a322d1.d0123abcd"}
        row = self.build(self.k("linux-pass"), "debian13", tree=tree)
        self.complete_ok(row)
        self.assertEqual((row["committed"], row["copy"]), (False, "7a322d1.d0123abcd"))
        self.assertEqual(row["dirty"], tree["dirty"])
        self.assertIn("the tree changed during the run (tree 7a322d1 at its start, 7a322d1.dirty now)", row["note"])

    def test_needs_names(self):
        cases = {
            "load refuse-decoy: refused, but not for the decoy's filesystem": "refuse-decoy",
            "status after the one-command rebuild: next: format": "status:oneshot",
            "status after assemble: assemble  todo": "status:assemble",
            "load oneshot (exit 0)": "stage:oneshot",
            "mtree: 3 differences: x": "fsmeta",
            "attributes: the source's 3 are the restored tree's (1 acl, 1 system, 1 user)": "attributes",
            "attributes: 1 differences: missing: link ./x/load boot ./mtree: ": "attributes",
            "the restored pool zroot imported from all its disks (ONLINE, 2 of 2 disks)": "verify-pool",
            "restored arrays degraded as the source's: md127 raid1 [U_]": "degraded-arrays",
            "source's arrays degraded: md127 raid1 [U_]": "source-degraded",
            "the source's pool zroot imported from all its disks (ONLINE, 2 of 2 disks)": "backup-mount",
            "dump of the restored disks: x": "restored-dump",
            "the decoy changed (logs/edges-before.txt, edges-end.txt)": "decoy",
            # illumos' inactive boot environments: a check's PASS and FAIL lines, one need.
            "old boot environment activated and booted (oi-1): / is r/ROOT/oi-1, illumos-x, beadm's flags, bootfs and boot state as on the source (0 services down on both)": "old-be-boot",
            "old boot environment activated and booted (oi-1): not as on the source: < x": "old-be-boot",
            "old boot environment activated and booted (oi-1): no SSH after the restored disk's reboot (logs/restored-serial.log)": "old-be-boot",
            "old boot environment activated (oi-1): beadm's flags and bootfs aren't the source's: < x": "old-be-boot",
            "activation pending on the source: the restored disk boots r/ROOT/oi-1, its bootfs (x)": "pending-be-boot",
            "activation pending on the source: its services aren't the source's: x": "pending-be-boot",
            "the restored /var/run, under its tmpfs: empty, its mode, owner and time the backup's": "be-var-run",
            "the restored /var/run, under its tmpfs: want d 755 0 3 0 and nothing in it, it has x": "be-var-run",
            "the boot environments' datasets (judge.py bes): DIFF x": "be-datasets",
            "mtree: boot environment oi-1: 2 differences: x": "fsmeta",
            "boot state: source x, restored y": "boot-state",
            "boot state as the source's (0 services down on both)": "boot-state",
            # HT_VARIANT=rescue's: what bko-rescue did first, whatever a FAIL quotes of its screen
            "bko-rescue (bko-rescue 0.1.0, sha256 5b7dcf4669cf, the pin's; plain) restored h onto vda=vdb over the serial console (x)": "bko-rescue",
            "bko-rescue over the serial console (bko-rescue 0.1.0, sha256 5b7dcf4669cf, the pin's; plain): boot state not shown (rc 1; x)": "bko-rescue",
            "config partition: h's system.json (install ID x, the source's dump as its layout) on the image's BACKOTTER partition": "rescue-config",
            "rescue image: HT_RESCUE_BIN's bko-rescue couldn't be put on it (logs/rescuer-setup.log)": "rescue-image",
            "status after bko-rescue's restore: next: format": "status:rescue",
            "something new: odd": "other:something-new",
        }
        for text, want in cases.items():
            self.assertEqual(rows_holt.need_of(text), want, text)

    def test_backfill_rows(self):
        ce = {"cell": "holt:debian13+oneshot", "rule": "holt:code", "reasons": ["x"], "planned_key": "a" * 64}
        for rc, kept, want in ((2, "", "HARNESS"), (143, "", "LOST"), (0, "swept: records only (the run died)", "LOST")):
            r = rows_holt.backfill_row("chopin", "t2h-20261108T0300-abcd", "t2h-20261108T0300-abcd", "debian13-oneshot",
                                       1, rc, kept, "2026-11-08T03:00:00Z", ce, "HoltTest2D",
                                       copy={"id": "6fff54b", "commit": "6fff54b"}, logs="chopin:/k")
            c = self.complete_ok(r)
            self.assertEqual((c["verdict"], c["valid"], c["origin"], c["planned_key"]),
                             (want, False, "ht1:t2h-20261108T0300-abcd:debian13-oneshot:1", "a" * 64))


class U52Todo(unittest.TestCase):
    class PC:
        def __init__(self, cell, rule="holt:code", reasons=(), keys_=None):
            self.cell, self.rule, self.reasons, self.keys, self.status, self.family = cell, rule, list(reasons), \
                dict(keys_ or {}), "due", "holt"

    def test_names(self):
        for cell, gv in (("holt:debian13", "debian13"), ("holt:debian13-stack+bigger", "debian13-stack-bigger"),
                         ("holt:ubuntu26-raid+degraded", "ubuntu26-raid-degraded"), ("holt:omnios58-mirror", "omnios58-mirror")):
            self.assertEqual(rows_holt.gv_of(cell), gv)
            self.assertEqual(rows_holt.cell_of(gv), cell)
        self.assertEqual(rows_holt.cell_of("debian13-oneshot", "oneshot"), "holt:debian13+oneshot")
        for cell, gv in (("holt:debian13+reformat-ext4", "debian13-reformat-ext4"),
                         ("holt:void-musl+reformat-xfs", "void-musl-reformat-xfs")):
            self.assertEqual(rows_holt.gv_of(cell), gv)
            self.assertEqual(rows_holt.cell_of(gv), cell)
            self.assertEqual(rows_holt.cell_of(gv, cell.partition("+")[2]), cell)
        self.assertEqual(holt.todo_line("holt:debian13-stack+bigger"), "debian13-stack+bigger")
        self.assertEqual(holt.base_guest("holt:debian13-stack+bigger"), "debian13-stack")

    def test_order_groups(self):
        pcs = [self.PC("holt:mint22"), self.PC("holt:debian13", "canary:plumbing"),
               self.PC("holt:rocky10", "holt:plan-diff"), self.PC("holt:arch", "holt:code", ["x; holt:plan-diff (format)"]),
               self.PC("holt:debian13-stack+bigger", "holt:variants"), self.PC("holt:redox", "canary:host")]
        self.assertEqual(holt.order_groups(pcs), [["holt:debian13", "holt:redox"],
                                                  ["holt:rocky10", "holt:arch", "holt:debian13-stack+bigger"],
                                                  ["holt:mint22"]])

    def test_img_longest_first(self):
        # img-speed.md §10 (I9): the panel's longest line first, not last by its small D; the
        # other lines keep the D order's places.
        d_order = ["ubuntu24", "guix15+img", "debian12", "omnios58+img", "dragonfly6+img", "haiku6+img"]
        walls = {"guix15+img": 330, "omnios58+img": 790, "dragonfly6+img": 958, "haiku6+img": 186,
                 "ubuntu24": 2000, "debian12": 100}
        self.assertEqual(holt.img_longest_first(d_order, walls),
                         ["ubuntu24", "dragonfly6+img", "debian12", "omnios58+img", "guix15+img", "haiku6+img"])
        # (+rescue lines, the pinned image's too, are in the same order)
        self.assertEqual(holt.img_longest_first(["guix15+img", "debian13", "omnios60+rescue", "haiku6+rescue"],
                                                {"guix15+img": 330, "omnios60+rescue": 1286, "haiku6+rescue": 311, "debian13": 9999}),
                         ["omnios60+rescue", "debian13", "guix15+img", "haiku6+rescue"])
        # (no estimate counts as 0; ties keep the D order; no +img line: as given)
        self.assertEqual(holt.img_longest_first(["a+img", "b+img", "c+img"], {"c+img": 5}), ["c+img", "a+img", "b+img"])
        self.assertEqual(holt.img_longest_first(["x", "y"], {"y": 9}), ["x", "y"])

    def test_only_elsewhere(self):
        both = {"chopin": "k", "cinqcent": "k"}
        pcs = [self.PC("holt:openbsd8", keys_={"chopin": "k"}), self.PC("holt:dragonfly6", keys_={"cinqcent": "k"}),
               self.PC("holt:redox", keys_={"cinqcent": "k"}), self.PC("holt:debian13", keys_=both),
               self.PC("holt:debian13-stack", keys_={"chopin": "k"}),
               self.PC("holt:debian13-stack+bigger", keys_={"chopin": "k"}), self.PC("holt:mint22")]
        oe = holt.only_elsewhere(pcs, ["chopin", "cinqcent"])
        self.assertEqual(oe, {"chopin": ["dragonfly6", "redox"], "cinqcent": ["debian13-stack", "openbsd8"]})
        # classes.json's pins hold even for a cell the plan gave no keys.
        pcs = [self.PC("holt:openbsd8"), self.PC("holt:mint22")]
        self.assertEqual(holt.only_elsewhere(pcs, ["chopin", "cinqcent"], {"openbsd8": "chopin"}),
                         {"chopin": [], "cinqcent": ["openbsd8"]})

    def test_platforms(self):
        sf = keys.Specs(keys.TreeSource(WT)).get("holt")
        cells = ["holt:debian13", "holt:redox", "holt:freebsd15", "holt:alpinebsd", "holt:omnios60-mirror",
                 "holt:haiku6", "holt:debian13+oneshot"]
        self.assertEqual(holt.needed_platforms(sf, cells), ["freebsd", "haiku", "illumos", "linux", "netbsd"])
        self.assertEqual(holt.holt_rel("linux"), "bko-holt")
        self.assertEqual(holt.holt_rel("freebsd"), "freebsd/bko-holt")

    def test_reserve(self):
        self.assertEqual(holt.reserve_gib([]), 3.0)
        self.assertEqual(holt.reserve_gib([2 << 20]), 2.5)       # 1.1 x 2 GiB + 0.25 = 2.45, up to 2.5
        self.assertEqual(holt.reserve_gib([1000, 2000]), 1.0)    # at least 1 GiB

    def test_build_info(self):
        code = "c" * 64
        infos = {"linux": {"sha256": "1" * 64, "rustic": None, "rustc": "rustc 1.94.1 (e408947bf 2026-03-25)",
                           "host": "chopin", "time": "2026-11-08T03:00:00Z"},
                 "freebsd": {"sha256": "2" * 64, "rustc": "rustc 1.91.0", "host": "cinqcent", "time": "2026-11-08T03:05:00Z"}}
        text = holt.build_info_text(code, "6fff54b" + "0" * 33, {}, infos, "t2h-20261108T0300-abcd")
        self.assertTrue(text.startswith(f"bko-holt code {code} (holt 6fff54b)"))
        sums = holt.sha256sums_text(infos)
        self.assertEqual(sums, "2" * 64 + " *freebsd/bko-holt\n" + "1" * 64 + " *bko-holt\n")
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        cd = os.path.join(d, code)
        os.makedirs(os.path.join(cd, "freebsd"))
        wr(os.path.join(cd, "BUILD-INFO"), text)
        wr(os.path.join(cd, "SHA256SUMS"), sums)
        self.assertEqual(rows_holt._holt_sums(cd), {"linux": "1" * 64, "freebsd": "2" * 64})
        if facts_host is not None and hasattr(facts_host, "build_info_sums"):
            self.assertEqual(facts_host.build_info_sums(cd), {"linux": "1" * 64, "freebsd": "2" * 64})

    def test_build_info_names_the_builds_commits(self):
        # Audit F19: the first line names the commit the builds were made from (ORIGINS),
        # each platform's line its own; '?' when they differ, .dirty when any is.
        code = "c" * 64
        infos = {"linux": {"sha256": "1" * 64}, "freebsd": {"sha256": "2" * 64}}
        a, b = "a" * 40, "b" * 40
        t = holt.build_info_text(code, b, True, infos, "r", {"linux": (a, False), "freebsd": (a, False)})
        self.assertTrue(t.startswith(f"bko-holt code {code} (holt aaaaaaa), "), t)
        self.assertIn("freebsd/bko-holt rustc ? host ? time ? run r commit aaaaaaa\n", t)
        t = holt.build_info_text(code, a, False, infos, "r", {"linux": (a, False), "freebsd": (a, True)})
        self.assertTrue(t.startswith(f"bko-holt code {code} (holt aaaaaaa.dirty), "), t)
        t = holt.build_info_text(code, a, False, infos, "r", {"linux": (a, False), "freebsd": (b, False)})
        self.assertTrue(t.startswith(f"bko-holt code {code} (holt ?), "), t)
        self.assertRegex(t.splitlines()[0], holt.BUILD_INFO_HEAD)
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, True)
        os.makedirs(os.path.join(d, code, "freebsd"))
        wr(os.path.join(d, code, "BUILD-INFO"), t)
        if facts_host is not None and hasattr(facts_host, "build_info_sums"):
            self.assertEqual(facts_host.build_info_sums(os.path.join(d, code)), {"linux": "1" * 64, "freebsd": "2" * 64})


class SpecJson(unittest.TestCase):
    """testvm/test2/holt/spec.json against the drivers and classes.json."""

    @classmethod
    def setUpClass(cls):
        cls.src = keys.TreeSource(WT)
        cls.sf = keys.Specs(cls.src).get("holt")
        p = os.path.join(T2, "classes.json")
        cls.classes = jload(p) if os.path.exists(p) else None

    def test_dragonfly6_uefis_blocks_key_it_alone(self):
        """ht1-bsd.sh's dfly-esp blocks (the ESP's files) and new-guest.sh's dfly-uefi (its firmware)
        are dragonfly6-uefi's: its two entries name them, and no other cell's key has them.  (A block
        more or less on purpose changes the count here.)"""
        for path, name, n, word in (("testvm/holttest1d/ht1-bsd.sh", "dfly-esp", 4, "esp_"),
                                    ("testvm/test2/guest/new-guest.sh", "dfly-uefi", 1, "DragonFly")):
            data = self.src.read(path)
            self.assertEqual(data.count(b"# t2-only: " + name.encode() + b"\n"), n, path)
            for v in (None, "img", "rescue", "bs2", "json", "reformat-ufs"):
                self.assertNotIn(word, keys.only_text(data, v).decode(), (path, v))
            self.assertIsNone(keys.only_blocks(data, [name])[1])
            item = f"only:{path}#{name}"
            for fam in ("holt", "guest"):
                sf = keys.Specs(self.src).get(fam)
                has = [g for g in sf.names() if item in (sf.entry(g).get("harness") or ())]
                self.assertEqual(has, ["dragonfly6-uefi"] if (fam == "holt") == (name == "dfly-esp") else [], (fam, item))

    def test_entries_and_kinds(self):
        names = self.sf.names()
        self.assertEqual(len(names), 126)   # 121 (kinoite45, dragonfly6-uefi, mageia10-luks, tinyhat64, kubuntu2604, pearos2611, kdelinux, gentoo-btrfs, gentoo-sdboot, gentoo-uki, gentoo-luks, gentoo-ugrd, tuxedo, deepin25, ultramarine45, steamos3, debian14, gnomeos51, gnomeos51-tpm, rocky10-thinlvm, lubuntu2604, peppermint, sparky, openkylin, qubes43), and A6's five arm64 sources
        text = rd(os.path.join(WT, "testvm", "holttest1d", "ht1.sh"))
        m = re.search(r'case \$G in\n(.*?)\nesac', text, re.S)
        bsd = re.search(r"^\s*(\S+)\)\s*\n\s*exec .*ht1-bsd\.sh", m.group(1), re.M).group(1).split("|")
        off = re.search(r"^\s*(\S+)\)\s*\n\s*exec .*ht1-offline\.sh", m.group(1), re.M).group(1).split("|")
        import fnmatch
        for n in names:
            e = self.sf.entry(n)
            want = "bsd" if any(fnmatch.fnmatch(n, p) for p in bsd) else "offline" if any(
                fnmatch.fnmatch(n, p) for p in off) else "linux"
            self.assertEqual(e["kind"], want, n)
            self.assertTrue(e["driver"].endswith({"linux": "ht1.sh", "bsd": "ht1-bsd.sh", "offline": "ht1-offline.sh"}[want]))
            self.assertIn(e.get("plat"), ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")
                          if not n.endswith("-arm64") else ("linux-arm64",), n)

    def test_paths_exist(self):
        for n in self.sf.names():
            e = self.sf.entry(n)
            for g in ("harness", "judge"):
                for p in e.get(g) or []:
                    if p.startswith("only:"):       # (a file's t2-only blocks: each must be there)
                        f, blocks = keys.only_item(p)
                        with open(os.path.join(WT, f), "rb") as fh:
                            self.assertEqual(keys.only_blocks(fh.read(), blocks)[1], None, f"{n}: {g} {p}")
                        continue
                    self.assertTrue(os.path.isfile(os.path.join(WT, p)), f"{n}: {g} {p}")
            for p in list(e.get("per_guest") or {}):
                self.assertTrue(os.path.isfile(os.path.join(WT, p)), p)
        for p in self.sf.data["plumbing"]:
            if not p.startswith("shared:"):
                self.assertTrue(os.path.isfile(os.path.join(WT, p)), p)

    def test_classes_agree(self):
        if self.classes is None:
            self.skipTest("no classes.json")
        h = self.classes["holt"]
        # (the arm64 guests are in classes.json's arm64 block, merged for a run with an arm64 host: A6)
        a = (self.classes.get("arm64") or {}).get("holt") or {}
        fams = set(x for v in h["families"].values() for x in v) | set(h.get("no_family") or ())
        fams |= set(x for v in (a.get("families") or {}).values() for x in v)
        self.assertEqual(fams, set(self.sf.names()))
        uefi = {n for n in self.sf.names() if self.sf.entry(n).get("firmware") == "uefi"
                and self.sf.entry(n)["kind"] in ("linux", "offline")}    # (as plan.py's check_classes: qubes43 is offline)
        self.assertEqual(uefi, set(h.get("uefi") or ()) | set(a.get("uefi") or ()))
        for var, gs in h["variants"].items():
            for g in gs:
                self.assertIn(var, self.sf.entry(g)["variants_run"], f"{g}+{var}")

    def test_every_cell_measures(self):
        facts = facts_for(self.sf.names() + ["freebsd15-ufs"])
        for n in self.sf.names():
            m = keys.measure(f"holt:{n}", self.src, facts, keys.Specs(self.src), {"holt_code": "c" * 64})
            self.assertEqual(m["unknown"], [], n)
            for g in ("bin", "harness", "judge", "guest", "plumbing", "soft"):
                self.assertTrue(m["inputs"].get(g), f"{n}: no {g}")
            self.assertEqual(m["inputs"]["bin"][f"{self.sf.entry(n)['plat']}/bko-holt"], "code:" + "c" * 64)


# --- U5.3: holt.run against fake hosts ---------------------------------------------------------------

class FakeStops:
    def __init__(self):
        self.stop_run = self.stop_family = self.stop_starts = False
        self.stops, self.fed = [], []

    def feed(self, res):
        self.fed.append(res)
        return "ok"

    def feed_host(self, host, swap_out_bytes=None, ours_bytes=None):
        return "ok"


class FakeWord:
    family, word, text, all = "holt", "HoltTest2", "HoltTest2 debian13 freebsd15", False


class FakeRS:
    def __init__(self, mac_dir, plan, stops=None):
        self.run, self.word, self.family = "t2h-20261108T0300-abcd", FakeWord(), "holt"
        self.mac_dir, self.host_root, self.hosts = mac_dir, "/bkoscratch/t2test", ["chopin", "cinqcent"]
        self.copy = {h: {"id": "6fff54b", "path": "/home/m/backotter-work/t2/copy/6fff54b", "commit": "6fff54b"}
                     for h in self.hosts}
        self.stops = stops or FakeStops()
        self.plan, self.cells_written, self.logged, self.made = plan, [], [], []

    def log(self, text):
        self.logged.append(text)

    def host_run_dir(self, host):
        return f"{self.host_root}/runs/{self.run}"

    def record_made(self, host, path, pid=None):
        self.made.append((host, path, pid))

    def replan(self, facts=None, ledger_rows=None):
        self.replans = getattr(self, "replans", 0) + 1
        nxt = getattr(self, "replan_to", None)
        if nxt is None:
            return self.plan, [], []
        was = {c.cell for c in self.plan.cells if c.status == "due"}
        now = {c.cell for c in nxt.cells if c.status == "due"}
        self.plan = nxt
        return nxt, sorted(now - was), sorted(was - now)

    def write_cells(self, plan, attempt=1, name=None, reruns=None):
        name = name or ("cells.json" if attempt == 1 else "cells-r2.json")
        self.cells_written.append((attempt, dict(reruns or {})))
        out = {}
        for h in self.hosts:
            doc = {"run": self.run, "word": self.word.text, "attempt": attempt, "copy": self.copy[h], "cells": {}}
            for pc in plan.cells:
                if pc.status != "due" or (pc.keys and h not in pc.keys):
                    continue
                if reruns is not None and pc.cell not in reruns:
                    continue
                rr = (reruns or {}).get(pc.cell) or {}
                doc["cells"][rows_holt.gv_of(pc.cell)] = {"cell": pc.cell, "rule": pc.rule, "reasons": pc.reasons,
                                                          "planned_key": pc.keys.get(h), "attempt": rr.get("attempt", attempt),
                                                          "rerun_of": rr.get("rerun_of"), "flake": rr.get("flake"),
                                                          "rerun_why": rr.get("rerun_why")}
            jdump(doc, os.path.join(self.mac_dir, f"{name[:-5]}-{h}.json"))
            out[h] = f"{self.host_run_dir(h)}/{name}"
        return out


class FakeRemote:
    """The hosts' files and processes, as holt.run sees them (FAKE_HOSTS: the run's two and
    the other default hosts, which hold no build of their own).  Builds end on the next look;
    a queue runner runs one todo line per look (its outcome from OUTCOMES), then ends."""

    def __init__(self, outcomes):
        self.files = {h: {} for h in FAKE_HOSTS}
        self.procs = {}          # (host, pid) -> {kind, ...}
        self.pid = 1000
        self.calls = []
        self.outcomes = outcomes   # {gv or gv@r2: (rc, verdict or None: no row)}
        self.ledger = {h: [] for h in self.files}
        self.appended = []
        self.written = {}        # (host, path) -> the first text written
        self.blips = {}          # (op, host) -> how many of the next calls fail as an ssh would
        self.valid = None        # the ledger rows' valid (None: not set)
        self.imgsums = []        # (host, paths) asked of t2-host imgsum
        self.from_k = []         # (host, args) of t2-host row holt runs
        self.made = {}           # gv -> the one-time rescuer copies its attempt 1 makes
        self.boots = {}          # gv -> (copy, key): attempt 1's row counts at that planned key
        self.hold = {}           # guest -> ticks its line waits for its host's cells.json (may_take)

    def _new(self, host, info):
        self.pid += 1
        self.procs[(host, self.pid)] = dict(info, alive=True)
        return self.pid

    def sh(self, host, cmd, input=None, timeout=60):
        self.calls.append((host, "sh", cmd))
        return 0, "", ""

    def read(self, host, path):
        self.tick()
        return self.files[host].get(path)

    def write(self, host, path, text):
        self.calls.append((host, "write", path))
        self.written.setdefault((host, path), text)
        self.files[host][path] = text

    def exists(self, host, path):
        return path in self.files[host]

    def touch(self, host, path):
        self.calls.append((host, "touch", path))
        self.files[host][path] = ""

    def sha256(self, host, path):
        t = self.files[host].get(path)
        return hashlib.sha256(t.encode()).hexdigest() if t is not None else None

    def start(self, host, cmd, log, pidfile):
        self.calls.append((host, "start", cmd))
        m = re.search(r"(build-holt|holt-cross)\.sh --reserved (\S+) (\S+)$", cmd)
        if m:
            env = dict(re.findall(r"(\w+)=(\S+)", cmd))
            return self._new(host, {"kind": "build", "plat": m.group(3), "env": env,
                                    "cross": m.group(1) == "holt-cross"})
        m = re.search(r"ht1-queue\.sh (\S+) 2600 [1-9]", cmd)   # (MAXJOBS: the host's holt_jobs)
        if m:
            oe = re.search(r"ONLY_ELSEWHERE='([^']*)'", cmd)
            return self._new(host, {"kind": "queue", "qrun": m.group(1),
                                    "skip": set((oe.group(1) if oe else "").split()), "cmd": cmd})
        raise AssertionError(cmd)

    def blip(self, op, host):
        n = self.blips.get((op, host), 0)
        if n:
            self.blips[(op, host)] = n - 1
            return True
        return False

    def alive(self, host, pid, needle):
        if self.blip("alive", host):   # (an ssh that failed: nothing ran meanwhile)
            return None
        self.tick()
        return self.procs.get((host, pid), {}).get("alive", False)

    def glob_read(self, host, pattern):
        rx = re.compile("^" + re.escape(pattern).replace("\\*", "[^/]*") + "$")
        return {p: t for p, t in self.files[host].items() if rx.match(p)}

    def copy(self, src_host, src, dst_host, dst):
        self.calls.append((src_host, "copy", src, dst_host))
        self.files[dst_host][dst] = self.files[src_host][src]
        return True

    def order(self, host, script, lines):
        return sorted(lines, reverse=True)   # a size order of the fake's own

    def promote(self, host, src, dst):
        self.calls.append((host, "promote", src, dst))
        if dst in self.files[host] or src not in self.files[host]:
            return False
        self.files[host][dst] = self.files[host][src]
        return True

    def retire(self, host, hd, rel, jrel):
        self.calls.append((host, "retire", rel))
        f = self.files[host]
        src = os.path.join(hd, rel)
        if src not in f:
            return None
        d = os.path.join(hd, "retired", hashlib.sha256(f[src].encode()).hexdigest()[:12])
        f.setdefault(os.path.join(d, rel), f[src])
        del f[src]
        if os.path.join(hd, jrel) in f:
            f[os.path.join(d, jrel)] = f.pop(os.path.join(hd, jrel))
        for n in ("SHA256SUMS", "BUILD-INFO"):
            t = f.get(os.path.join(hd, n))
            if t is not None:
                f[os.path.join(hd, n)] = "".join(x + "\n" for x in t.splitlines()
                                                 if (x.split()[2:3] if x.startswith("sha256 ") else
                                                     [x.split()[-1].lstrip("*")]) != [rel])
        return d

    def ledger_rows(self, host, ledger_, needle):
        if self.blip("ledger", host):
            return None
        return [r for r in self.ledger[host] if needle in json.dumps(r)]

    def row_from_k(self, host, tool, args, env):
        self.from_k.append((host, list(args)))
        a = dict(zip(args[::2], args[1::2]))
        if (a["--k"] + "/report.txt") not in self.files[host]:
            return None
        rid = f"{host}-20261108T041000Z-{len(self.from_k):08x}"
        att = 2 if a["--run"].endswith("-r2") else 1
        self.ledger[host].append({"id": rid, "origin": f"ht1:{a['--run']}:{a['--gv']}:{att}",
                                  "cell": rows_holt.cell_of(a["--gv"]), "verdict": "PASS", "class": "pass", "needs": {},
                                  "run": "t2h-20261108T0300-abcd", "gm": 4.0, "wall_s": 240})
        return [rid]

    def imgsum(self, host, tool, paths, env):
        self.imgsums.append((host, list(paths)))
        return {p: hashlib.sha256(p.encode()).hexdigest() for p in paths}

    def append_rows(self, host, tool, rows, env):
        self.appended.append((host, rows))
        for r in rows:
            r = dict(r, id=f"{host}-20261108T040000Z-{len(self.appended):08x}")
            self.ledger[host].append(r)
        return [f"{host}-20261108T040000Z-{len(self.appended):08x}"]

    def take_lines(self, host, todo, guests, why):
        lines = [x for x in (self.files[host].get(todo) or "").splitlines()]
        took = [x for x in lines if x.split("+")[0] in guests]
        self.files[host][todo] = "".join(x + "\n" for x in lines if x not in took)
        return took

    def swap_out(self, host):
        return "disk:", 0

    def tag_bytes(self, host, prefix, since):
        return 0

    def tick(self):
        for (host, pid), p in list(self.procs.items()):
            if not p["alive"]:
                continue
            if p["kind"] == "build":
                env = p["env"]
                out = env["HOLT_OUT"]
                path = out + "/bko-holt"
                body = ("cross " if p.get("cross") else "") + f"bko-holt {p['plat']}"
                self.files[host][path] = body
                self.files[host][env["HOLT_LOGS"] + "/exit"] = "0\n"
                info = {"platform": p["plat"], "sha256": hashlib.sha256(body.encode()).hexdigest(),
                        "rustc": "rustc 1.94.1", "host": host, "time": "2026-11-08T03:01:00Z"}
                if p.get("cross"):
                    info.update(kind="cross", build="cross:1.94.1:freebsd14@0123456789ab")
                self.files[host][env["HOLT_INFO"]] = json.dumps(info)
                p["alive"] = False
            elif p["kind"] == "queue":
                q = holt.QUEUE + "/" + p["qrun"]
                qm = re.search(r" (\w+)\.local$", p["cmd"])
                qh = qm.group(1) if qm else host   # the todo is on the first host (QHOST)
                todo = (self.files[qh].get(q + "/todo") or "").splitlines()
                free = [x for x in todo if x.split("+")[0] not in p["skip"]]
                take = next((x for x in free if self.may_take(host, x)), None)
                if take is None:
                    if not free:
                        p["alive"] = False
                    continue
                self.files[qh][q + "/todo"] = "".join(x + "\n" for x in todo if x != take)
                gv = take.replace("+", "-")
                att = 2 if p["qrun"].endswith("-r2") else 1
                rc, verdict = self.outcomes.get(gv + ("@r2" if att == 2 else ""), (0, "PASS"))
                d = self.files[host].get(q + "/done") or "end_utc\thost\tgv\trc\td_gib\tm_gib\tport\twait_s\trun_s\n"
                self.files[host][q + "/done"] = d + f"2026-11-08T04:00:00Z\t{host}\t{gv}\t{rc}\t3\t4\t2600\t15\t300\n"
                if verdict:
                    row = {"id": f"{host}-20261108T040000Z-{len(self.ledger[host]):08x}",
                           "origin": f"ht1:{p['qrun']}:{gv}:{att}", "cell": rows_holt.cell_of(gv),
                           "verdict": verdict, "class": "pass" if verdict == "PASS" else "fail",
                           "needs": {"stage:boot": "FAIL"} if verdict == "FAIL" else {},
                           "run": "t2h-20261108T0300-abcd", "gm": 5.0, "wall_s": 300}
                    if self.valid is not None:
                        row.update(valid=self.valid, note=None if self.valid else "not measured: guest/x:generation")
                    if att == 1 and self.made.get(gv):
                        row.update(valid=False, note="key differs from the plan's", extra={"rescuer_made": self.made[gv]})
                    if att == 1 and gv in self.boots:   # (the row hook: cells.json's planned key, read now)
                        name, k = self.boots[gv]
                        cj = json.loads(self.files[host].get(f"/bkoscratch/t2test/runs/{p['qrun']}/cells.json") or "{}")
                        if ((cj.get("cells") or {}).get(gv) or {}).get("planned_key") == k:
                            row.update(valid=True, inputs={"rescuer": {"rescuer/" + name: "img:x"}})
                        else:
                            row.update(valid=False, note="key differs from the plan's",
                                       inputs={"rescuer": {"rescuer/" + name: "img:unknown"}})
                    self.ledger[host].append(row)

    def may_take(self, host, line):
        """A todo line HOST's runner may start now (self.hold: {guest: ticks it waits for its
        host's cells.json, at most})."""
        g = line.split("+")[0]
        if g not in self.hold:
            return True
        self.hold[g] -= 1
        return self.hold[g] <= 0 or "/bkoscratch/t2test/runs/t2h-20261108T0300-abcd/cells.json" in self.files[host]


class FakePlan:
    def __init__(self, cells):
        self.cells, self.set, self.notes = cells, {"holt_code": "c" * 64}, []


class F15QueueHost(unittest.TestCase):
    """img-speed.md F15: the queue host is the run's most reliable host, not its first."""
    T = {"v": 1, "classes": {"big": "", "small": ""}, "roles": {"build": "", "fleet": ""},
         "limits": {"heat": ""}, "class_limits": {},
         "hosts": [{"name": n, "ssh": f"m@{n}.local", "slot_range": "2700-2799", "stic_ports": [2780, 2799],
                    "class": c, "roles": ["build"], "default": d, "enabled": True, **x}
                   for n, c, d, x in (("chopin", "big", True, {"heat": 1}), ("cinqcent", "big", True, {}),
                                      ("copland", "small", True, {}), ("czerny", "small", False, {}),
                                      ("choubox", "small", True, {"heat": 3}))]}

    def q(self, hs):
        return holt.queue_host(hs, table=self.T)

    def test_cooler_big_host_wins(self):
        self.assertEqual(self.q(["chopin", "cinqcent", "copland"]), "cinqcent")
        self.assertEqual(self.q(["cinqcent", "chopin"]), "cinqcent")

    def test_big_before_small_even_hot(self):
        self.assertEqual(self.q(["copland", "chopin"]), "chopin")
        self.assertEqual(self.q(["choubox", "copland"]), "copland")

    def test_default_host_before_one_that_is_not(self):
        self.assertEqual(self.q(["czerny", "choubox"]), "choubox")
        self.assertEqual(self.q(["czerny"]), "czerny")

    def test_names_in_no_row_and_none(self):
        self.assertEqual(self.q(["zed", "copland.local"]), "copland.local")
        self.assertEqual(self.q(["zed", "abe"]), "abe")
        self.assertIsNone(self.q([]))
        self.assertIsNone(self.q(None))

    def test_real_table_default_hosts(self):
        """On the real table the default amd64 hosts' queue lives on chopin (heat 1; cinqcent, the
        hotter since 2026-11-24, 2)."""
        from t2lib import hosts as hosts_table
        ds = hosts_table.names(default=True, arch="amd64")
        if "chopin" in ds and "cinqcent" in ds:
            self.assertEqual(holt.queue_host(ds), "chopin")


class U53HoltRun(unittest.TestCase):
    PC = U52Todo.PC

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-p5-run-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        both = {"chopin": "1" * 64, "cinqcent": "1" * 64}
        self.cells = [self.PC("holt:debian13", "holt:code", keys_=both),
                      self.PC("holt:debian13+oneshot", "holt:code", keys_=both),
                      self.PC("holt:freebsd15", "holt:code", keys_=both),
                      self.PC("holt:openbsd8", "holt:code", keys_={"chopin": "2" * 64}),
                      self.PC("holt:redox", "canary:plumbing", keys_={"cinqcent": "3" * 64}),
                      self.PC("holt:mint22", "holt:code", keys_=both)]
        self.plan = FakePlan(self.cells)
        self.rs = FakeRS(self.tmp, self.plan)
        src = keys.TreeSource(WT)
        self.ctx = type("Ctx", (), {"run": self.rs, "specs": keys.Specs(src), "src": src, "head": "6fff54b" + "0" * 33,
                                    "classes": jload(os.path.join(T2, "classes.json")) if os.path.exists(
                                        os.path.join(T2, "classes.json")) else {},
                                    "copy_preview": {"commit": "6fff54b" + "0" * 33, "dirty": {}},
                                    "options": {"pull": lambda: []}, "facts": {}})()

    def go(self, outcomes, remote=None):
        self.remote = remote or FakeRemote(outcomes)
        return holt.run(self.ctx, self.plan, remote=self.remote, sleep=lambda s: None, poll=0, gate=self.gate)

    def gate(self, ctx):   # the fast holt gate: never a host's in a unit test
        self.gated = getattr(self, "gated", 0) + 1
        return None

    def test_flow(self):
        res = self.go({"mint22": (1, "FAIL"), "mint22@r2": (0, "FLAKY-FAIL"), "debian13-oneshot": (2, None)})
        r = self.remote
        starts = [(h, c) for h, op, *c in r.calls if op == "start"]
        builds = [(h, re.search(r"--reserved \S+ (\S+)", c[0]).group(1)) for h, c in starts
                  if "build-holt.sh --reserved" in c[0]]
        self.assertEqual(builds, [("chopin", "linux"), ("cinqcent", "freebsd"), ("chopin", "openbsd")])
        # img-speed.md I10, I11: freebsd's and openbsd's VM builds each have a cross check build beside
        # it, in CODE/cross/PLAT/ on its build host alone (never CODE/PLAT/: that is the VM build's, the
        # one shipped and tested).
        crosses = sorted((h, c[0]) for h, c in starts if "holt-cross.sh --reserved" in c[0])
        self.assertEqual([h for h, _ in crosses], ["chopin", "cinqcent"])
        self.assertIn("HOLT_OUT=/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/freebsd ", crosses[1][1])
        self.assertIn("HOLT_OUT=/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/openbsd ", crosses[0][1])
        # (tier 3's target/ holds std's build too: a bigger reservation)
        self.assertIn("HOLT_RESERVE=3 ", crosses[0][1])
        self.assertIn("HOLT_RESERVE=1.5 ", crosses[1][1])
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        for h in ("chopin", "cinqcent"):
            for p in ("bko-holt", "freebsd/bko-holt", "openbsd/bko-holt"):
                self.assertIn(f"{hb}/{p}", r.files[h], (h, p))
            self.assertEqual(r.files[h][hb + "/SHA256SUMS"], r.files["chopin"][hb + "/SHA256SUMS"])
            self.assertTrue(r.files[h][hb + "/BUILD-INFO"].startswith("bko-holt code " + "c" * 64))
        # The todo: the canary first, then the rest in --order's order.
        todo = r.written[("chopin", holt.QUEUE + "/t2h-20261108T0300-abcd/todo")].split()
        self.assertEqual(todo, ["redox", "openbsd8", "mint22", "freebsd15", "debian13+oneshot", "debian13"])
        qs = [c[0] for h, c in starts if "ht1-queue.sh" in c[0]]
        self.assertEqual(len(qs), 4)   # attempt 1 and the rerun, on both hosts
        q1 = [c for c in qs if f" t2h-20261108T0300-abcd 2600 {holt.max_jobs('chopin')}" in c]
        self.assertEqual(len(q1), 2, "both hosts' runners at their holt_jobs (the big hosts')")
        self.assertTrue(all(f"HT_HOLT_BIN={hb}" in c and "HT_RAM=1" in c and "T2_RUN=t2h-20261108T0300-abcd" in c
                            and "T2_CELLS=/bkoscratch/t2test/runs/t2h-20261108T0300-abcd/cells.json" in c for c in q1))
        self.assertIn("ONLY_ELSEWHERE=redox", q1[0])
        self.assertIn("ONLY_ELSEWHERE=openbsd8", q1[1])
        self.assertFalse(q1[0].endswith(".local"), "the queue host's own runner has no QHOST")
        self.assertTrue(q1[1].endswith(" chopin.local"), "cinqcent pops from the queue host, chopin (F15)")
        # The job that left no row got one (R7); the FAIL a rerun with cells-r2.json, the
        # HARNESS none (a rerun that passed would read as FLAKY-FAIL).
        bf = [row for _, rows in r.appended for row in rows]
        self.assertEqual([(x["origin"], x["verdict"]) for x in bf],
                         [("ht1:t2h-20261108T0300-abcd:debian13-oneshot:1", "HARNESS")])
        self.assertEqual([a for a, _ in self.rs.cells_written], [1, 2])
        reruns = self.rs.cells_written[1][1]
        self.assertEqual(set(reruns), {"holt:mint22"})
        self.assertTrue(reruns["holt:mint22"]["rerun_of"])
        self.assertTrue(any("not rerun (reruns are for FAILs): holt:debian13+oneshot HARNESS" in n
                            for n in res["notes"]), res["notes"])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual(by["holt:mint22"]["verdict"], "FLAKY-FAIL")
        self.assertEqual(by["holt:mint22"]["attempts"], 2)
        self.assertEqual(by["holt:debian13+oneshot"]["verdict"], "HARNESS")
        self.assertEqual(by["holt:debian13"]["verdict"], "PASS")
        self.assertEqual(res["exit"], 1)
        self.assertEqual(len(self.rs.stops.fed), 7)

    # --- img-speed.md I10: the cross check builds (§8.2a, §8.3) ---------------------------------------
    def crosses(self):
        return [(h, c[0]) for h, op, *c in self.remote.calls if op == "start" and "holt-cross.sh --reserved" in c[0]]

    def test_cross_check_build_lands_in_cross_never_in_code_plat(self):
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        r, hb = self.remote, "/bkoscratch/t2test/holt-bin/" + "c" * 64
        self.assertEqual(r.files["cinqcent"][hb + "/cross/freebsd/bko-holt"], "cross bko-holt freebsd")
        for h in ("chopin", "cinqcent"):   # the VM build is the one in CODE/freebsd/, shipped and tested
            self.assertEqual(r.files[h][hb + "/freebsd/bko-holt"], "bko-holt freebsd")
            self.assertNotIn("cross", r.files[h][hb + "/SHA256SUMS"])
            self.assertNotIn("cross", r.files[h][hb + "/BUILD-INFO"])
        # A check build is not shipped: each stays on its build host (freebsd's cinqcent, openbsd's chopin).
        self.assertFalse([p for p in r.files["chopin"] if "/cross/" in p and "openbsd" not in p])
        self.assertFalse([p for p in r.files["cinqcent"] if "/cross/" in p and "freebsd" not in p])
        info = json.loads(r.files["cinqcent"][hb + "/cross/build-freebsd.json"])
        self.assertEqual((info["kind"], info["run"]), ("cross", "t2h-20261108T0300-abcd"))
        self.assertTrue(all("ONLY_ELSEWHERE" not in c or "/cross" not in c for _, c in self.crosses()))
        self.assertTrue(any("cross check build on cinqcent" in t and "not shipped" in t for t in self.rs.logged),
                        self.rs.logged)
        self.assertEqual(r.files["chopin"][hb + "/cross/openbsd/bko-holt"], "cross bko-holt openbsd")   # (I11)
        self.assertEqual(r.files["chopin"][hb + "/openbsd/bko-holt"], "bko-holt openbsd")
        # A resume starts no second one.
        n = len(self.crosses())
        holt.resume(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(len(self.crosses()), n)

    def test_failed_cross_check_build_is_a_note(self):
        class CrossFails(FakeRemote):
            def tick(self):
                for (host, pid), p in list(self.procs.items()):
                    if p["alive"] and p["kind"] == "build" and p.get("cross"):
                        self.files[host][p["env"]["HOLT_LOGS"] + "/exit"] = "1\n"
                        p["alive"] = False
                super().tick()
        res = self.go({}, CrossFails({}))
        self.assertEqual(res["exit"], 0, res)
        self.assertTrue(all(c["verdict"] == "PASS" for c in res["cells"]))
        self.assertTrue(any(n.startswith("bko-holt freebsd cross check build failed on cinqcent (exit 1")
                            and n.endswith("a check build, the run goes on") for n in res["notes"]), res["notes"])
        self.assertFalse(self.remote.exists("cinqcent", "/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/freebsd/bko-holt"))

    def test_no_cross_check_build_over_one_there(self):
        r = FakeRemote({})
        r.files["cinqcent"]["/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/freebsd/bko-holt"] = "older cross"
        r.files["chopin"]["/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/openbsd/bko-holt"] = "older cross"
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(self.crosses(), [])
        self.assertEqual(r.files["cinqcent"]["/bkoscratch/t2test/holt-bin/" + "c" * 64 + "/cross/freebsd/bko-holt"],
                         "older cross")

    # --- img-speed.md I12: a switched platform ships its cross build (§8.3, D11, D17) -------------------
    KIND = "cross:1.94.1:freebsd14@0123456789ab"   # (FakeRemote's cross builds' kind)
    HB = "/bkoscratch/t2test/holt-bin/" + "c" * 64

    def switch(self, kind=None):
        self.plan.set["holt_build"] = {"freebsd": kind or self.KIND}

    def vm_info(self, body):
        return json.dumps({"platform": "freebsd", "sha256": hashlib.sha256(body.encode()).hexdigest(),
                           "rustc": "rustc 1.100.0", "host": "cinqcent", "time": "2026-11-27T07:00:00Z"})

    def test_switched_platform_builds_cross_only_and_ships_it(self):
        self.switch()
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        r, hb = self.remote, self.HB
        starts = [c[0] for h, op, *c in r.calls if op == "start"]
        self.assertFalse([c for c in starts if "build-holt.sh --reserved" in c and c.endswith(" freebsd")])
        fx = [c for c in starts if "holt-cross.sh --reserved" in c and c.endswith(" freebsd")]
        self.assertEqual(len(fx), 1, "freebsd's cross build is its one build")
        self.assertIn(f"HOLT_OUT={hb}/cross/freebsd ", fx[0])
        for h in ("chopin", "cinqcent"):   # shipped in CODE/freebsd/: the build the cells test
            self.assertEqual(r.files[h][hb + "/freebsd/bko-holt"], "cross bko-holt freebsd")
            info = json.loads(r.files[h][hb + "/build-freebsd.json"])
            self.assertEqual((info["kind"], info["build"]), ("cross", self.KIND))
            sha = hashlib.sha256(b"cross bko-holt freebsd").hexdigest()
            self.assertIn(f"{sha} *freebsd/bko-holt", r.files[h][hb + "/SHA256SUMS"])
            # openbsd isn't switched: its VM build, and its cross check build beside it as before
            self.assertEqual(r.files[h][hb + "/openbsd/bko-holt"], "bko-holt openbsd")
        self.assertEqual([r.files[h].get(hb + "/cross/openbsd/bko-holt") for h in ("chopin", "cinqcent")
                          if hb + "/cross/openbsd/bko-holt" in r.files[h]], ["cross bko-holt openbsd"])
        self.assertTrue(any("cross build" in t and "shipped from" in t for t in self.rs.logged), self.rs.logged)

    def test_the_switch_moves_a_vm_build_of_the_code_aside(self):
        """A VM build in CODE/freebsd/ (made before the switch) goes to CODE/retired/, and its
        SHA256SUMS line with it: never written over, never tested under the cross key."""
        r, hb = FakeRemote({}), self.HB
        vm = "bko-holt freebsd"
        sha = hashlib.sha256(vm.encode()).hexdigest()
        for h in ("chopin", "cinqcent"):
            r.files[h][hb + "/freebsd/bko-holt"] = vm
            r.files[h][hb + "/build-freebsd.json"] = self.vm_info(vm)
            r.files[h][hb + "/SHA256SUMS"] = f"{sha} *freebsd/bko-holt\n"
        self.switch()
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        for h in ("chopin", "cinqcent"):
            self.assertEqual(r.files[h][f"{hb}/retired/{sha[:12]}/freebsd/bko-holt"], vm)
            self.assertIn(f"{hb}/retired/{sha[:12]}/build-freebsd.json", r.files[h])
            self.assertEqual(r.files[h][hb + "/freebsd/bko-holt"], "cross bko-holt freebsd")
            self.assertNotIn(sha, r.files[h][hb + "/SHA256SUMS"])
        self.assertTrue(any("vm build moved to" in t for t in self.rs.logged), self.rs.logged)

    def test_a_vm_build_stays_when_nothing_is_switched(self):
        r, hb = FakeRemote({}), self.HB
        vm = "bko-holt freebsd"
        for h in ("chopin", "cinqcent"):
            r.files[h][hb + "/freebsd/bko-holt"] = vm
            r.files[h][hb + "/build-freebsd.json"] = self.vm_info(vm)
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertFalse([c for c in r.calls if c[1] == "retire"])
        self.assertEqual(r.files["cinqcent"][hb + "/freebsd/bko-holt"], vm)

    def test_a_cross_build_goes_aside_when_its_platform_is_back_on_its_vm_build(self):
        """D11: freebsd's VM reference FAILed after its switch, so the plan ships its VM build.
        The cross build in CODE/freebsd/ (shipped by the switched run) goes to CODE/retired/ and
        a VM build is made: never tested under the VM key, never left for img-refresh-holt.sh."""
        r, hb = FakeRemote({}), self.HB
        body = "cross bko-holt freebsd (shipped before the reference failed)"
        sha = hashlib.sha256(body.encode()).hexdigest()
        for h in ("chopin", "cinqcent"):
            r.files[h][hb + "/freebsd/bko-holt"] = body
            r.files[h][hb + "/build-freebsd.json"] = json.dumps(
                {"platform": "freebsd", "sha256": sha, "kind": "cross", "build": self.KIND})
            r.files[h][hb + "/SHA256SUMS"] = f"{sha} *freebsd/bko-holt\n"
        res = self.go({}, r)   # (nothing switched: the plan's set has no holt_build)
        self.assertEqual(res["exit"], 0, res)
        starts = [c[0] for h, op, *c in r.calls if op == "start"]
        self.assertEqual(len([c for c in starts if "build-holt.sh --reserved" in c and c.endswith(" freebsd")]), 1)
        for h in ("chopin", "cinqcent"):
            self.assertEqual(r.files[h][f"{hb}/retired/{sha[:12]}/freebsd/bko-holt"], body)
            self.assertEqual(r.files[h][hb + "/freebsd/bko-holt"], "bko-holt freebsd")
            self.assertNotEqual(json.loads(r.files[h][hb + "/build-freebsd.json"]).get("kind"), "cross")
            self.assertNotIn(sha, r.files[h][hb + "/SHA256SUMS"])
        self.assertTrue(any("ships its VM build" in t for t in self.rs.logged), self.rs.logged)

    def test_a_check_build_of_the_kind_is_shipped_not_built_again(self):
        r, hb = FakeRemote({}), self.HB
        body = "cross bko-holt freebsd (an earlier run's check build)"
        r.files["cinqcent"][hb + "/cross/freebsd/bko-holt"] = body
        r.files["cinqcent"][hb + "/cross/build-freebsd.json"] = json.dumps(
            {"platform": "freebsd", "sha256": hashlib.sha256(body.encode()).hexdigest(), "kind": "cross",
             "build": self.KIND, "host": "cinqcent", "rustc": "rustc 1.94.1", "time": "2026-11-27T07:35:52Z"})
        self.switch()
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertFalse([c for h, c in self.crosses() if c.endswith(" freebsd")])
        for h in ("chopin", "cinqcent"):
            self.assertEqual(r.files[h][hb + "/freebsd/bko-holt"], body)

    def test_a_check_build_of_another_kind_is_moved_aside_and_built_anew(self):
        r, hb = FakeRemote({}), self.HB
        body = "cross bko-holt freebsd (another sysroot)"
        r.files["cinqcent"][hb + "/cross/freebsd/bko-holt"] = body
        r.files["cinqcent"][hb + "/cross/build-freebsd.json"] = json.dumps(
            {"platform": "freebsd", "sha256": hashlib.sha256(body.encode()).hexdigest(), "kind": "cross",
             "build": "cross:1.94.1:freebsd14@ffffffffffff"})
        self.switch()
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(len([c for h, c in self.crosses() if c.endswith(" freebsd")]), 1)
        sha12 = hashlib.sha256(body.encode()).hexdigest()[:12]
        self.assertEqual(r.files["cinqcent"][f"{hb}/retired/{sha12}/cross/freebsd/bko-holt"], body)
        self.assertEqual(r.files["chopin"][hb + "/freebsd/bko-holt"], "cross bko-holt freebsd")

    def test_a_cross_build_of_another_kind_loses_its_platform(self):
        """The toolchain or the sysroot moved: the build isn't the one E2 passed on, so its
        platform's cells are skipped (never tested on it), the others run."""
        self.switch("cross:1.94.1:freebsd14@aaaaaaaaaaaa")
        res = self.go({})
        self.assertEqual(res["exit"], 1, res)
        by = {c["cell"]: c for c in res["cells"]}
        self.assertNotEqual(by["holt:freebsd15"]["verdict"], "PASS")
        self.assertEqual(by["holt:debian13"]["verdict"], "PASS")
        self.assertEqual(by["holt:openbsd8"]["verdict"], "PASS")
        for h in ("chopin", "cinqcent"):
            self.assertNotIn(self.HB + "/freebsd/bko-holt", self.remote.files[h])
        lost = self.rs.logged + res["notes"] + [json.dumps(res)]
        self.assertTrue(any("holt-ref.py run freebsd --repin" in t for t in lost), lost)

    def test_all_pass_and_resume(self):
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        self.assertTrue(all(c["verdict"] == "PASS" for c in res["cells"]))
        n_builds = len([1 for _, op, *c in self.remote.calls if op == "start" and "--reserved" in c[0]])
        # Again from holt.json: nothing is built or queued twice.
        res2 = holt.resume(self.ctx, self.plan, remote=self.remote, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(res2["exit"], 0)
        again = len([1 for _, op, *c in self.remote.calls if op == "start" and "--reserved" in c[0]])
        self.assertEqual(again, n_builds)
        self.assertEqual(len([1 for _, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]]), 2)

    def test_queue_host_from_holt_json_on_resume(self):
        """F15: a run whose holt.json names its queue host keeps it on resume (its todo is there),
        even when queue_host would choose another now (a run started before 2026-12-23, when
        cinqcent's heat went over chopin's, queued on cinqcent)."""
        os.makedirs(self.rs.mac_dir, exist_ok=True)
        with open(os.path.join(self.rs.mac_dir, "holt.json"), "w", encoding="utf-8") as f:
            json.dump({"v": 1, "qhost": "cinqcent"}, f)
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        self.assertIn(("cinqcent", holt.QUEUE + "/t2h-20261108T0300-abcd/todo"), self.remote.written)
        self.assertNotIn(("chopin", holt.QUEUE + "/t2h-20261108T0300-abcd/todo"), self.remote.written)
        qs = [c[0] for h, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]]
        self.assertEqual(sorted(c.endswith(" cinqcent.local") for c in qs), [False, True])
        self.assertEqual(jload(os.path.join(self.rs.mac_dir, "holt.json"))["qhost"], "cinqcent")

    def test_queue_host_pre_f15_resume(self):
        """F15: a holt.json with queues but no qhost (a run started before F15) resumes on its
        first host, where that run's todo is, not on queue_host's choice."""
        os.makedirs(self.rs.mac_dir, exist_ok=True)
        with open(os.path.join(self.rs.mac_dir, "holt.json"), "w", encoding="utf-8") as f:
            json.dump({"v": 1, "queues": {"t2h-20261108T0300-abcd": {}}}, f)
        with mock.patch.object(holt, "queue_host", return_value="cinqcent"):
            res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        self.assertIn(("chopin", holt.QUEUE + "/t2h-20261108T0300-abcd/todo"), self.remote.written)
        self.assertNotIn(("cinqcent", holt.QUEUE + "/t2h-20261108T0300-abcd/todo"), self.remote.written)
        self.assertEqual(jload(os.path.join(self.rs.mac_dir, "holt.json"))["qhost"], "chopin")

    def test_queue_host_recorded(self):
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(jload(os.path.join(self.rs.mac_dir, "holt.json"))["qhost"], "chopin")

    def test_stop_os(self):
        class Stops(FakeStops):
            def feed(self, res):
                self.fed.append(res)
                return "stop-os linux" if res["verdict"] == "FAIL" else "ok"
        self.rs.stops = Stops()
        res = self.go({"redox": (1, "FAIL")})
        self.assertTrue(self.rs.stops.fed)
        self.assertTrue(any("stop-os linux" in s for s in res["stops"]), res["stops"])
        skipped = [c["cell"] for c in res["cells"] if c["outcome"] == "skipped"]
        self.assertTrue(skipped and all(holt.plat_of(holt.spec_of(self.ctx), c) == "linux" for c in skipped), skipped)

    def test_one_host_ships_to_the_other(self):
        self.rs.hosts = ["chopin"]
        for pc in self.cells:
            pc.keys = {"chopin": "1" * 64}
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        self.assertEqual(sorted(p for p in self.remote.files["cinqcent"] if p.startswith(hb)),
                         sorted(p for p in self.remote.files["chopin"] if p.startswith(hb) and "/cross/" not in p))
        self.assertEqual(self.remote.files["cinqcent"][hb + "/BUILD-INFO"], self.remote.files["chopin"][hb + "/BUILD-INFO"])
        self.assertFalse([1 for h, op, *c in self.remote.calls if op == "start" and h == "cinqcent"])

    def test_build_failure_starts_nothing(self):
        class Broken(FakeRemote):
            def tick(self):
                for (host, pid), p in list(self.procs.items()):
                    if p["alive"] and p["kind"] == "build":
                        self.files[host][p["env"]["HOLT_LOGS"] + "/exit"] = "1\n"
                        p["alive"] = False
        res = self.go({}, Broken({}))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(res["stops"][0].startswith("stop-family: bko-holt"), res["stops"])
        self.assertFalse([1 for _, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]])

    class FailPlats(FakeRemote):
        """Builds of FAIL's platforms end with exit 1; the others as FakeRemote's."""
        FAIL = ()

        def tick(self):
            for (host, pid), p in list(self.procs.items()):
                if p["alive"] and p["kind"] == "build" and p["plat"] in self.FAIL:
                    self.files[host][p["env"]["HOLT_LOGS"] + "/exit"] = "1\n"
                    p["alive"] = False
            super().tick()

    def fail_plats(self, *plats):
        return type("Fail", (self.FailPlats,), {"FAIL": plats})({})

    def test_failed_platform_build_skips_its_cells_alone(self):
        """t2h-20261119T0157-c8c7: haiku's and dragonfly's builds failed (their Rust installs
        couldn't fetch) and all 94 cells were skipped.  A failed build other than linux's
        loses its platform's cells alone: they are skipped, saying why, the run fails, and
        the rest run."""
        res = self.go({}, self.fail_plats("openbsd"))
        r = self.remote
        self.assertEqual(res["exit"], 1, res)
        self.assertFalse([s for s in res["stops"] if s.startswith("stop-family")], res["stops"])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual(by["holt:openbsd8"]["outcome"], "skipped")
        self.assertTrue(any("no bko-holt openbsd: bko-holt openbsd build failed on chopin (exit 1" in x
                            for x in by["holt:openbsd8"]["reasons"]), by["holt:openbsd8"]["reasons"])
        for c in ("holt:debian13", "holt:debian13+oneshot", "holt:freebsd15", "holt:redox", "holt:mint22"):
            self.assertEqual((by[c]["outcome"], by[c]["verdict"]), ("ran", "PASS"), c)
        todo = r.written[("chopin", holt.QUEUE + "/t2h-20261108T0300-abcd/todo")].split()
        self.assertNotIn("openbsd8", todo)
        self.assertEqual(sorted(todo), sorted(["redox", "mint22", "freebsd15", "debian13+oneshot", "debian13"]))
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        for h in ("chopin", "cinqcent"):
            self.assertIn(hb + "/freebsd/bko-holt", r.files[h])
            self.assertNotIn(hb + "/openbsd/bko-holt", r.files[h])
            self.assertNotIn("openbsd", r.files[h][hb + "/SHA256SUMS"])
        self.assertTrue(any("holt:openbsd8 skipped (no bko-holt openbsd)" in n for n in res["notes"]), res["notes"])
        self.assertTrue(any(n.startswith("bko-holt openbsd build failed") and "1 cell(s) skipped (holt:openbsd8)" in n
                            for n in res["notes"]), res["notes"])
        self.assertTrue(any("bko-holt openbsd: bko-holt openbsd build failed" in t and "its cells are skipped" in t
                            for t in self.rs.logged), self.rs.logged)
        st = jload(os.path.join(self.tmp, "holt.json"))
        self.assertEqual(list(st["lost_plats"]), ["openbsd"])
        # A resume neither builds openbsd again nor runs its cell, and still fails.
        n_builds = len([1 for _, op, *c in r.calls if op == "start" and "--reserved" in c[0]])
        res2 = holt.resume(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(res2["exit"], 1)
        self.assertEqual(len([1 for _, op, *c in r.calls if op == "start" and "--reserved" in c[0]]), n_builds)
        self.assertEqual({c["cell"]: c["outcome"] for c in res2["cells"]}["holt:openbsd8"], "skipped")

    def test_failed_linux_build_still_stops_the_run(self):
        res = self.go({}, self.fail_plats("linux"))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(res["stops"][0].startswith("stop-family: bko-holt linux build failed"), res["stops"])
        self.assertFalse([1 for _, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]])

    def test_failed_build_of_every_cell_stops_the_run(self):
        """No cell left to run (HoltTest2 openbsd8 alone, its build failed): stop-family, as before."""
        self.plan.cells[:] = [pc for pc in self.cells if pc.cell == "holt:openbsd8"]
        res = self.go({}, self.fail_plats("openbsd"))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(res["stops"][0].startswith("stop-family: bko-holt openbsd build failed"), res["stops"])
        self.assertFalse([1 for _, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]])
        self.assertEqual([(c["cell"], c["outcome"]) for c in res["cells"]], [("holt:openbsd8", "skipped")])

    def test_one_run_at_a_time_builds_a_code(self):
        """Holt runs over other cells go side by side (run.CellLocks): the second to need a CODE
        waits on MAC_ROOT/runs/.lock-holt-bin-CODE while the first builds and ships it."""
        from t2lib import run as runmod
        self.rs.mac_root = os.path.join(self.tmp, "mac")
        name = "holt-bin-" + "c" * 16
        other = runmod.FamilyLock(name, self.rs.mac_root).acquire("t2h-20261108T0200-beef")
        waits = []

        def sleep(s):
            if other.fd is not None:
                waits.append([op for _, op, *c in self.remote.calls if op == "start"])
                other.release()
        self.remote = FakeRemote({})
        res = holt.run(self.ctx, self.plan, remote=self.remote, sleep=sleep, poll=0, gate=self.gate)
        self.assertEqual(waits, [[]])     # nothing built while the other run held it
        self.assertTrue(any("t2h-20261108T0200-beef" in t and "waiting for it to build" in t
                            for t in self.rs.logged), self.rs.logged)
        self.assertTrue([1 for _, op, *c in self.remote.calls if op == "start" and "--reserved" in c[0]], res)
        self.assertFalse(runmod.FamilyLock(name, self.rs.mac_root).held())   # released after the ship


    # (The reviews' cases: a run must never pass on cells that didn't run or rows that don't count.)
    def test_runners_that_run_nothing_fail_the_run(self):
        class Dead(FakeRemote):
            def start(self, host, cmd, log, pidfile):
                pid = FakeRemote.start(self, host, cmd, log, pidfile)
                if "ht1-queue.sh" in cmd:   # dies at its start (a die line of ht1-queue.sh's)
                    self.procs[(host, pid)]["alive"] = False
                    self.files[host][log] = "ht1-queue: no /home/m/backotter-work/bko-bin/SHA256SUMS: every job would refuse\n"
                return pid
        res = self.go({}, Dead({}))
        self.assertEqual(res["exit"], 1, res)
        self.assertEqual({c["outcome"] for c in res["cells"]}, {"not-started"})
        self.assertTrue(any(n.startswith("not passed: ") for n in res["notes"]), res["notes"])
        self.assertTrue(any("6 todo line(s) left" in n for n in res["notes"]), res["notes"])

    def test_a_runner_that_didnt_start_fails_the_run(self):
        class NoStart(FakeRemote):
            def start(self, host, cmd, log, pidfile):
                if "ht1-queue.sh" in cmd and host == "cinqcent":
                    self.calls.append((host, "start", cmd))
                    return None
                return FakeRemote.start(self, host, cmd, log, pidfile)
        res = self.go({}, NoStart({}))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(any("the runner on cinqcent didn't start" in n for n in res["notes"]), res["notes"])

    def test_failed_ssh_doesnt_end_the_wait(self):
        class AliveTicks(FakeRemote):   # (jobs run only between the alive looks)
            def read(self, host, path):
                return self.files[host].get(path)
        r = AliveTicks({})
        r.blips = {("alive", "chopin"): 2, ("alive", "cinqcent"): 2}
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertTrue(all(c["verdict"] == "PASS" and c["outcome"] == "ran" for c in res["cells"]), res["cells"])

    def test_unreadable_ledger_writes_no_backfill(self):
        r = FakeRemote({})
        r.blips = {("ledger", "chopin"): 2, ("ledger", "cinqcent"): 2}
        res = self.go({}, r)
        self.assertEqual(r.appended, [])
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual([f for f in self.rs.stops.fed if f["class"] != "pass"], [])

    def test_hook_that_left_no_row_gets_one_from_k(self):
        class K(FakeRemote):
            def tick(self):
                FakeRemote.tick(self)
                for h in self.files:   # mint22's K holds its records: the hook timed out
                    self.files[h]["/bkoscratch/holttest1d/t2h-20261108T0300-abcd/mint22/report.txt"] = "x"
        r = K({"mint22": (0, None)})
        res = self.go({}, r)
        self.assertEqual(r.appended, [])
        self.assertEqual([a[a.index("--gv") + 1] for _, a in r.from_k], ["mint22"])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual(by["holt:mint22"]["verdict"], "PASS")
        self.assertEqual(res["exit"], 0, res)

    def test_invalid_pass_rows_fail_the_run(self):
        r = FakeRemote({})
        r.valid = False
        res = self.go({}, r)
        self.assertEqual(res["exit"], 1)
        self.assertTrue(all(c["verdict"] == "PASS" and c["valid"] is False for c in res["cells"]))
        self.assertTrue(any("doesn't count (valid false" in n for n in res["notes"]), res["notes"])
        # (No rerun: attempt 1 made no one-time rescuer, so nothing would change for attempt 2.)
        self.assertEqual([a for a, _ in self.rs.cells_written], [1])
        self.assertFalse(self.r2_starts())

    DF = "/bkoscratch/holttest1d/rescuer/dragonfly6-newfsid.qcow2"

    def made_rescuer(self, remote=None):
        """dragonfly6 on cinqcent, whose attempt 1 makes its one-time rescuer (the facts have
        none of it); the re-plan keys it by the facts' sum, as keys.py would."""
        self.cells.append(self.PC("holt:dragonfly6", "holt:code", keys_={"cinqcent": "4" * 64}))
        self.ctx.facts = {h: {"guests": {}, "rescuers": {"images": {"rescuer.qcow2": {"sha256": RESCUER, "imgsum": None}}}}
                          for h in ("chopin", "cinqcent")}

        def replan(facts=None, ledger_rows=None):
            self.rs.replans = getattr(self.rs, "replans", 0) + 1
            im = (((facts or {}).get("cinqcent") or {}).get("rescuers") or {}).get("images", {}).get(
                "dragonfly6-newfsid.qcow2") or {}
            if im.get("imgsum"):
                k = hashlib.sha256(im["imgsum"].encode()).hexdigest()
                self.rs.plan = FakePlan([self.PC(pc.cell, pc.rule, pc.reasons, {"cinqcent": k}
                                                 if pc.cell == "holt:dragonfly6" else pc.keys) for pc in self.rs.plan.cells])
            return self.rs.plan, [], []
        self.rs.replan = replan
        r = remote or FakeRemote({})
        r.made = {"dragonfly6": [self.DF]}
        return r

    def r2_starts(self):
        return [c for _, op, *c in self.remote.calls if op == "start" and "-r2 2600" in c[0]]

    def test_a_pass_that_made_its_rescuer_reruns_at_its_sum(self):
        r = self.made_rescuer()
        res = self.go({}, r)
        self.assertEqual(r.imgsums, [("cinqcent", [self.DF])])
        im = self.ctx.facts["cinqcent"]["rescuers"]["images"]["dragonfly6-newfsid.qcow2"]
        self.assertEqual((im["sha256"], im["imgsum"]), (None, "img:" + hashlib.sha256(self.DF.encode()).hexdigest()))
        self.assertEqual([a for a, _ in self.rs.cells_written], [1, 2])
        rr = self.rs.cells_written[1][1]
        self.assertEqual(set(rr), {"holt:dragonfly6"})
        self.assertEqual((rr["holt:dragonfly6"]["attempt"], rr["holt:dragonfly6"]["rerun_why"]), (2, "rescuer-made"))
        self.assertTrue(rr["holt:dragonfly6"]["rerun_of"])
        c2 = jload(os.path.join(self.tmp, "cells-r2-cinqcent.json"))["cells"]["dragonfly6"]
        self.assertEqual(c2["planned_key"], hashlib.sha256(im["imgsum"].encode()).hexdigest())
        self.assertEqual(c2["rerun_why"], "rescuer-made")
        self.assertEqual(jload(os.path.join(self.tmp, "cells-cinqcent.json"))["cells"]["dragonfly6"]["planned_key"],
                         "4" * 64)
        self.assertEqual(len(self.r2_starts()), 2)
        self.assertTrue(any(n.startswith("rerun (attempt 1 made its one-time rescuer") and "holt:dragonfly6" in n
                            for n in res["notes"]), res["notes"])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual((by["holt:dragonfly6"]["verdict"], by["holt:dragonfly6"]["attempts"]), ("PASS", 2))
        self.assertEqual(res["exit"], 0, res)

    def test_a_fail_that_made_its_rescuer_reruns_as_a_fail_at_its_sum(self):
        r = self.made_rescuer(FakeRemote({"dragonfly6": (1, "FAIL")}))
        res = self.go({}, r)
        self.assertEqual(r.imgsums, [("cinqcent", [self.DF])])
        rr = self.rs.cells_written[1][1]
        self.assertNotIn("rerun_why", rr["holt:dragonfly6"])
        self.assertFalse(any(n.startswith("rerun (attempt 1 made") for n in res["notes"]), res["notes"])

    def test_a_made_rescuer_with_no_sum_isnt_rerun(self):
        class NoSum(FakeRemote):
            def imgsum(self, host, tool, paths, env):
                self.imgsums.append((host, list(paths)))
                return {}
        r = self.made_rescuer(NoSum({}))
        res = self.go({}, r)
        self.assertEqual([a for a, _ in self.rs.cells_written], [1])
        self.assertFalse(self.r2_starts())
        self.assertTrue(any(n.startswith("no sum of the one-time rescuer attempt 1 made") and "holt:dragonfly6" in n
                            for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 1)

    def test_no_rerun_of_a_made_rescuer_after_a_stop(self):
        class Stops(FakeStops):
            def feed_host(self, host, swap_out_bytes=None, ours_bytes=None):
                if not self.stop_starts:
                    self.stop_starts = True
                    return "stop-starts"
                return "ok"
        self.rs.stops = Stops()
        r = self.made_rescuer()
        res = self.go({}, r)
        self.assertFalse(self.r2_starts())
        self.assertEqual(r.imgsums, [])
        self.assertTrue(any("no rerun of holt:dragonfly6: stop-starts" in n for n in res["notes"]), res["notes"])

    def test_no_rerun_of_a_made_rescuer_on_a_stopped_os(self):
        class Stops(FakeStops):
            stopped_os = {"dragonfly"}
        self.rs.stops = Stops()
        r = self.made_rescuer()
        res = self.go({}, r)
        self.assertFalse(self.rs.cells_written[1:], self.rs.cells_written)
        self.assertTrue(any("stopped by stop-os): holt:dragonfly6" in n for n in res["notes"]), res["notes"])

    OM = "/bkoscratch/holttest1d/rescuer/omnios60-reguid.qcow2"

    def illumos_copy(self, remote=None, other=False):
        """omnios60-mirror and omnios60 on cinqcent, which has no omnios60-reguid.qcow2 yet:
        the mirror's attempt 1 makes it (the todo's order: it starts first), and omnios60
        boots it.  The re-plan keys both at the facts' sum, with real inputs (OTHER: another
        input changes too)."""
        name = "rescuer/omnios60-reguid.qcow2"

        def inp(cell, v):
            out = {"rescuer": {name: v}}
            if other and v != "missing" and cell == "holt:omnios60":
                out["host"] = {"kernel": "ver:changed"}
            return out
        for c in ("holt:omnios60-mirror", "holt:omnios60"):
            self.cells.append(self.PC(c, "holt:code", keys_={"cinqcent": keys.key(c, inp(c, "missing"))}))
        self.ctx.facts = {h: {"guests": {}, "rescuers": {"images": {"rescuer.qcow2": {"sha256": RESCUER, "imgsum": None}}}}
                          for h in ("chopin", "cinqcent")}

        def replan(facts=None, ledger_rows=None):
            self.rs.replans = getattr(self.rs, "replans", 0) + 1
            im = (((facts or {}).get("cinqcent") or {}).get("rescuers") or {}).get("images", {}).get(
                "omnios60-reguid.qcow2") or {}
            if im.get("imgsum"):
                cells = []
                for pc in self.rs.plan.cells:
                    if pc.cell in ("holt:omnios60-mirror", "holt:omnios60"):
                        n = self.PC(pc.cell, pc.rule, pc.reasons, {"cinqcent": keys.key(pc.cell, inp(pc.cell, im["imgsum"]))})
                        n.inp = {"cinqcent": inp(pc.cell, im["imgsum"])}
                        cells.append(n)
                    else:
                        cells.append(pc)
                self.rs.plan = FakePlan(cells)
            return self.rs.plan, [], []
        self.rs.replan = replan
        r = remote or FakeRemote({})
        r.made = {"omnios60-mirror": [self.OM]}
        s = "img:" + hashlib.sha256(self.OM.encode()).hexdigest()
        r.boots = {"omnios60": ("omnios60-reguid.qcow2", keys.key("holt:omnios60", inp("holt:omnios60", s)))}
        r.hold = {"omnios60": 50}
        return r

    def test_a_cell_that_boots_a_copy_made_on_its_host_is_keyed_at_its_sum(self):
        r = self.illumos_copy()
        res = self.go({}, r)
        cj = json.loads(r.files["cinqcent"]["/bkoscratch/t2test/runs/t2h-20261108T0300-abcd/cells.json"])
        self.assertEqual(cj["cells"]["omnios60"]["planned_key"], r.boots["omnios60"][1])
        self.assertEqual(jload(os.path.join(self.tmp, "cells-cinqcent.json"))["cells"]["omnios60"]["planned_key"],
                         r.boots["omnios60"][1])
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual((by["holt:omnios60"]["verdict"], by["holt:omnios60"]["attempts"]), ("PASS", 1))
        # (the maker reruns at the sum, as before; the cell that booted its copy doesn't)
        self.assertEqual(set(self.rs.cells_written[1][1]), {"holt:omnios60-mirror"})
        self.assertTrue(any(n.startswith("keyed at the one-time rescuer holt:omnios60-mirror made on cinqcent")
                            and "holt:omnios60" in n for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 0, res)

    def test_a_cell_whose_row_landed_at_a_copy_made_on_its_host_reruns(self):
        class NoWrite(FakeRemote):
            def write(self, host, path, text):
                if path.endswith("/cells.json"):
                    raise OSError("no room")
                return super().write(host, path, text)
        r = self.illumos_copy(NoWrite({}))
        res = self.go({}, r)
        rr = self.rs.cells_written[1][1]
        self.assertEqual(set(rr), {"holt:omnios60-mirror", "holt:omnios60"})
        self.assertEqual(rr["holt:omnios60"]["rerun_why"], "rescuer-made")
        self.assertEqual(r.imgsums, [("cinqcent", [self.OM])])   # (summed once, for both)
        by = {c["cell"]: c for c in res["cells"]}
        self.assertEqual((by["holt:omnios60"]["verdict"], by["holt:omnios60"]["attempts"]), ("PASS", 2))
        self.assertEqual(res["exit"], 0, res)

    def test_a_key_that_changes_by_more_than_the_copy_isnt_taken(self):
        r = self.illumos_copy(other=True)
        res = self.go({}, r)
        self.assertNotIn("/bkoscratch/t2test/runs/t2h-20261108T0300-abcd/cells.json", r.files["cinqcent"])
        self.assertEqual(set(self.rs.cells_written[1][1]), {"holt:omnios60-mirror", "holt:omnios60"})
        self.assertFalse(any(n.startswith("keyed at the one-time rescuer") for n in res["notes"]), res["notes"])

    def test_no_rerun_after_stop_starts(self):
        class Stops(FakeStops):
            def feed_host(self, host, swap_out_bytes=None, ours_bytes=None):
                if not self.stop_starts:
                    self.stop_starts = True
                    return "stop-starts"
                return "ok"
        self.rs.stops = Stops()
        res = self.go({"mint22": (1, "FAIL")})
        starts = [c for _, op, *c in self.remote.calls if op == "start" and "ht1-queue.sh" in c[0]]
        self.assertFalse([c for c in starts if "-r2 2600" in c[0]], starts)
        self.assertTrue(any("no rerun of holt:mint22: stop-starts" in n for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 1)

    def test_no_rerun_of_a_stopped_os(self):
        class Stops(FakeStops):
            stopped_os = set()

            def feed(self, res):
                self.fed.append(res)
                if res["verdict"] == "FAIL" and "linux" not in self.stopped_os:
                    self.stopped_os.add("linux")
                    return "stop-os linux"
                return "ok"
        self.rs.stops = Stops()
        res = self.go({"debian13": (1, "FAIL")})
        self.assertFalse(self.rs.cells_written[1:], self.rs.cells_written)
        self.assertTrue(any("stopped by stop-os): holt:debian13" in n for n in res["notes"]), res["notes"])

    def stopping_remote(self, outcomes):
        """A FakeRemote whose queue runners end, starting nothing more, once their host has
        the queue's stop (ht1-queue.sh's queue/RUN/stop)."""
        class Stopping(FakeRemote):
            def tick(self):
                for (host, pid), p in self.procs.items():
                    if p["alive"] and p["kind"] == "queue" and f"{holt.QUEUE}/{p['qrun']}/stop" in self.files[host]:
                        p["alive"] = False
                FakeRemote.tick(self)
        return Stopping(outcomes)

    def test_sigterm_stops_the_runners_and_resume_reruns_nothing(self):
        r = self.stopping_remote({"redox": (1, "FAIL")})   # (the first line: it runs, and would rerun)
        tick, sent = r.tick, []

        def tick_then_term():
            tick()
            if not sent and any((r.files[h].get(holt.QUEUE + "/t2h-20261108T0300-abcd/done") or "").count("\n") > 1
                                for h in r.files):
                sent.append(1)
                os.kill(os.getpid(), signal.SIGTERM)   # as `kill PID` of the lock holder, after one job
        r.tick = tick_then_term
        before = signal.getsignal(signal.SIGTERM)
        with self.assertRaises(KeyboardInterrupt) as cm:
            holt.run(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        r.tick = tick
        self.assertEqual(cm.exception.args, ("SIGTERM",))
        self.assertIs(signal.getsignal(signal.SIGTERM), before)   # (put back)
        q1 = holt.QUEUE + "/t2h-20261108T0300-abcd"
        for h in ("chopin", "cinqcent"):   # the file the runners read, saying why
            self.assertEqual(r.files[h].get(q1 + "/stop"), "t2 on the Mac: SIGTERM: nothing more starts\n")
        self.assertTrue(any(f"wrote {q1}/stop on chopin, cinqcent: nothing more starts" in x for x in self.rs.logged),
                        self.rs.logged)
        # `t2 resume`: the rows the runners left, no rerun queue, the stop stands.
        res = holt.resume(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        starts = [c[0] for _, op, *c in r.calls if op == "start" and "ht1-queue.sh" in c[0]]
        self.assertEqual(len(starts), 2, starts)
        self.assertFalse([c for c in starts if "-r2 2600" in c], starts)
        self.assertTrue(any(s.startswith(f"stop-starts: interrupted (SIGTERM): wrote {q1}/stop") for s in res["stops"]),
                        res["stops"])
        self.assertTrue(any(c["outcome"] == "skipped" for c in res["cells"]), res["cells"])
        self.assertTrue(any("the run was interrupted (SIGTERM)" in n for n in res["notes"]), res["notes"])
        self.assertEqual(res["exit"], 1)

    def test_ctrl_c_before_any_queue_stops_nothing_on_the_hosts(self):
        r = FakeRemote({})

        def gate(ctx):
            raise KeyboardInterrupt()   # Ctrl-C (SIGINT) during the gate
        with self.assertRaises(KeyboardInterrupt):
            holt.run(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=gate)
        self.assertFalse([p for h in r.files for p in r.files[h] if p.endswith("/stop")])
        self.assertTrue(any("SIGINT: no queue of t2h-20261108T0300-abcd under way" in x for x in self.rs.logged),
                        self.rs.logged)
        res = holt.resume(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(res["exit"], 0, res)   # (a resume runs it all)

    def test_ctrl_c_in_a_rerun_stops_both_queues_left(self):
        r = self.stopping_remote({"mint22": (1, "FAIL")})

        def sleep(s):
            if any(p["kind"] == "queue" and p["qrun"].endswith("-r2") for p in r.procs.values()):
                raise KeyboardInterrupt()
        with self.assertRaises(KeyboardInterrupt):
            holt.run(self.ctx, self.plan, remote=r, sleep=sleep, poll=0, gate=self.gate)
        q1 = holt.QUEUE + "/t2h-20261108T0300-abcd"
        self.assertNotIn(q1 + "/stop", r.files["chopin"])          # (attempt 1 had finished)
        self.assertEqual(r.files["chopin"].get(q1 + "-r2/stop"), "t2 on the Mac: SIGINT: nothing more starts\n")

    def test_offline_guests_are_an_os_of_their_own(self):
        sf = holt.spec_of(self.ctx)
        self.assertEqual([holt.os_of(sf, c) for c in ("holt:redox", "holt:sculpt2610", "holt:debian13",
                                                      "holt:debian13+oneshot", "holt:freebsd15")],
                         ["redox", "sculpt2610", "linux", "linux", "freebsd"])
        self.assertEqual(holt.plat_of(sf, "holt:redox"), "linux")   # (its bko-holt stays linux's)

    def test_replan_after_the_gate(self):
        # R15: the re-plan drops mint22 and adds netbsd11, a platform not built yet.
        both = {"chopin": "1" * 64, "cinqcent": "1" * 64}
        after = FakePlan([pc for pc in self.cells if pc.cell != "holt:mint22"]
                         + [self.PC("holt:netbsd11", "holt:plan-diff", keys_=both)])
        self.rs.replan_to = after
        res = self.go({})
        r = self.remote
        builds = [re.search(r"--reserved \S+ (\S+)", c[0]).group(1) for _, op, *c in r.calls
                  if op == "start" and "build-holt.sh --reserved" in c[0]]
        self.assertEqual(builds, ["linux", "freebsd", "openbsd", "netbsd"])
        todo = r.written[("chopin", holt.QUEUE + "/t2h-20261108T0300-abcd/todo")].split()
        self.assertIn("netbsd11", todo)
        self.assertNotIn("mint22", todo)
        self.assertTrue(any(n == "due after the re-plan: holt:netbsd11" for n in res["notes"]), res["notes"])
        self.assertTrue(any(n == "dropped after the re-plan: holt:mint22" for n in res["notes"]), res["notes"])
        self.assertEqual(sorted(c["cell"] for c in res["cells"]), sorted(c.cell for c in after.cells))
        self.assertEqual(res["exit"], 0, res)

    def test_a_build_on_a_host_outside_hosts_is_copied_not_redone(self):
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        r = FakeRemote({})
        old = "bko-holt linux, an earlier run's"
        info = {"platform": "linux", "sha256": hashlib.sha256(old.encode()).hexdigest(), "host": "chopin"}
        r.files["chopin"][hb + "/bko-holt"] = old
        r.files["chopin"][hb + "/build-linux.json"] = json.dumps(info, sort_keys=True) + "\n"
        self.rs.hosts = ["cinqcent"]
        self.cells[:] = [pc for pc in self.cells if pc.cell in ("holt:debian13", "holt:mint22")]
        for pc in self.cells:
            pc.keys = {"cinqcent": "1" * 64}
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertFalse([1 for _, op, *c in r.calls if op == "start" and "--reserved" in c[0]])
        self.assertEqual(r.files["chopin"][hb + "/bko-holt"], old)       # never written over
        self.assertEqual(r.files["cinqcent"][hb + "/bko-holt"], old)     # copied from there
        self.assertIn(info["sha256"] + " *bko-holt", r.files["cinqcent"][hb + "/SHA256SUMS"])

    def reused(self, info, bi):
        # Audit F19: a run that only reuses CODE's builds (at the same CODE, from a dirty
        # checkout) never names its own commit in BUILD-INFO.
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        self.ctx.copy_preview = {"commit": "d" * 40, "dirty": {"stick/x": "M"}}
        self.cells[:] = [pc for pc in self.cells if pc.cell in ("holt:debian13", "holt:mint22")]
        r = FakeRemote({})
        old = "bko-holt linux, an earlier run's"
        info = dict(info, platform="linux", sha256=hashlib.sha256(old.encode()).hexdigest(), host="chopin")
        for h in ("chopin", "cinqcent"):
            r.files[h][hb + "/bko-holt"] = old
            r.files[h][hb + "/build-linux.json"] = json.dumps(info, sort_keys=True) + "\n"
            r.files[h][hb + "/BUILD-INFO"] = bi
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertFalse([1 for _, op, *c in r.calls if op == "start" and "build-holt.sh --reserved" in c[0]])
        out = {r.files[h][hb + "/BUILD-INFO"].split("\n")[0] for h in ("chopin", "cinqcent")}
        self.assertEqual(len(out), 1, out)
        return out.pop()

    def test_a_run_that_reuses_builds_keeps_their_commit(self):
        # The builder's, as build-PLAT.json says.
        head = self.reused({"commit": "a" * 40, "dirty": False}, "")
        self.assertTrue(head.startswith(f"bko-holt code {'c' * 64} (holt aaaaaaa), "), head)

    def test_a_reused_build_from_before_commits_keeps_build_infos(self):
        # A build-PLAT.json from before builds carried their commit: what BUILD-INFO said.
        head = self.reused({}, f"bko-holt code {'c' * 64} (holt 1234567), HoltTest2's builds\n")
        self.assertTrue(head.startswith(f"bko-holt code {'c' * 64} (holt 1234567), "), head)

    def built_from(self, dirty):
        hb = "/bkoscratch/t2test/holt-bin/" + "c" * 64
        self.ctx.copy_preview = {"commit": "d" * 40, "dirty": dirty}
        res = self.go({})
        self.assertEqual(res["exit"], 0, res)
        r = self.remote
        out = set()
        for h in ("chopin", "cinqcent"):
            j = json.loads(r.files[h][hb + "/build-linux.json"])
            out.add((r.files[h][hb + "/BUILD-INFO"].split(", ")[0], j["commit"], j["dirty"]))
        self.assertEqual(len(out), 1, out)
        return out.pop()

    def test_a_build_names_this_runs_commit(self):
        # Another session's uncommitted files (testvm/, stick/), holt's tests and
        # *.md: nothing a build reads, so the build is the commit's (audit F19
        # review 2: a Mac run from the shared checkout made every build .dirty,
        # and img-refresh-holt.sh refused it for good).
        dirty = {"stick/x": "M", "testvm/test2/t2lib/x.py": "??", "holt/README.md": "M", "holt/tests/t.rs": "M"}
        self.assertEqual(self.built_from(dirty), (f"bko-holt code {'c' * 64} (holt ddddddd)", "d" * 40, False))

    def test_a_build_from_uncommitted_code_says_dirty(self):
        self.assertEqual(self.built_from({"stick/x": "M", "holt/src/main.rs": "M"}),
                         (f"bko-holt code {'c' * 64} (holt ddddddd.dirty)", "d" * 40, True))

    def test_a_build_by_an_uncommitted_build_script_says_dirty(self):
        self.assertEqual(self.built_from({"testvm/holttest1d/build-holt.sh": "M"})[1:], ("d" * 40, True))

    def test_resume_before_cells_json_keeps_the_copy(self):
        class Slow(FakeRemote):
            builds_seen = 0

            def tick(self):
                if any(p["kind"] == "build" and p["alive"] for p in self.procs.values()):
                    self.builds_seen += 1
                    if self.builds_seen < 6:
                        return
                FakeRemote.tick(self)

        r = Slow({})
        copy = dict(self.rs.copy)
        clock = iter(range(0, 10 ** 9, 3600 * 5))   # the first wait for a build runs past BUILD_TIMEOUT_S
        res = holt.run(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate,
                       clock=lambda: next(clock))
        self.assertEqual(res["exit"], 1)
        self.assertTrue(res["stops"][0].startswith("stop-family: bko-holt builds still running"), res["stops"])
        # run.py's resume: the copy from cells-HOST.json, which isn't written yet.
        self.rs.copy = {h: {} for h in self.rs.hosts}
        res = holt.resume(self.ctx, self.plan, remote=r, sleep=lambda s: None, poll=0, gate=self.gate)
        self.assertEqual(self.rs.copy, copy)
        self.assertEqual(res["exit"], 0, res)

    def test_image_sums_before_the_replan(self):
        disks = ["/home/m/backotter-work/vms/redox/redox.qcow2"]
        self.ctx.facts = {h: {"guests": {"redox": {"generation": None, "imgsum": None,
                                                   "disks": [{"path": disks[0], "size": 1, "mtime": 1}]},
                                         "openbsd8": {"generation": GEN, "imgsum": None, "disks": []}},
                              "rescuers": {"images": {"openbsd8-newduid.qcow2": {"sha256": None, "imgsum": None},
                                                      "rescuer.qcow2": {"sha256": RESCUER, "imgsum": None}}}}
                          for h in ("chopin", "cinqcent")}
        res = self.go({})
        r = self.remote
        self.assertEqual(sorted(r.imgsums), [("chopin", ["/bkoscratch/holttest1d/rescuer/openbsd8-newduid.qcow2"]),
                                             ("cinqcent", disks)])   # openbsd8 runs on chopin, redox on cinqcent
        f = self.ctx.facts
        self.assertEqual(f["cinqcent"]["guests"]["redox"]["imgsum"],
                         "img:" + hashlib.sha256(f"redox.qcow2\t{hashlib.sha256(disks[0].encode()).hexdigest()}\n"
                                                 .encode()).hexdigest())
        self.assertTrue(f["chopin"]["rescuers"]["images"]["openbsd8-newduid.qcow2"]["imgsum"].startswith("img:"))
        self.assertIsNone(f["chopin"]["guests"]["redox"]["imgsum"])   # (redox isn't chopin's)
        self.assertEqual(res["exit"], 0, res)

# --- ht1-lib.sh's ht_t2_row (bash 4 or newer) --------------------------------------------------------

def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            if subprocess.run([b, "-c", "type timeout realpath"], capture_output=True).returncode == 0:
                return b
    return None


# --- build-holt.sh --reserved's scratch: RAM first, the SSD for overflow (img-speed.md F8) ------------

FAKE_CMP_RUN = r"""#!/usr/bin/env bash
# a fake cmp-run.sh (it knows --reserve-ssd): its figures from FAKE_SSD and FAKE_AFTER
case $1 in
    --ssd-free) [[ -n ${FAKE_SSD:-} ]] || exit 1; echo "$FAKE_SSD" ;;
    --free) [[ -n ${FAKE_AFTER:-} ]] || exit 1; printf '9.0 9.0\nwaiting 0\nafter %s\n' "$FAKE_AFTER" ;;
    *) printf '%s\n' "$@" >"$FAKE_ARGS"
       for a in "$@"; do [[ $a == TMPDIR=* && -d ${a#TMPDIR=} ]] && echo "made ${a#TMPDIR=}" >>"$FAKE_ARGS"; done
       exit 0 ;;
esac
"""


@unittest.skipUnless(modern_bash(), "needs bash 4 or newer with timeout and realpath (the test hosts')")
class BuildHoltScratch(unittest.TestCase):
    """build-holt.sh --where and --reserved: where a build's scratch goes, by the host's
    scratch_mode and the room a (fake) cmp-run.sh says it has now."""
    TOOL = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-f8-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.cmp = os.path.join(self.d, "cmp-run.sh")
        wr(self.cmp, FAKE_CMP_RUN)
        os.chmod(self.cmp, 0o755)
        self.ram, self.ssd = os.path.join(self.d, "ram"), os.path.join(self.d, "ssd")
        os.makedirs(self.ram)
        os.makedirs(self.ssd)
        self.args = os.path.join(self.d, "args")

    def run_tool(self, verb, mode, ssd=None, after=None, reserve=None, cmp=None, plat="linux"):
        e = {k: v for k, v in os.environ.items() if k not in ("T2_HOST_ROOT", "HOLT_RESERVE", "HOLT_CRATE")}
        e.update({"SCRATCH_MODE": mode, "HOLT_CMP_RUN": cmp or self.cmp, "HOLT_RAM_ROOT": self.ram,
                  "HOLT_SSD_ROOT": self.ssd, "FAKE_ARGS": self.args, "HOLT_LOGS": os.path.join(self.d, "logs")})
        for k, v in (("FAKE_SSD", ssd), ("FAKE_AFTER", after), ("HOLT_RESERVE", reserve)):
            if v is not None:
                e[k] = v
        return subprocess.run([modern_bash(), self.TOOL, verb, "r1", plat], capture_output=True, text=True,
                              env=e, timeout=60)

    def where(self, *a, **kw):
        p = self.run_tool("--where", *a, **kw)
        self.assertEqual(p.returncode, 0, p.stderr)
        return p.stdout.strip()

    def test_where(self):
        ram, ssd = f"ram {self.ram}/t2b-r1-linux", f"ssd {self.ssd}/t2b-r1-linux"
        # mode ram: the RAM disk, whatever the room (every build before F8)
        self.assertEqual(self.where("ram", ssd="100", after="0 0"), ram)
        # overflow: the RAM disk when D fits it now and D + 4 the memory, else the SSD when it has D
        self.assertEqual(self.where("overflow", ssd="100", after="5.0 20.0"), ram)
        self.assertEqual(self.where("overflow", ssd="100", after="3.0 7.0"), ram)
        self.assertEqual(self.where("overflow", ssd="100", after="2.9 20.0"), ssd)
        self.assertEqual(self.where("overflow", ssd="100", after="5.0 6.9"), ssd)
        self.assertEqual(self.where("overflow", ssd="100", after="5.0 20.0", reserve="6.5"), ssd)
        self.assertEqual(self.where("overflow", ssd="100", after=None), ssd)   # (--free can't say)
        # ... and the RAM disk's line when the SSD has no room for it either
        self.assertEqual(self.where("overflow", ssd="2.5", after="0 0"), ram)
        self.assertEqual(self.where("overflow", ssd=None, after="0 0"), ram)
        # ssd: the SSD when it has the room
        self.assertEqual(self.where("ssd", ssd="3", after="9 20"), ssd)
        self.assertEqual(self.where("ssd", ssd="1", after="9 20"), ram)
        # a cmp-run.sh with no --reserve-ssd (a host not synced yet): mode ram
        old = os.path.join(self.d, "old-cmp-run.sh")
        wr(old, FAKE_CMP_RUN.replace("--reserve-ssd", "--reserve"))
        os.chmod(old, 0o755)
        self.assertEqual(self.where("overflow", ssd="100", after="0 0", cmp=old), ram)
        p = self.run_tool("--where", "overflow", plat="nosuch")
        self.assertEqual(p.returncode, 2)

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU rm's --one-file-system (the test hosts')")
    def test_reserved_on_the_ssd(self):
        p = self.run_tool("--reserved", "overflow", ssd="100", after="1.0 20.0")
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertIn(f"scratch on the SSD, {self.ssd}/t2b-r1-linux (the RAM disk has no room for 3 GiB now)", p.stdout)
        got = rd(self.args).splitlines()
        tmp = f"{self.ssd}/t2b-r1-linux"
        self.assertEqual(got[:5], ["--reserve-ssd", "3", "4", "env", f"TMPDIR={tmp}"])
        self.assertEqual(got[-1], f"made {tmp}")
        self.assertFalse(os.path.exists(tmp))   # (removed after)
        self.assertEqual(rd(os.path.join(self.d, "logs", "exit")).strip(), "0")

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU rm's --one-file-system (the test hosts')")
    def test_reserved_in_ram_needs_the_ram_disk(self):
        p = self.run_tool("--reserved", "overflow", ssd="100", after="9.0 20.0")
        self.assertEqual(p.returncode, 2)
        self.assertIn(f"no RAM disk at {self.ram}", p.stderr)   # (a plain directory: no mount point)
        self.assertFalse(os.path.exists(self.args))
        self.assertEqual(rd(os.path.join(self.d, "logs", "exit")).strip(), "2")


@unittest.skipUnless(modern_bash(), "needs bash 4 or newer with timeout and realpath (the test hosts')")
class HookShell(unittest.TestCase):
    def run_hook(self, tool, env=None, args="0 0 --k /x/K"):
        d = tempfile.mkdtemp(prefix="t2-p5-hook-")
        self.addCleanup(shutil.rmtree, d, True)
        t = os.path.join(d, "testvm")
        os.makedirs(os.path.join(t, "test2"))
        if tool:
            wr(os.path.join(t, "test2", "t2-host"), tool)
        lib = os.path.join(WT, "testvm", "holttest1d", "ht1-lib.sh")
        script = (f". {lib}; T={t} W={d}/work R=/x/R RUN=${{RUN:-r1}} GV=fake; ht_t2_row {args}; echo rc=$?")
        e = dict(os.environ, **(env or {}))
        p = subprocess.run([modern_bash(), "-c", script], capture_output=True, text=True, env=e, timeout=60)
        args_file = os.path.join(d, "args")
        return p, (rd(args_file) if os.path.exists(args_file) else None), d

    TOOL = ("import os, sys\nopen(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', 'args'), 'w')"
            ".write(' '.join(sys.argv[1:]) + ' T2_WORK=' + os.environ.get('T2_WORK', '') + '\\n')\n")

    def test_ok(self):
        p, args, d = self.run_hook(self.TOOL + "print('chopin-20261108T040000Z-0123abcd')\n")
        self.assertIn("rc=0", p.stdout)
        self.assertEqual(p.stderr.strip().splitlines()[-1].split(": ", 1)[1],
                         "note: Test2 ledger row chopin-20261108T040000Z-0123abcd")
        self.assertEqual(args.strip(), f"row holt --k /x/K --r /x/R --run r1 --gv fake --driver bash --rc 0 --code 0 "
                                       f"T2_WORK={d}/work")

    def test_failing_missing_and_off(self):
        p, _, _ = self.run_hook(self.TOOL + "sys.stderr.write('boom\\n'); sys.exit(3)\n")
        self.assertIn("rc=0", p.stdout)
        self.assertRegex(p.stderr, r"note: no Test2 ledger row \(\S+ exit 3: boom\)")
        p, _, _ = self.run_hook(None)
        self.assertIn("rc=0", p.stdout)
        self.assertRegex(p.stderr, r"note: no Test2 ledger row \(\S+/test2/t2-host isn't there\)")
        for env in ({"HT_CLEAN": "0"}, {"RUN": "debug"}):
            p, args, _ = self.run_hook(self.TOOL, env=env)
            self.assertEqual((p.stderr.strip(), args), ("", None), env)


# --- build-holt.sh: a build guest that hangs at boot ---------------------------------------------

class BuildGuestBoot(unittest.TestCase):
    """2026-12-08, t2h-20261208T0552-b6e0 on czerny: haiku6's boot stopped in driver init (its
    serial log ends at auich's init_hardware, where the three good builds before it go on to
    register_domain), vm_boot waited out its 600 s and the haiku build failed, skipping
    holt:haiku6.  A fresh --snapshot boot is a new machine: build-holt.sh boots once more after
    a boot whose sshd never answered, and only then; vm_boot's other failures (no guest, the port
    taken, QEMU gone) are not a hang a second boot mends."""

    BUILD_HOLT = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")

    def run_fn(self, answers):
        """boot_build_guest with a vm_boot that answers ANSWERS in turn ("up", "hang", "port"):
        (rc, stderr, calls, files in LOGS)."""
        with open(self.BUILD_HOLT, encoding="utf-8") as f:
            text = f.read()
        m = re.search(r"^boot_build_guest\(\) \{\n.*?^\}\n", text, re.S | re.M)
        self.assertIsNotNone(m, "build-holt.sh defines boot_build_guest")
        d = tempfile.mkdtemp(prefix="t2-bh-boot-")
        self.addCleanup(shutil.rmtree, d, True)
        logs = os.path.join(d, "logs")
        os.makedirs(logs)
        stub = r'''
n=0
vm_boot() {
    n=$((n + 1)); echo "$n $*" >>"$D/calls"
    local a; a=$(sed -n "${n}p" "$D/answers")
    echo "serial of boot $n" >"$LOGS/serial.log"; echo "qemu $n" >"$LOGS/vm-run.log"
    case $a in
        up) return 0 ;;
        hang) echo "vm_boot: $1's sshd didn't come up (serial console: $LOGS/serial.log)" >&2; return 1 ;;
        *) echo "vm_boot: port $2 is in use" >&2; return 1 ;;
    esac
}
'''
        with open(os.path.join(d, "answers"), "w") as f:
            f.write("\n".join(answers) + "\n")
        script = stub + m.group(0) + "boot_build_guest\n"
        env = dict(os.environ, D=d, LOGS=logs, VM="haiku6", PORT="2600", WORK=d)
        p = subprocess.run(["bash", "-c", "set -euo pipefail\n" + script], capture_output=True, text=True, env=env, timeout=30)
        calls = []
        if os.path.exists(os.path.join(d, "calls")):
            with open(os.path.join(d, "calls"), encoding="utf-8") as f:
                calls = f.read().splitlines()
        return p.returncode, p.stderr, calls, sorted(os.listdir(logs))

    def test_a_hang_boots_once_more(self):
        rc, err, calls, files = self.run_fn(["hang", "up"])
        self.assertEqual(rc, 0, err)
        self.assertEqual(len(calls), 2)
        self.assertIn("haiku6's sshd didn't come up", err)
        self.assertIn("build-holt: booting haiku6 once more", err)
        self.assertEqual(files, ["serial-try1.log", "serial.log", "vm-run-try1.log", "vm-run.log"])
        self.assertIn("--snapshot", calls[1])

    def test_two_hangs_fail(self):
        rc, err, calls, _ = self.run_fn(["hang", "hang", "up"])
        self.assertEqual(rc, 1)
        self.assertEqual(len(calls), 2)

    def test_other_failures_are_not_retried(self):
        rc, err, calls, files = self.run_fn(["port", "up"])
        self.assertEqual(rc, 1)
        self.assertEqual(len(calls), 1)
        self.assertIn("port 2600 is in use", err)
        self.assertNotIn("once more", err)

    def test_up_at_once(self):
        rc, err, calls, _ = self.run_fn(["up"])
        self.assertEqual((rc, len(calls), err), (0, 1, ""))


# --- build-holt.sh: Haiku's Rust is older than our rust-version ------------------------------------

class BuildHoltHaikuFloor(unittest.TestCase):
    """Haiku's packaged Rust is 1.94.1 and our rust-version 1.95: cargo gets --ignore-rust-version in
    Haiku's guest, for both programs, and in no other platform's."""

    def test_haiku_alone(self):
        with open(os.path.join(WT, "testvm", "holttest1d", "build-holt.sh"), encoding="utf-8") as f:
            text = f.read()
        m = re.search(r'^no_floor=\n.*no_floor=.*$', text, re.M)
        self.assertIsNotNone(m, "build-holt.sh sets no_floor")
        for plat, want in (("haiku", " --ignore-rust-version"), ("freebsd", ""), ("illumos", "")):
            p = subprocess.run(["bash", "-euc", m.group(0) + '\nprintf %s "$no_floor"'], capture_output=True, text=True,
                               env=dict(os.environ, PLATFORM=plat), timeout=10)
            self.assertEqual((p.returncode, p.stdout), (0, want), plat)
        for d in ("/tmp/rescue/rescue", "/tmp/holt"):   # (UNROLL_FIX: Rust issue 164297)
            self.assertIn(f"cd {d} && env RUSTFLAGS='$UNROLL_FIX' cargo build --release --offline$no_floor 2>&1", text)


# --- build-holt.sh: illumos's VM build needs no libgcc_s ------------------------------------------

class BuildHoltNoLibgccS(unittest.TestCase):
    """2026-12-21, holt:oi2610 "libgcc_s.so.1: open failed": on illumos, no_libgcc_s refuses a
    VM-built bko-holt or bko-rescue whose DT_NEEDED still names libgcc_s, or can't be read (the
    .part goes, exit 1: nothing lands); another platform's isn't looked at."""

    BUILD_HOLT = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")

    def fn(self, path, name):
        """NAME's definition in PATH, by a sed range (its first line to the next "}" line)."""
        p = subprocess.run(["sed", "-n", f"/^{name}() {{/,/^}}$/p", path], capture_output=True, text=True, timeout=10)
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertTrue(p.stdout.startswith(f"{name}() {{"), f"{os.path.basename(path)} defines {name}")
        return p.stdout

    def guard(self, plat, needed=None, data=None):
        """no_libgcc_s on a .part (a fixture ELF needing NEEDED, else DATA) under PLATFORM PLAT:
        (rc, stdout, stderr, whether the .part is still there)."""
        from test_holt_cross import elf
        d = tempfile.mkdtemp(prefix="t2-bh-gcc-")
        self.addCleanup(shutil.rmtree, d, True)
        part, logs = os.path.join(d, "bko-holt.part"), os.path.join(d, "logs")
        os.makedirs(logs)
        if needed is not None:
            elf(part, interp="/usr/lib/amd64/ld.so.1", needed=needed)
        else:
            with open(part, "wb") as f:
                f.write(data)
        script = "set -euo pipefail\n" + self.fn(self.BUILD_HOLT, "no_libgcc_s") + 'no_libgcc_s "$1"\necho landed\n'
        env = dict(os.environ, PLATFORM=plat, HERE=os.path.join(WT, "testvm", "holttest1d"), LOGS=logs, BIN="bko-holt")
        p = subprocess.run(["bash", "-c", script, "bash", part], capture_output=True, text=True, env=env, timeout=60)
        return p.returncode, p.stdout, p.stderr, os.path.exists(part)

    STATIC = ("librt.so.1", "libpthread.so.1", "libumem.so.1", "libc.so.1")   # (copland's, by hand)

    def test_illumos(self):
        self.assertEqual(self.guard("illumos", needed=self.STATIC), (0, "landed\n", "", True))
        rc, out, err, kept = self.guard("illumos", needed=("libgcc_s.so.1",) + self.STATIC)
        self.assertEqual((rc, out, kept), (1, "", False), err)
        self.assertIn("build-holt: the illumos bko-holt must need no libgcc_s", err)
        self.assertIn("DT_NEEDED names libgcc_s.so.1", err)
        for data in (b"junk", b""):
            rc, out, err, kept = self.guard("illumos", data=data)
            self.assertEqual((rc, out, kept), (1, "", False), err)
            self.assertIn("can't read its DT_NEEDED", err)

    def test_other_platforms_are_not_looked_at(self):
        for kw in (dict(needed=self.STATIC), dict(needed=("libgcc_s.so.1",) + self.STATIC), dict(data=b"junk")):
            self.assertEqual(self.guard("freebsd", **kw), (0, "landed\n", "", True), kw)

    def test_both_builds_are_checked_before_they_land(self):
        with open(self.BUILD_HOLT, encoding="utf-8") as f:
            text = f.read()
        for part in ("$OUT/$BIN.part", "$OUT/bko-holt.part"):   # (bko-rescue's, bko-holt's)
            p = re.escape(f'"{part}"')   # its copy out of the guest, the check, then its chmod (and checksum) and mv
            self.assertRegex(text, rf" >{p}\n *no_libgcc_s {p}\n *chmod 755 {p}\n(?: *sum=.*{p}.*\n)? *mv {p} ", part)

    # illumos-cc.sh's vm_illumos_cc: the guest's /tmp/bko-cc, for the VM build and E2 step 2's native tests
    ILLUMOS_CC = os.path.join(WT, "testvm", "holttest1d", "illumos-cc.sh")
    HOLT_E2 = os.path.join(WT, "testvm", "holttest1d", "holt-e2.sh")
    WRAPPER = ('#!/bin/sh\n'
               'for a do shift; if [ "$a" = -lgcc_s ]; then set -- "$@" -lgcc_eh; else set -- "$@" "$a"; fi; done\n'
               'exec gcc "$@"\n')
    LINKER = "; CARGO_TARGET_X86_64_UNKNOWN_ILLUMOS_LINKER=/tmp/bko-cc; export CARGO_TARGET_X86_64_UNKNOWN_ILLUMOS_LINKER"

    def cc(self, plat, ssh_rc=0, e=True):
        """vm_illumos_cc PLAT, illumos-cc.sh sourced, under set -euo pipefail (E; else -uo, holt-e2.sh's,
        and its rc said), with a vm_ssh that keeps its command and what it was given (what the guest's
        file would hold), then exits SSH_RC: (rc, stdout: the env after it, the command, the text; None
        when vm_ssh never ran)."""
        d = tempfile.mkdtemp(prefix="t2-bh-cc-")
        self.addCleanup(shutil.rmtree, d, True)
        stub = 'vm_ssh() { printf %s "$1" >"$D/cmd"; cat >"$D/text"; return "$SSH_RC"; }\n'
        script = (f"set -{'e' if e else ''}uo pipefail\n" + stub + '. "$2"\n' +
                  'env="PATH=/g; export PATH"\nvm_illumos_cc "$1"' + ("" if e else ' || echo "rc $?"') +
                  '\nprintf "%s\\n" "$env"\n')
        p = subprocess.run(["bash", "-c", script, "bash", plat, self.ILLUMOS_CC], capture_output=True, text=True,
                           env=dict(os.environ, D=d, SSH_RC=str(ssh_rc)), timeout=30)
        got = tuple(rd(os.path.join(d, n)) if os.path.exists(os.path.join(d, n)) else None for n in ("cmd", "text"))
        return (p.returncode, p.stdout) + got

    def test_illumos_cc_writes_the_wrapper(self):
        self.assertEqual(self.cc("illumos"), (0, "PATH=/g; export PATH" + self.LINKER + "\n",
                                              "cat >/tmp/bko-cc && chmod 755 /tmp/bko-cc", self.WRAPPER))
        # The wrapper: each bare -lgcc_s, and nothing else, becomes -lgcc_eh (a gcc that prints its args).
        d = tempfile.mkdtemp(prefix="t2-bh-cc-")
        self.addCleanup(shutil.rmtree, d, True)
        os.makedirs(os.path.join(d, "bin"))
        wr(os.path.join(d, "bin", "gcc"), '#!/bin/sh\nfor a do printf "[%s]\\n" "$a"; done\n')
        os.chmod(os.path.join(d, "bin", "gcc"), 0o755)
        wr(os.path.join(d, "bko-cc"), self.WRAPPER)
        args = ["-o", "out dir/x", "-lgcc_s", "", "-lgcc_s_x", "-Wl,-lgcc_s", "-lc", "-lgcc_s"]
        p = subprocess.run(["sh", os.path.join(d, "bko-cc")] + args, capture_output=True, text=True, timeout=30,
                           env=dict(os.environ, PATH=os.path.join(d, "bin") + os.pathsep + os.environ["PATH"]))
        self.assertEqual((p.returncode, p.stdout.splitlines()),
                         (0, [f"[{a}]" for a in ["-o", "out dir/x", "-lgcc_eh", "", "-lgcc_s_x", "-Wl,-lgcc_s", "-lc",
                                                 "-lgcc_eh"]]), p.stderr)

    def test_illumos_cc_elsewhere_nothing(self):
        self.assertEqual(self.cc("freebsd"), (0, "PATH=/g; export PATH\n", None, None))

    def test_illumos_cc_failed_write_fails_the_build(self):
        rc, out, cmd, text = self.cc("illumos", ssh_rc=255)
        self.assertEqual((rc, out, text), (255, "", self.WRAPPER))   # (set -e: nothing after it ran)
        rc, out, cmd, text = self.cc("illumos", ssh_rc=255, e=False)   # (holt-e2.sh's || fail_rest)
        self.assertEqual((rc, out), (0, "rc 255\nPATH=/g; export PATH\n"))

    def test_both_vm_builds_link_through_it(self):
        # (build-holt.sh's set -e stops on a failed write; holt-e2.sh, set -uo, says so with fail_rest)
        for path, line, build in ((self.BUILD_HOLT, r'^vm_illumos_cc "\$PLATFORM"$', "cargo build --release --offline"),
                                  (self.HOLT_E2, r'^vm_illumos_cc "\$PLATFORM" \|\| fail_rest ".+"$',
                                   "cargo test --no-run --offline")):
            with open(path, encoding="utf-8") as f:
                text = f.read()
            self.assertNotIn("/tmp/bko-cc &&", text, path)   # (the wrapper in one place)
            src = re.search(r'^\. "\$HERE/illumos-cc\.sh"$', text, re.M)   # (beside the script, as its siblings)
            call = re.search(line, text, re.M)
            self.assertIsNotNone(src, path)
            self.assertIsNotNone(call, path)
            self.assertLess(src.start(), call.start(), path)
            self.assertLess(call.start(), text.find(build), path)
            self.assertLess(text.find('env="PATH=$GUEST_PATH; export PATH"'), call.start(), path)


@unittest.skipUnless(modern_bash(), "needs bash 4 or newer with timeout and realpath (the test hosts')")
class BuildHoltStdin(unittest.TestCase):
    """2026-12-15, the first bko-rescue round: `ssh HOST bash -s <<EOS` ran build-holt.sh for
    the seven and then img-refresh-rescue.sh, and the latter never ran (the ssh exit 0): a build's
    guest ssh (vm_ssh, no -n) read the rest of the script off bash's stdin.  build-holt.sh reads
    none: here a cargo that reads its stdin stands for every command under it."""

    BUILD_HOLT = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")

    def test_a_script_on_stdin_goes_on_after_it(self):
        d = tempfile.mkdtemp(prefix="t2-bh-stdin-")
        self.addCleanup(shutil.rmtree, d, True)
        seen = os.path.join(d, "stdin-seen")
        cargo = os.path.join(d, "bin", "cargo")
        os.makedirs(os.path.dirname(cargo))
        wr(cargo, f'#!/bin/sh\ncat >"{seen}"\necho "no build here" >&2\nexit 1\n')
        os.chmod(cargo, 0o755)
        readelf = os.path.join(d, "bin", "readelf")   # (build-holt.sh wants one; a Mac has none)
        wr(readelf, "#!/bin/sh\n")
        os.chmod(readelf, 0o755)
        tmp = os.path.join(d, "tmp")
        os.makedirs(tmp)
        for crate in ("holt", "rescue"):
            with self.subTest(crate=crate):
                e = {k: v for k, v in os.environ.items() if k not in ("T2_HOST_ROOT", "HOLT_CRATE", "HOLT_INFO")}
                e.update(CARGO=cargo, TMPDIR=tmp, HOLT_CRATE=crate, PATH=os.path.join(d, "bin") + os.pathsep + os.environ["PATH"],
                         HOLT_SRC=os.path.join(WT, "holt") if crate == "holt" else WT,
                         HOLT_OUT=os.path.join(d, crate, "out"), HOLT_LOGS=os.path.join(d, crate, "logs"))
                script = f'"{self.BUILD_HOLT}" linux; echo "build rc=$?"\necho "the line after"\n'
                p = subprocess.run([modern_bash(), "-s"], input=script, capture_output=True, text=True,
                                   env=e, timeout=120)
                self.assertIn("build rc=1", p.stdout, p.stdout + p.stderr)
                self.assertTrue(os.path.exists(seen), p.stdout + p.stderr)   # (the fake cargo ran)
                self.assertEqual(rd(seen), "")
                self.assertIn("the line after", p.stdout, p.stdout + p.stderr)
                os.unlink(seen)


class Ht1BootState(unittest.TestCase):
    """ht1.sh's bootstate_same: the restored boot state no worse than the source's."""

    HT1 = open(os.path.join(WT, "testvm", "holttest1d", "ht1.sh"), encoding="utf-8").read()

    def same(self, source, restored):
        m = re.search(r"^bootstate_same\(\) \{.*?^\}$", self.HT1, re.M | re.S)
        self.assertIsNotNone(m, "ht1.sh defines bootstate_same")
        with tempfile.TemporaryDirectory() as d:
            s, r = os.path.join(d, "s"), os.path.join(d, "r")
            with open(s, "w") as f:
                f.write("".join(x + "\n" for x in source))
            with open(r, "w") as f:
                f.write("".join(x + "\n" for x in restored))
            p = subprocess.run(["bash", "-c", m.group(0) + '\nbootstate_same "$1" "$2"', "x", s, r], capture_output=True, text=True)
            self.assertEqual(p.stderr, "")
            return p.returncode == 0

    def test_as_the_source(self):
        self.assertTrue(self.same(["running"], ["running"]))
        self.assertTrue(self.same(["degraded", "a.service", "b.service"], ["degraded", "a.service"]))
        self.assertTrue(self.same(["openrc", "down x"], ["openrc"]))

    def test_a_unit_failed_on_the_source_only(self):
        # elementary8's own check-for-firmware-updates failed on the source's boot (run t2h-20261209T0427-7ba7)
        self.assertTrue(self.same(["degraded", "io.elementary.settings-daemon.check-for-firmware-updates.service"], ["running"]))

    def test_worse(self):
        self.assertFalse(self.same(["running"], ["degraded", "a.service"]))
        self.assertFalse(self.same(["degraded", "a.service"], ["degraded", "b.service"]))
        self.assertFalse(self.same(["degraded", "a.service"], ["starting"]))
        self.assertFalse(self.same(["degraded", "a.service"], ["maintenance"]))
        self.assertFalse(self.same(["running"], ["starting"]))
        self.assertFalse(self.same(["openrc"], ["openrc", "down x"]))

    def test_the_restored_disks_check_uses_it(self):
        self.assertIn('bootstate_same "$R/logs/source-bootstate.txt" "$R/logs/restored-bootstate.txt"', self.HT1)


class Ht1BootStateS6(unittest.TestCase):
    """ht1.sh's BOOTSTATE under s6, over a stand-in /proc and stub s6-rc, ps and sleep: it waits while the
    boot's s6-rc change runs and then while Artix's network-detection shell_up does, which brings the
    network bundle (mount-net) up by a second s6-rc change after the first has ended
    (t2h-20261212T0744-5429 choubox: "down mount-net" on the restored side only)."""

    HT1 = open(os.path.join(WT, "testvm", "holttest1d", "ht1.sh"), encoding="utf-8").read()
    SHELL_UP = "sh /etc/s6/sv/network-detection/shell_up"

    def run_s6(self, rc_ticks, up_ticks, other=()):
        """BOOTSTATE's output and stderr: an s6-rc process for RC_TICKS sleeps, shell_up for UP_TICKS;
        mount-net down until shell_up ends; OTHER, more lines ps shows all along."""
        for x in ("rc-status", "dinitctl"):
            if shutil.which(x):
                self.skipTest(f"{x} on this machine's PATH")
        text = re.search(r"^BOOTSTATE='(.*?)'$", self.HT1, re.M | re.S)[1]
        with tempfile.TemporaryDirectory() as d:
            d = os.path.realpath(d)
            for x in ("bin", "proc/1", "proc/77", "run"):
                os.makedirs(os.path.join(d, x))
            with open(os.path.join(d, "proc/1/comm"), "w") as f:
                f.write("s6-svscan\n")
            if rc_ticks:
                with open(os.path.join(d, "proc/77/comm"), "w") as f:
                    f.write("s6-rc\n")
            with open(os.path.join(d, "tick"), "w") as f:
                f.write("0\n")
            ps_lines = "".join(f"echo '{x}'; " for x in ("s6-svscan -s -c 1000 /run/service",) + tuple(other))
            stubs = {
                "s6-rc": f't=$(cat {d}/tick); [ "$1 $2" = "-da list" ] || exit 1; echo dbus-log; [ "$t" -ge {up_ticks} ] || echo mount-net',
                "ps": f't=$(cat {d}/tick); {ps_lines}[ "$t" -ge {up_ticks} ] || echo "{self.SHELL_UP}"',
                "sleep": f't=$(($(cat {d}/tick) + 1)); echo $t >{d}/tick; [ $t -lt {rc_ticks} ] || rm -f {d}/proc/77/comm'}
            for n, body in stubs.items():
                p = os.path.join(d, "bin", n)
                with open(p, "w") as f:
                    f.write("#!/bin/sh\n" + body + "\n")
                os.chmod(p, 0o755)
            text = text.replace("/proc/", f"{d}/proc/").replace("/run/systemd/", f"{d}/run/systemd/")
            r = subprocess.run(["sh", "-c", text], capture_output=True, text=True,
                               env={"PATH": f"{d}/bin:/usr/bin:/bin:/usr/sbin:/sbin"})
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.splitlines(), r.stderr

    def test_settled(self):
        self.assertEqual(self.run_s6(0, 0), (["s6", "down dbus-log"], ""))

    def test_waits_for_the_boots_change(self):
        self.assertEqual(self.run_s6(3, 0), (["s6", "down dbus-log"], "bootstate: waited 3 s for s6-rc\n"))

    def test_waits_for_network_detection_after_it(self):
        # the default change over at tick 2, the network bundle's at 5: mount-net is up by then
        self.assertEqual(self.run_s6(2, 5), (["s6", "down dbus-log"], "bootstate: waited 5 s for s6-rc\n"))
        self.assertEqual(self.run_s6(0, 4), (["s6", "down dbus-log"], "bootstate: waited 4 s for s6-rc\n"))

    def test_a_network_that_never_comes_is_still_seen(self):
        # shell_up past the 300 s cap (its own is 60 s): mount-net is read as it is, down
        self.assertEqual(self.run_s6(0, 400), (["s6", "down dbus-log", "down mount-net"], "bootstate: waited 300 s for s6-rc\n"))

    def test_only_the_helper_itself_counts(self):
        # the probe's own shell (ssh's bash -c) names the path in its arguments; so may an editor
        out = self.run_s6(0, 0, other=(f"bash -c if [ -d /run/systemd/system ]; then ... {self.SHELL_UP} ...",
                                       f"vi {self.SHELL_UP}"))
        self.assertEqual(out, (["s6", "down dbus-log"], ""))



class Ht1BootStatePid1(unittest.TestCase):
    """ht1.sh's BOOTSTATE takes systemd's branch when systemd is PID 1, not for /run/systemd/system alone:
    KaOS's dinit makes that directory, with no systemctl there (run kaos1: "as the source's ()").  Over a
    stand-in /proc and /run, and a PATH of stubs and the few tools BOOTSTATE calls."""

    HT1 = open(os.path.join(WT, "testvm", "holttest1d", "ht1.sh"), encoding="utf-8").read()
    TOOLS = ("awk", "cat", "grep", "readlink", "sed", "sort")
    STUBS = {"systemctl": 'case $1 in is-system-running) echo degraded ;; --failed) echo "b.service loaded failed"; echo "a.service loaded failed" ;; esac',
             "timeout": 'shift; exec "$@"',
             "dinitctl": 'echo "[{+}     ] sshd (pid: 314)"; echo "[     X] hwclock"; echo "[{ }     ] late"',
             "rc-status": '[ "$1" != -a ] || { echo "Runlevel: default"; echo " sshd [  started  ]"; echo " ntpd [  stopped  ]"; }',
             "s6-rc": "echo dbus-log", "ps": "exit 0", "sleep": "exit 0",
             "herd": 'printf "Started:\\n + sshd\\nStopped:\\n - x\\n"'}
    SYSTEMD = ["degraded", "a.service", "b.service"]
    DINIT = ["dinit", "down hwclock", "down late"]

    def run_it(self, comm, exe, cmds, rundir=True):
        """BOOTSTATE's output: PID 1's COMM and EXE (None: can't be read), the init tools CMDS there."""
        text = re.search(r"^BOOTSTATE='(.*?)'$", self.HT1, re.M | re.S)[1]
        with tempfile.TemporaryDirectory() as d:
            d = os.path.realpath(d)
            for x in ("bin", "proc/1", "run"):
                os.makedirs(os.path.join(d, x))
            if rundir:
                os.makedirs(os.path.join(d, "run/systemd/system"))
            if comm is not None:
                with open(os.path.join(d, "proc/1/comm"), "w") as f:
                    f.write(comm + "\n")
            if exe is not None:
                os.symlink(exe, os.path.join(d, "proc/1/exe"))
            for n in self.TOOLS:
                os.symlink(shutil.which(n), os.path.join(d, "bin", n))
            for n in ("timeout", "ps", "sleep") + tuple(cmds):
                with open(os.path.join(d, "bin", n), "w") as f:
                    f.write("#!/bin/sh\n" + self.STUBS[n] + "\n")
                os.chmod(os.path.join(d, "bin", n), 0o755)
            text = text.replace("/proc/", f"{d}/proc/").replace("/run/systemd/", f"{d}/run/systemd/")
            r = subprocess.run(["/bin/sh", "-c", text], capture_output=True, text=True, env={"PATH": f"{d}/bin"})
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            return r.stdout.splitlines()

    def test_kaos(self):
        # its systemd-dinit package has no systemctl; one left there would change nothing
        for exe in ("/usr/bin/dinit", "/usr/bin/dinit (deleted)"):
            for cmds in (("dinitctl",), ("dinitctl", "systemctl")):
                with self.subTest(exe=exe, cmds=cmds):
                    self.assertEqual(self.run_it("init", exe, cmds), self.DINIT)
        self.assertEqual(self.run_it("init", None, ("dinitctl",)), self.DINIT)

    def test_systemd(self):
        # by its name, or by its executable under another one; other inits' tools beside it change nothing
        for comm, exe in (("systemd", "/usr/lib/systemd/systemd"), ("systemd", None), ("init", "/usr/lib/systemd/systemd"),
                          ("init", "/usr/lib/systemd/systemd (deleted)"), ("other", "/nix/store/x-systemd-258/lib/systemd/systemd")):
            with self.subTest(comm=comm, exe=exe):
                self.assertEqual(self.run_it(comm, exe, ("systemctl", "dinitctl", "rc-status")), self.SYSTEMD)

    def test_pid_1_that_cannot_be_told(self):
        for comm, exe in ((None, None), ("init", None), ("init", "/usr/sbin/init")):
            with self.subTest(comm=comm, exe=exe):
                self.assertEqual(self.run_it(comm, exe, ("systemctl", "dinitctl")), self.SYSTEMD)
                self.assertEqual(self.run_it(comm, exe, ("dinitctl",)), self.DINIT)

    def test_the_other_inits(self):
        # as before: no /run/systemd/system there, and the branch is the tool's
        for comm, exe, cmd, want in (("init", "/usr/bin/openrc-init", "rc-status", ["openrc", "down ntpd"]),
                                     ("init", "/bin/busybox", "rc-status", ["openrc", "down ntpd"]),
                                     ("dinit", "/usr/bin/dinit", "dinitctl", self.DINIT),
                                     ("s6-svscan", "/usr/bin/s6-svscan", "s6-rc", ["s6", "down dbus-log"]),
                                     ("shepherd", "/gnu/store/x-guile-3.0.9/bin/guile", "herd", ["shepherd", "down x"])):
            with self.subTest(cmd=cmd, exe=exe):
                self.assertEqual(self.run_it(comm, exe, (cmd,), rundir=False), want)
        self.assertEqual(self.run_it("newinit", "/usr/bin/newinit", (), rundir=False), ["unknown init: newinit (/usr/bin/newinit)"])


class Ht1BootState66(unittest.TestCase):
    """ht1.sh's BOOTSTATE under 66 (Obarun: PID 1 66-scandir, docs/design/obarun.md): every
    service `66 status`'s tree lists as enabled, by its own `66 status NAME` Status line,
    waited for while one is changing, then "down NAME" for each neither up nor done.  Over a
    stand-in /proc, a stub 66 (coloured, as 66 colours its words) and the few tools BOOTSTATE
    calls; by every POSIX shell here, and by zsh (root's login shell on Obarun) where it is."""

    HT1 = open(os.path.join(WT, "testvm", "holttest1d", "ht1.sh"), encoding="utf-8").read()
    TOOLS = ("awk", "cat", "grep", "readlink", "rm", "sed", "sort")
    TREE = ("Name        : global\nIn tree: global\n\\\n"
            "|-sshd-log (pid=765, state=Enabled, type=classic, tree=global)\n"
            "|-sshd (pid=767, state=Enabled, type=classic, tree=global)\n"
            "|-old (pid=0, state=Disabled, type=classic, tree=global)\n"
            "`-66-userd (pid=773, state=Enabled, type=classic, tree=global)\n\n"
            "In tree: boot\n\\\n"
            "|-boot@system:mount-proc (pid=done, state=Enabled, type=oneshot, tree=boot)\n"
            "|-boot@system:hwclock (pid=down, state=Enabled, type=oneshot, tree=boot)\n"
            "`-boot@system (pid=done, state=Enabled, type=module, tree=boot)\n")
    # (66's own tree drawing has \033 colours around the names too.)
    STUB66 = """#!/bin/sh
if [ $# -eq 1 ]; then printf '\\033[1m'; cat "$S/tree"; printf '\\033[0m'; exit 0; fi
f="$S/st-$2"
[ -f "$f" ] || exit 1
if [ -f "$f.first" ]; then st=$(cat "$f.first"); rm -f "$f.first"; else st=$(cat "$f"); fi
[ -n "$st" ] || exit 0
printf 'Name        : %s\\nVersion     : 0.9.2.0\\nStatus      : \\033[1;32m%s\\033[0m\\nType        : classic\\n' "$2" "$st"
"""
    UP = {"sshd-log": "enabled, up (pid 765) since 2s by boot", "sshd": "enabled, up (pid 767) since 2s by boot",
          "66-userd": "enabled, up (pid 773) since 2s by boot", "boot@system:mount-proc": "enabled, done since 4s by boot",
          "boot@system:hwclock": "enabled, done since 4s by boot", "boot@system": "enabled, done since 4s by boot",
          "old": "disabled, down"}

    def run_it(self, status, first=None, comm="66-scandir", shell=None, jump=0):
        """BOOTSTATE's (stdout lines, stderr): PID 1 COMM, `66 status NAME`'s Status STATUS[NAME]
        (FIRST[NAME] on the first call), under SHELL (the first of shells() by default), the first
        sleep taking JUMP s more than it was asked."""
        shell = shell or self.shells()[0]
        text = re.search(r"^BOOTSTATE='(.*?)'$", self.HT1, re.M | re.S)[1]
        with tempfile.TemporaryDirectory() as d:
            d = os.path.realpath(d)
            for x in ("bin", "proc/1", "run", "s"):
                os.makedirs(os.path.join(d, x))
            with open(os.path.join(d, "proc/1/comm"), "w") as f:
                f.write(comm + "\n")
            os.symlink("/usr/bin/66-scandir", os.path.join(d, "proc/1/exe"))
            with open(os.path.join(d, "s", "tree"), "w") as f:
                f.write(self.TREE)
            for n, st in status.items():
                with open(os.path.join(d, "s", "st-" + n), "w") as f:
                    f.write(st)
            for n, st in (first or {}).items():
                with open(os.path.join(d, "s", f"st-{n}.first"), "w") as f:
                    f.write(st)
            for n in self.TOOLS:
                os.symlink(shutil.which(n), os.path.join(d, "bin", n))
            # A clock that sleep moves: date +%s says the seconds slept so far.
            with open(os.path.join(d, "s", "clock"), "w") as f:
                f.write("1000\n")
            for n, body in (("66", self.STUB66), ("timeout", 'shift; exec "$@"'), ("date", 'cat "$S/clock"'),
                            ("sleep", f'c=$(cat "$S/clock"); [ $c != 1000 ] || c=$((c + {jump})); echo $((c + $1)) >"$S/clock"')):
                with open(os.path.join(d, "bin", n), "w") as f:
                    f.write(body if body.startswith("#!") else "#!/bin/sh\n" + body + "\n")
                os.chmod(os.path.join(d, "bin", n), 0o755)
            text = text.replace("/proc/", f"{d}/proc/").replace("/run/systemd/", f"{d}/run/systemd/")
            r = subprocess.run([shell, "-c", text], capture_output=True, text=True, timeout=60,
                               env={"PATH": f"{d}/bin", "S": f"{d}/s"})
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.splitlines(), r.stderr

    @staticmethod
    def old_bash(sh):
        """Whether SH is a bash before 4: the Mac's /bin/sh (3.2) brace-expands the { ..., ... }
        of an awk program in "..." within a "$(...)" (BOOTSTATE's `66 status NAME` line), as
        bash 4 and every other shell don't; no guest's shell is one."""
        r = subprocess.run([sh, "-c", 'echo "${BASH_VERSION-}"'], capture_output=True, text=True, timeout=10)
        v = r.stdout.strip().split(".")[0]
        return v.isdigit() and int(v) < 4

    def shells(self):
        return [s for s in (shutil.which("sh"), shutil.which("bash"), shutil.which("dash"), shutil.which("zsh"))
                if s and not self.old_bash(s)]

    def test_settled(self):
        for sh in self.shells():
            with self.subTest(shell=sh):
                self.assertEqual(self.run_it(self.UP, shell=sh), (["66"], ""))

    def test_down_and_failed(self):
        st = {**self.UP, "boot@system:hwclock": "enabled, down (exitcode 1) since 4s by boot", "66-userd": "enabled, failed"}
        for sh in self.shells():
            with self.subTest(shell=sh):
                out, _ = self.run_it(st, shell=sh)
                self.assertEqual(out, ["66", "down 66-userd", "down boot@system:hwclock"])

    def test_waits_while_one_changes(self):
        for word in ("starting", "stopping", "finishing", "restarting"):
            for sh in self.shells():
                with self.subTest(word=word, shell=sh):
                    out, err = self.run_it(self.UP, first={"sshd": f"enabled, {word} since 1s by boot"}, shell=sh)
                    self.assertEqual(out, ["66"])
                    self.assertEqual(err, "bootstate: waited 2 s for 66\n")

    def test_one_with_no_status_is_waited_for_then_down(self):
        # The first sleep takes 282 s of the clock, the last 18 s go by twos: 2 s a look all the way
        # was 150 looks of some 30 processes, 34 s of CPU (2026-12-23).
        st = {**self.UP, "sshd": ""}
        out, err = self.run_it(st, jump=280)
        self.assertEqual(out, ["66", "down sshd"])
        self.assertIn("bootstate: waited 300 s for 66", err)

    def test_not_66(self):
        # Another PID 1 with a 66 command beside it: not this branch.
        out, _ = self.run_it(self.UP, comm="init")
        self.assertNotEqual(out[:1], ["66"])


if __name__ == "__main__":
    unittest.main()
