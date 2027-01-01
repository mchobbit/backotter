"""The old builds that the loops' snapshot identity (SPEC3 2) compares with (script audit issue
18): gate/loop.sh's choice, per tool, of the newest build on the host from before the one under
test; run-all.sh and sparse-rt.sh's arguments with one, both or none; and the row, which names
both builds and has a SKIP, never a PASS, where there was no old one.  The new rustic against
the new restic is compared all the same (fs_roundtrip.py's: test_fs_roundtrip.py).
No host needed: loop.sh runs whole, on a copy whose RAM disk is a directory, with a run-all.sh
that writes down what it was given."""

import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)

from t2lib import gate, report  # noqa: E402
import test_gate as tg  # noqa: E402 - its fakes

T2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(T2)
LOOP = os.path.join(T2, "gate", "loop.sh")
RUN_ALL = os.path.join(TESTVM, "compare", "run-all.sh")
SPARSE = os.path.join(TESTVM, "compare", "sparse-rt.sh")
VERDICT = os.path.join(TESTVM, "compare", "verdict.py")
TOOLS = ("restic", "rustic")
HOSTS_JSON = os.path.join(TESTVM, "hosts.json")

# loop.sh's tools on Linux that this machine may not have, or that need a host.
STUBS = {
    "stat": 'exec python3 -c "import os, sys; print(int(os.stat(sys.argv[1]).st_mtime))" "${@: -1}"',
    "timeout": 'shift; exec "$@"',
    "sudo": '[ "$1" != -n ] || shift; exec "$@"',
    "mountpoint": "exit 0",
    "hostname": "echo cage",
    "rm": 'a=(); for x; do [ "$x" = --one-file-system ] || a+=("$x"); done; exec /bin/rm "${a[@]}"',
    "uname": 'case ${1:-} in -m) echo x86_64 ;; *) echo Linux ;; esac',
    "sha256sum": 'exec python3 -c "import hashlib, sys; print(hashlib.sha256(sys.stdin.buffer.read()).hexdigest() + \'  -\')"',
}
FAKE_RUN_ALL = """#!/usr/bin/env bash
mkdir -p "$4"
env | grep -E '^(OLD_BIN|NO_OLD_)' | sort >"$4/given"
echo '{"rows": []}' >"$4/summary.json"
"""


def setUpModule():
    tg.setUpModule()


def tearDownModule():
    tg.tearDownModule()


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def write(path, text, mode=0o644, t=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    os.chmod(path, mode)
    if t:
        os.utime(path, (t, t))


class Loop(unittest.TestCase):
    """loop.sh on a host whose sets are self.builds()' ones."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="gate-old-")
        self.addCleanup(t.cleanup)
        self.d = os.path.realpath(t.name)
        with open(LOOP, encoding="utf-8") as f:
            text = f.read()
        self.assertGreater(text.count("/mnt/bko-ram"), 5)
        write(f"{self.d}/copy/testvm/test2/gate/loop.sh", text.replace("/mnt/bko-ram", f"{self.d}/ram"), 0o755)
        write(f"{self.d}/copy/testvm/compare/run-all.sh", FAKE_RUN_ALL, 0o755)
        os.mkdir(f"{self.d}/ram")
        for n, body in STUBS.items():
            write(f"{self.d}/stubs/{n}", f"#!/usr/bin/env bash\n{body}\n", 0o755)
        self.work = f"{self.d}/home/backotter-work"

    def builds(self, sets):
        """SETS: {directory: (restic, rustic, day)}, each binary's text, a script that runs unless it
        says broken; None: not there."""
        for name, (restic, rustic, day) in sets.items():
            d = f"{self.work}/{name}/linux"
            for t, v in zip(TOOLS, (restic, rustic)):
                write(f"{d}/{t}-commit", "a" * 40 + ("\nrustic_core " + "b" * 40 if t == "rustic" else "") + "\n")
                if v is not None:
                    want = "version" if t == "restic" else "--version"
                    ok = "exit 1" if "broken" in v else f'[ "$*" = {want} ]'
                    write(f"{d}/{t}-bko", f"#!/bin/sh\n# {v}\n{ok}\n", 0o755, 1_700_000_000 + 86400 * day)

    def loop(self, bin_="bko-bin", *args):
        """What the run-all.sh of `loop.sh linux --bin BIN_` was given, and info.txt's builds; each old
        one as its set's directory."""
        out = f"{self.d}/out"
        with open(f"{self.d}/said", "w+", encoding="utf-8") as f:   # (no pipe: its RAM sampler's sleep would hold one)
            r = subprocess.run(["bash", f"{self.d}/copy/testvm/test2/gate/loop.sh", "linux", "--bin", f"{self.work}/{bin_}",
                                "--out", out, "--prefix", "bkot", *args], stdout=f, stderr=f, timeout=120,
                               env={"PATH": f"{self.d}/stubs:{os.environ['PATH']}", "HOME": f"{self.d}/home"})
            f.seek(0)
            self.assertEqual(r.returncode, 0, f.read())
        with open(f"{out}/log/given", encoding="utf-8") as f:
            given = dict(x.rstrip("\n").split("=", 1) for x in f)
        with open(f"{out}/info.txt", encoding="utf-8") as f:
            info = gate.parse_kv(f.read())
        self.assertEqual(given.pop("OLD_BIN"), f"{out}/old")
        olds = {}
        for t in TOOLS:
            with open(f"{self.work}/{bin_}/linux/{t}-bko", encoding="utf-8") as f:
                self.assertEqual(info[f"new_{t}"], sha(f.read()))
            link = f"{out}/old/linux/{t}-bko"
            if os.path.lexists(link):
                path = os.readlink(link)
                with open(path, encoding="utf-8") as f:
                    self.assertEqual(info[f"old_{t}"], f"{sha(f.read())} {path}")
                olds[t] = path[len(self.work) + 1:].rsplit("/linux/", 1)[0]
            else:
                olds[t] = info[f"old_{t}"]
        return olds, given

    def test_the_installed_set_when_a_round_is_tested(self):
        self.builds({"bko-bin": ("r1", "u1", 1), "roundrel2/bin": ("r2", "u2", 2)})
        self.assertEqual(self.loop("roundrel2/bin"), ({"restic": "bko-bin", "rustic": "bko-bin"}, {}))

    def test_each_tool_its_own_other_build(self):
        """rel18 on Chopin: its restic-bko is the set before's, so its old one is of the set before that."""
        self.builds({"bko-bin": ("r2", "u3", 3), "bko-bin.prev-1": ("r1", "u1", 1), "bko-bin.prev-2": ("r2", "u2", 2)})
        self.assertEqual(self.loop(), ({"restic": "bko-bin.prev-1", "rustic": "bko-bin.prev-2"}, {}))

    def test_a_round_where_no_set_before_is_kept(self):
        """Every host but Chopin; a set that was bko-bin is taken before a newer round."""
        self.builds({"bko-bin": ("r3", "u3", 3), "roundrel3/bin": ("r3", "u3", 3), "roundrel2/bin": ("r2", "u2", 2),
                     "roundrel1/bin": ("r1", "u1", 1)})
        self.assertEqual(self.loop()[0], {"restic": "roundrel2/bin", "rustic": "roundrel2/bin"})
        self.assertEqual(self.loop("roundrel3/bin")[0], {"restic": "roundrel2/bin", "rustic": "roundrel2/bin"})
        self.builds({"bko-bin.prev-1": ("r1", "u1", 1)})
        self.assertEqual(self.loop()[0], {"restic": "bko-bin.prev-1", "rustic": "bko-bin.prev-1"})

    def test_what_is_no_old_build(self):
        """A copy of the one under test, one built after its first copy here, one that doesn't run."""
        self.builds({"bko-bin": ("r2", "u2", 5), "roundrel2/bin": ("r2", "u2", 2), "roundrel3/bin": ("r3", "u3", 3),
                     "roundrel1/bin": ("r1 broken", "u1", 1)})
        olds, given = self.loop()
        self.assertEqual(olds, {"restic": "none: no earlier restic-bko on cage", "rustic": "roundrel1/bin"})
        self.assertEqual(given, {"NO_OLD_RESTIC": "no earlier restic-bko on cage"})

    def test_none_at_all(self):
        self.builds({"bko-bin": ("r1", "u1", 1), "roundrel1/bin": ("r1", None, 1)})
        olds, given = self.loop()
        self.assertEqual(olds, {t: f"none: no earlier {t}-bko on cage" for t in TOOLS})
        self.assertEqual(given, {f"NO_OLD_{t.upper()}": f"no earlier {t}-bko on cage" for t in TOOLS})

    def test_named_by_hand(self):
        self.builds({"bko-bin": ("r2", "u2", 2), "roundrel1/bin": ("r1", "u1", 1), "old": ("r2", "u2", 2)})
        self.assertEqual(self.loop("bko-bin", "--old", f"{self.work}/old"), ({"restic": "old", "rustic": "old"}, {}))
        self.assertEqual(self.loop("bko-bin", "--old", "none"),
                         ({t: "none: --old none" for t in TOOLS}, {f"NO_OLD_{t.upper()}": "--old none" for t in TOOLS}))


class RunAll(unittest.TestCase):
    """run-all.sh --dry-run of the linux and sparse steps on copland."""

    def dry(self, old, **env):
        """(exit, {step: (its command, its judge's arguments)}, stderr)."""
        with tempfile.TemporaryDirectory(prefix="gate-old-") as d:
            os.makedirs(f"{d}/work/vms")
            for t in TOOLS:
                write(f"{d}/bin/linux/{t}-bko", "x\n")
                write(f"{d}/bin/linux/{t}-commit", "a" * 40 + ("\nrustic_core " + "b" * 40 if t == "rustic" else "\nsource digest x") + "\n")
            for t in old:
                write(f"{d}/old/linux/{t}-bko", "y\n")
            r = subprocess.run(["bash", RUN_ALL, "--host", "copland", "--platforms", "linux sparse", "--dry-run", f"{d}/bin", f"{d}/log"],
                               capture_output=True, text=True, timeout=300,
                               env=dict({k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "TMPDIR", "LANG")},
                                        BKO_HOSTS_JSON=HOSTS_JSON, BKO_WORK=f"{d}/work", UNCHECKED_BINARIES="1",
                                        OLD_BIN=f"{d}/old" if old else "none", **env))
            out, step = {}, None
            for line in r.stdout.replace(os.path.realpath(d), "D").replace(d, "D").splitlines():
                m = re.match(r"-- (?:linux|sparse)/\S+: (\S+) \((fsrt|sparse),", line)
                if line.startswith("-- "):
                    step = m.group(1) if m else None
                    out.update({step: ["", ""]} if step else {})
                elif step and line.startswith("    judged: "):
                    out[step][1] = line.split(" LOG ", 1)[1]
                    step = None
                elif step:
                    out[step][0] += line.strip() + " "
            return r.returncode, out, r.stderr

    def split(self, steps):
        fs = {n: c for n, c in steps.items() if "fs_roundtrip.py" in c[0]}
        self.assertTrue(fs and set(steps) - set(fs), steps)
        return fs.values(), [c for n, c in steps.items() if n not in fs]

    def test_both(self):
        rc, steps, err = self.dry(TOOLS)
        self.assertEqual((rc, err), (0, ""))
        fs, sparse = self.split(steps)
        for cmd, judge in fs:
            self.assertIn(" BKO_OLD_RESTIC=D/old/linux/restic-bko ", cmd)
            self.assertRegex(judge, r" --identity$")
        for cmd, _ in sparse:
            self.assertRegex(cmd, r"/sparse-rt\.sh D/bin/linux/restic-bko D/bin/linux/rustic-bko D/old/linux/restic-bko D/old/linux/rustic-bko $")

    def test_one_or_none(self):
        """The new rustic against the new restic is asked of every file system all the same."""
        for old, env in ((("rustic",), {"NO_OLD_RESTIC": "no earlier restic-bko on copland"}), ((), {})):
            rc, steps, err = self.dry(old, **env)
            self.assertEqual((rc, err), (0, ""))
            fs, sparse = self.split(steps)
            for cmd, judge in fs:
                self.assertIn(" BKO_OLD_RESTIC=none ", cmd)
                self.assertRegex(judge, r" --identity$")
            for cmd, _ in sparse:
                self.assertTrue(cmd.rstrip().endswith("/bin/linux/rustic-bko '' " + ("D/old/linux/rustic-bko" if old else "''")), cmd)

    def test_one_missing_without_a_reason_is_refused(self):
        rc, _, err = self.dry(("rustic",))
        self.assertEqual(rc, 2)
        self.assertRegex(err, r"^run-all: refused: no \S+/old/linux/restic-bko: SPEC3 2's identity \(OLD_BIN=none: none\)\n$")


class Rows(unittest.TestCase):
    """run-all.sh's own rows on the old builds (old_rows), beside verdict.py's."""

    WHY = "no earlier restic-bko on copland"

    def rows(self, step, log, no_restic="", no_rustic=""):
        """old_rows' rows of STEP (platform/kind) whose log is LOG, and verdict.py's table with them."""
        with open(RUN_ALL, encoding="utf-8") as f:
            text = f.read()
        fns = re.search(r"^js\(\) .*\n", text, re.M).group(0) + re.search(r"^old_rows\(\) .*?^\}\n", text, re.M | re.S).group(0)
        p, kind = step.split("/")
        with tempfile.TemporaryDirectory(prefix="gate-old-") as d:
            write(f"{d}/log", log)
            r = subprocess.run(["bash", "-uc", f'{fns}\nS_PLAT=("$2") S_NAME=(x) S_KIND=("$3") no_old_restic=$4 no_old_rustic=$5; old_rows 0 "$1"',
                                "-", f"{d}/log", p, kind, no_restic, no_rustic], capture_output=True, text=True, timeout=60)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            write(f"{d}/rows.jsonl", json.dumps({"platform": p, "step": "x", "target": "", "direction": "all", "verdict": "PASS",
                                                 "wall": "1", "checks": [], "log": ""}) + "\n" + r.stdout)
            t = subprocess.run([sys.executable, VERDICT, "summary", d], capture_output=True, text=True, timeout=60)
            with open(f"{d}/summary.json", encoding="utf-8") as f:
                o = gate.loop_outcome(json.load(f), t.returncode, {})
        return [(x["direction"], x["verdict"], x["checks"]) for x in map(json.loads, r.stdout.splitlines())], o

    SAID = {t: f"== snapshot identity, old {t} vs new: every file's content blob IDs (SPEC3 2)\n" for t in TOOLS}

    def test_no_old_build_is_a_skip_that_says_why(self):
        """It is a need of its own, no PASS, and fails nothing."""
        old = ("old-restic", "SKIP", [f"snapshot identity (SPEC3 2) against an old restic-bko: {self.WHY}"])
        rows, o = self.rows("sparse/sparse", self.SAID["rustic"] + "sparse-rt: PASS\n", self.WHY)
        self.assertEqual(rows, [old])
        self.assertEqual((o.verdict, o.needs, o.fails), ("PASS", {"x/all": "PASS", "x/old-restic": "SKIP"}, []))
        self.assertEqual(gate.counts_of(o.needs), {"PASS": 1, "FAIL": 0, "LIMIT": 0})
        rows, _ = self.rows("sparse/sparse", "sparse-rt: PASS\n", self.WHY, "y")
        self.assertEqual([r[:2] for r in rows], [("old-restic", "SKIP"), ("old-rustic", "SKIP")])
        # fs_roundtrip.py compares with an old restic-bko only
        self.assertEqual(self.rows("linux/fsrt", "", self.WHY, "y")[0], [old])
        self.assertEqual(self.rows("linux/fsrt", "", "", "y")[0], [])

    def test_one_that_was_there_must_have_been_compared_with(self):
        self.assertEqual(self.rows("sparse/sparse", "".join(self.SAID.values()) + "sparse-rt: PASS\n")[0], [])
        rows, o = self.rows("sparse/sparse", self.SAID["rustic"] + "sparse-rt: PASS\n")
        self.assertEqual(rows, [("old-restic", "FAIL", ["snapshot identity (SPEC3 2) against the old restic not run"])])
        self.assertEqual((o.verdict, o.needs["x/old-restic"]), ("FAIL", "FAIL"))
        # a step that failed says why itself; the others have no old builds
        self.assertEqual(self.rows("sparse/sparse", "sparse-rt: FAIL: x\n")[0], [])
        self.assertEqual(self.rows("linux/nonroot", "", "x", "y")[0], [])


class SparseArguments(unittest.TestCase):
    """sparse-rt.sh's own reading of its arguments: "" for a tool with no old build."""

    def test_them(self):
        with open(SPARSE, encoding="utf-8") as f:
            text = f.read()
        block = text[text.index("abspath() {"):text.index("here=$(cd ")]
        with tempfile.TemporaryDirectory() as d:
            for n in ("a", "b", "c", "e"):
                write(f"{d}/{n}", "#!/bin/sh\n", 0o755)

            def go(*args):
                r = subprocess.run(["sh", "-uc", 'die() { echo "die: $*"; exit 2; }\n' + block + '\necho "$OLD_RESTIC|$OLD_RUSTIC"', "sparse-rt.sh", *args],
                                   capture_output=True, text=True, cwd=d, timeout=30)
                self.assertEqual(r.stderr, "")
                return r.stdout.strip().replace(os.path.realpath(d), "D").replace(d, "D")
            self.assertEqual(go("a", "b"), "|")
            self.assertEqual(go("a", "b", "c", f"{d}/e"), "D/c|D/e")
            self.assertEqual(go("a", "b", "", "e"), "|D/e")
            self.assertEqual(go("a", "b", "c", ""), "D/c|")
            self.assertEqual(go("a", "b", "", ""), "|")
            self.assertEqual(go("a", "", "", ""), "die: no")
            self.assertEqual(go("a", "b", "", "nosuch"), "die: no nosuch")


class SparseExport(unittest.TestCase):
    """sparse-rt.sh's evict_src on ZFS: a pool that is busy for a moment is exported at a later
    try; one that stays busy, or fails another way, fails the check, its source mounted again."""

    def go(self, busy, word="pool is busy"):
        with open(SPARSE, encoding="utf-8") as f:
            text = f.read()
        block = text[text.index("fail() {"):text.index("# BIN REPO: init REPO.")]
        with tempfile.TemporaryDirectory() as d:
            write(f"{d}/zpool", f"""#!/bin/sh
echo "zpool $1" >>{d}/calls
[ "$1" = export ] || exit 0
[ "$(grep -c export {d}/calls)" -gt {busy} ] || {{ echo "cannot export 'p': {word}" >&2; exit 1; }}
""", 0o755)
            write(f"{d}/zfs", f"#!/bin/sh\necho \"zfs $1\" >>{d}/calls\n", 0o755)
            write(f"{d}/sleep", "#!/bin/sh\n", 0o755)
            r = subprocess.run(["sh", "-uc", "failed='' syncmd=: files='' H=: SRC=/s FS=zfs POOL=p W=/w\n" + block + '\nevict_src; echo "failed=$failed"'],
                               capture_output=True, text=True, cwd=d, timeout=30, env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}"})
            self.assertEqual(r.stderr, "")
            with open(f"{d}/calls", encoding="utf-8") as f:
                return r.stdout, f.read().split("\n")[:-1]

    def test_free(self):
        self.assertEqual(self.go(0), ("failed=\n", ["zpool export", "zpool import"]))

    def test_busy_for_a_moment(self):
        out, calls = self.go(2)
        self.assertEqual(out, "   (the pool was busy: exported at try 3)\nfailed=\n")
        self.assertEqual(calls, ["zpool export"] * 3 + ["zpool import"])

    def test_busy_for_good(self):
        out, calls = self.go(99)
        self.assertIn("pool is busy", out)
        self.assertIn("failed=; ZFS eviction\n", out)
        self.assertEqual(calls, ["zpool export"] * 5 + ["zfs mount"])

    def test_another_failure(self):
        out, calls = self.go(99, "no such pool")
        self.assertIn("failed=; ZFS eviction\n", out)
        self.assertEqual(calls, ["zpool export", "zfs mount"])


class Row(unittest.TestCase):
    """run_loop's row and report line, from what loop.sh left on the host."""

    CELL = "gate:loop:sparse@cinqcent"

    def run_loop(self, old, set_=None, needs=()):
        info = "".join(f"new_{t}={sha('new ' + t)}\nold_{t}={old[t]}\n" for t in TOOLS) + "linux_fs=default\nsparse_fs=default\n"
        rows = [{"step": "sparse-zfs", "direction": n, "verdict": v, "allowed": True, "checks": []} for n, v in (("all", "PASS"), *needs)]

        class IO(tg.FakeIO):
            def fetch(self, host, d, names):
                if "log/summary.json" in names:
                    return {"log/summary.json": json.dumps({"rows": rows}), "info.txt": info}
                return super().fetch(host, d, names)
        io = IO()
        env, _ = tg.env_with(io, [self.CELL])
        entry = gate.run_one(env, self.CELL, lambda a: gate.run_loop(env, "sparse", "cinqcent", a))
        (cmd,) = [c[2] for c in io.calls if c[0] == "start"]
        self.assertNotIn("--old", cmd)       # loop.sh chooses, whatever set is under test
        return io.rows[0], entry

    def test_it_names_both_builds(self):
        old = {t: f"{sha('old ' + t)} /home/m/backotter-work/roundrel17/bin/linux/{t}-bko" for t in TOOLS}
        row, entry = self.run_loop(old)
        self.assertEqual(row["meta"]["loop"], {"set": "bko-bin", "new": {t: sha("new " + t) for t in TOOLS}, "old": old,
                                               "linux_fs": "default", "sparse_fs": "default"})
        self.assertEqual((row["verdict"], row["note"]), ("PASS", None))
        self.assertNotIn("older", " ".join(entry["reasons"]))

    def test_no_old_build_is_said(self):
        old = {"restic": "none: no earlier restic-bko on cinqcent", "rustic": f"{sha('x')} /x/rustic-bko"}
        row, entry = self.run_loop(old, needs=[("old-restic", "SKIP")])
        why = "no older restic-bko on cinqcent: snapshot identity SKIP"
        self.assertEqual((row["verdict"], row["note"], row["needs"]), ("PASS", why, {"sparse-zfs/all": "PASS", "sparse-zfs/old-restic": "SKIP"}))
        self.assertEqual(entry["reasons"][0], why)
        rr = {"word": "GateTest2", "run": "t2g-x", "family": "gate", "cells": [entry], "stops": [], "hosts": ["cinqcent"]}
        (line,) = [x for x in report.render_report(rr, None).splitlines() if self.CELL in x]
        self.assertIn(why, line)
        self.assertRegex(line, r"\bPASS\b")
        both = self.run_loop({t: f"none: no earlier {t}-bko on cinqcent" for t in TOOLS})[0]
        self.assertEqual(both["note"], "no older restic-bko, rustic-bko on cinqcent: snapshot identity SKIP")


if __name__ == "__main__":
    unittest.main()
