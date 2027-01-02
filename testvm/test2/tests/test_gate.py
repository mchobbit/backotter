"""P3's tests (GateTest2, G1): U3.1 layers.json -> inputs on a fixture repo, U3.2 the
parsers on real (scrubbed) output from the hosts, U3.3 the fast/slow order, the rerun
and the stop codes with fake layer runners and a fake host.  No host needed.

Fixtures (tests/fixtures/p3/): fork/NAME.report are testvm/audit/results.py compare's
reports of the hosts' 2026-11-04/05 fork runs (failed tests' output cut to 4 lines);
bincheck/*.out bincheck.sh on Chopin's bko-bin, bko-bin.prev-20261105 and round14;
holt/cargo-test-pass.log and steps-pass.tsv holt-test.sh on Chopin (holt at 6fff54b);
loop/summary-linux.json run-all.sh's summary of a linux run on Chopin (2026-11-01).
The rest are written in those tools' formats."""

import json
import re
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock

# The farm these tests model: the host table as it was on 2026-11-28 (testvm/test2/tests/
# farm/hosts.json), not the live testvm/hosts.json, whose hosts come and go (copland out
# from 2026-11-29); before t2lib reads it.  A BKO_HOSTS_JSON already set wins.
FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

import t2lib  # noqa: E402
from t2lib import canonical, gate, keys  # noqa: E402
from t2lib import hosts as hosts_table  # noqa: E402

FX = os.path.join(HERE, "fixtures", "p3")
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
ENV = ("T2_MAC_ROOT", "T2_HOST_ROOT", "T2_COPY_ROOT", "T2_LEDGER", "T2_WORK", "BKO_GIT", "T2_LOOP_LINUX_FS",
       "T2_LOOP_SPARSE_FS", "IMG_GB")
_saved, _tmp = {}, None
H = {c: c * 64 for c in "abcdef0123456789"}


def setUpModule():
    global _tmp
    _tmp = tempfile.mkdtemp(prefix="t2-test-gate-")
    for k in ENV:
        _saved[k] = os.environ.get(k)
        os.environ.pop(k, None)
    os.environ.update(T2_MAC_ROOT=os.path.join(_tmp, "mac"), T2_HOST_ROOT=os.path.join(_tmp, "host"),
                      T2_COPY_ROOT=os.path.join(_tmp, "copy"), BKO_GIT=os.path.join(_tmp, "git"))


def tearDownModule():
    for k, v in _saved.items():
        if v is None:
            os.environ.pop(k, None)
        else:
            os.environ[k] = v
    shutil.rmtree(_tmp, ignore_errors=True)


def fx(*p):
    with open(os.path.join(FX, *p), encoding="utf-8") as f:
        return f.read()


def read_file(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def fx_json(*p):
    return json.loads(fx(*p))


# Facts the way facts_host.py gives them (the fields keys.py reads).
SUMS = dict({f"{o}/{t}-bko": H["a"] for o in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos")
              for t in ("restic", "rustic")}, **{"haiku/rustic-bko": H["b"]})
SETS = {"bko-bin": {"path": "/home/m/backotter-work/bko-bin", "sums": SUMS, "commits": {}, "digests": {},
                    "build_info": "bko-bin set"}}


# The fork layers' stock baselines (audit-lib.sh's STOCK: restic 0.20.0, rustic_core 0.14.0,
# rustic 0.12.0 since 2026-11-22), as layers.json names them.
# The toolchain gate/holt-test.sh pins (HOLT_RUST_TOOLCHAIN's and HOLT_MSRV_TOOLCHAIN's default,
# the same one now) and its haiku step's, whose rustc the holt layer keys on and needs (layers.json
# host_inputs).
HOLT_TC_RUSTC = "~/.rustup/toolchains/1.95.0-x86_64-unknown-linux-gnu/bin/rustc"
HAIKU_TC_RUSTC = "~/.rustup/toolchains/1.94.1-x86_64-unknown-linux-gnu/bin/rustc"
STOCK_TSV = {n: f"~/backotter-work/bko-audit/stock/{n}-{v}/results.tsv"
             for n, v in (("restic", "0.20.0"), ("rustic_core", "0.14.0"), ("rustic", "0.12.0"))}


def facts(host="chopin", holt_code=None, pkgs=None, stock=True):
    f = {"host": host, "t": "2026-11-08T05:00:00Z",
         "versions": {"kernel": "6.12.115+deb13-amd64", "zfs": "zfs-2.3.9-1", "rustc": "rustc 1.94.1 (e408947bf 2026-03-25)",
                      "go": "go version go1.25.10 linux/amd64",
                      "pkgs": dict({"binutils": "2.44-3", "util-linux": "2.41-5", "fdisk": "2.41-5", "gdisk": "1.0.10-2",
                                    "e2fsprogs": "1.47.2-3", "xfsprogs": "6.13.0-2", "btrfs-progs": "6.14-1",
                                    "dosfstools": "4.2-1.2", "cryptsetup-bin": "2.7.5-2", "f2fs-tools": "1.16.0-1.1",
                                    "jfsutils": "1.1.15-6", "zfsutils-linux": "2.3.9-1", "attr": "1:2.5.2-3",
                                    "acl": "2.3.2-2"}, **(pkgs or {}))},
         "sets": json.loads(json.dumps(SETS)), "holt_bins": {}, "guests": {}, "rescuers": {"images": {}, "bin": {}},
         "plumbing": {}, "host_inputs": {STOCK_TSV["restic"]: "sha256:" + H["c"] if stock else "absent",
                                         STOCK_TSV["rustic_core"]: "sha256:" + H["d"] if stock else "absent",
                                         STOCK_TSV["rustic"]: "sha256:" + H["e"] if stock else "absent",
                                         HOLT_TC_RUSTC: "sha256:" + H["f"], HAIKU_TC_RUSTC: "sha256:" + H["b"],
                                         "~/backotter-work/vms/debian13-zfs/id_ed25519.pub": "sha256:" + H["a"],
                                         "/bkoscratch/tools/arch-root/usr/bin/bcachefs": "absent",
                                         "/usr/sbin/mkfs.bcachefs": "sha256:" + H["a"],
                                         "/usr/bin/gcc": "sha256:" + H["c"]}}
    if holt_code:
        f["holt_bins"] = {holt_code: {"path": f"/bkoscratch/test2/holt-bin/{holt_code}",
                                      "sums": {"linux": H["1"], "freebsd": H["2"], "netbsd": H["3"]}}}
    return f


def baseline():
    with open(os.path.join(REPO, gate.BASELINE_PATH), encoding="utf-8") as f:
        return json.load(f)


def bko_bin_commits():
    """bko-bin's commit files as facts_host.py reads them (2026-11-08): round rel4, and
    Haiku's rustic-bko from rustic 6ccec58."""
    c = {f"{o}/restic-bko": "5253b20ac68a876a8f60b9c90747882710cddef7"
         for o in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos")}
    c.update({f"{o}/rustic-bko": {"commit": "b518f42bcb1eb1488ed9d766b87a5506e94fdd89",
                                  "rustic_core": "487ec7cbfcb00158bec01f1a4b1db08c1127ee7f"}
              for o in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos")})
    c["haiku/rustic-bko"] = {"commit": "6ccec58a83f81d7430b433096ec60ec04d3abc12",
                             "rustic_core": "96596bb14e1cbc3ff3c8fd47e33f1f37deb2ed33"}
    return c


GIT = {"gitrepos": {"restic": "1" * 40, "rustic_core": "2" * 40, "rustic": "3" * 40}}


def repo_source():
    """This checkout as the planner reads it: its files, and rescue/ (gate:rescue's) as its commit
    has it; where there is no git history, whatever rescue/ is there."""
    src = keys.CheckoutSource(REPO)
    return src if any(p.startswith("rescue/") for p in src.files()) else \
        keys.TreeSource(REPO, scope=t2lib.SCOPE + t2lib.COMMIT_SCOPE)


# --- U3.1 ----------------------------------------------------------------------------------

class LayersJson(unittest.TestCase):
    def setUp(self):
        self.layers = gate.load_layers(REPO)

    def test_universe_is_the_layers_and_a_loop_per_default_host(self):
        """Thirteen layers of one cell, and the two per-host loops once per default host (four
        amd64 hosts since 2026-11-14): 21 cells."""
        u = gate.universe(self.layers)
        loops = [f"gate:loop:{n}@{h}" for n in ("linux", "sparse") for h in t2lib.DEFAULT_HOSTS]
        self.assertEqual(len(u), 13 + len(loops), u)
        self.assertEqual(u, ["gate:holt", "gate:rescue", "gate:holt-root", "gate:fork:restic", "gate:fork:rustic_core",
                             "gate:fork:rustic", "gate:fork-root:restic", "gate:fork-root:rustic_core", "gate:fork-race:restic",
                             "gate:bin:abi", "gate:bin:static", "gate:bin:version"]
                         + loops + ["gate:selftest"])

    def test_family_layers(self):
        self.assertEqual(gate.family_layers("stic", self.layers),
                         {"fast": ["fork:restic", "fork:rustic_core", "fork:rustic", "fork-root:restic",
                                   "fork-root:rustic_core", "bin:abi", "bin:static", "bin:version"],
                          "slow": ["loop:linux", "loop:sparse"]})
        self.assertEqual(gate.family_layers("holt", self.layers), {"fast": ["holt"], "slow": []})
        g = gate.family_layers("gate", self.layers)
        self.assertEqual(len(g["fast"]) + len(g["slow"]), 15)
        self.assertEqual(g["slow"], ["loop:linux", "loop:sparse"])

    def test_pins_and_parts_as_the_planner_reads_them(self):
        e = dict(gate.layer_entries(self.layers))
        # F7 (docs/design/img-speed.md, FD6): no fast layer is pinned but the Mac's; the plan
        # places them by what they need (gate.needed_inputs: the forks' stock baselines).
        self.assertEqual({n: x["pin"] for n, x in e.items() if x.get("pin")}, {"selftest": "mac"})
        # h1-raw is on no host; holt needs only the toolchain holt-test.sh pins
        self.assertEqual(gate.needed_inputs(e["holt"]), [HOLT_TC_RUSTC, HAIKU_TC_RUSTC])
        self.assertFalse([x for x in e["holt"]["host_inputs"] if "h1-raw" in str(x)])
        for n in ("restic", "rustic_core", "rustic"):
            self.assertIn(STOCK_TSV[n], gate.needed_inputs(e["fork:" + n]), n)
            self.assertEqual(e["fork:" + n]["reserve"], [6, 12])                 # audit-lib.sh's RESERVE
            self.assertEqual(e["fork:" + n]["host_reserve"], {"small": [6, 10]})  # within a small ceiling
        for n in ("loop:linux", "loop:sparse"):
            self.assertTrue(e[n]["per_host"])
            self.assertEqual(e[n]["part"], "slow")
        self.assertEqual(sorted(n for n, x in e.items() if x["part"] == "fast"),
                         sorted(["holt", "rescue", "holt-root", "fork:restic", "fork:rustic_core", "fork:rustic",
                                 "fork-root:restic", "fork-root:rustic_core", "fork-race:restic", "bin:abi", "bin:static",
                                 "bin:version", "selftest"]))
        # fixed: its RAM directory peaked at 6.27 GiB, and it took up to 3061 s (2026-12-27); any host may run it
        self.assertEqual((e["holt"]["reserve"], e["holt"]["timeout_s"]), ([7, 4], 7200))
        self.assertTrue(all(x <= most for x, most in zip(e["holt"]["reserve"], (9.0, 9.2))))    # a small host's ceiling
        self.assertFalse(e["holt"].get("peak_reserve"))
        self.assertEqual(e["loop:linux"]["reserve"], [14, 4])   # 6 x HOST_JOBS + 2, HOST_JOBS 2
        self.assertEqual(e["loop:sparse"]["reserve"], [20, 4])  # IMG_GB 16 + 4

    def test_every_path_it_names_is_in_the_tree(self):
        """Every repo path or glob of a harness or judge list exists in this checkout."""
        src = repo_source()
        names = src.files()
        for n, e in gate.layer_entries(self.layers):
            for g in ("harness", "judge"):
                for p in e.get(g) or []:
                    if p.startswith("?"):
                        continue
                    p = p[len("tree:"):] if p.startswith("tree:") else p
                    if p.startswith("entry:"):      # (its key is there: test_every_cell_resolves_and_its_row_fits)
                        p = p[len("entry:"):].partition("#")[0]
                    if keys.is_glob(p):
                        self.assertTrue(keys.expand_glob(p, names), f"{n}: {p} matches nothing")
                    else:
                        self.assertIsNotNone(src.sha256(p), f"{n}: no {p}")

    def test_every_cell_resolves_and_its_row_fits(self):
        src = repo_source()
        specs = keys.Specs(src)
        for cell in gate.universe(self.layers):
            r = keys.resolve(cell, src, facts(), specs, dict(GIT, set="bko-bin"))
            self.assertTrue(r.inputs, cell)
            bad = [f"{g}/{n}" for g, d in r.inputs.items() for n, v in d.items() if v == "missing"]
            self.assertEqual(bad, [], f"{cell}: missing inputs {bad}")
            self.assertEqual(r.inputs.get("soft", {}), {}, cell)       # the gate has no soft inputs
            self.assertEqual(r.inputs.get("plumbing", {}), {}, cell)   # nor plumbing
            row = {"inputs": r.inputs, "groups": r.groups, "key": r.key}
            # gate:holt keys every file of holt/** but the corpus (~110 B each), and the corpus
            # (309 files, 2026-11-27, two or so a guest) and the tests' fixtures as one tree: input each,
            # so a dump or a finding added grows no row: its budget is larger (44 KiB since J's merge of
            # top-20 and the 12-14 audit, 2026-12-23: 388 files took 41372 B, the whole row below
            # 50347; each side alone was just under 40 KiB; 50 KiB since load/commands.rs is a file a
            # subject, 2026-12-30: 76 files more, 49622 B).  The scenarios, tests alone (lib.rs), are one
            # tree: input too since 2027-01-01: bko-holt's stage snapshots took the row to 51427 B, and
            # the whole row below to 60448, near the ledger's 64 KiB a line; now 40734 and 49755.
            # gate:selftest's unit tests and fixtures are two tree: inputs, so a test added grows no
            # row (6.9 KiB, 2026-11-19; one input a file took 40 KiB).  Each whole row, at the most
            # fails a row holds, still fits a ledger line.
            budget = 50 * 1024 if cell == "gate:holt" else 24 * 1024
            self.assertLess(len(canonical(row)), budget, f"{cell}: its inputs alone take {len(canonical(row))} B")
            if cell in ("gate:selftest", "gate:holt"):
                o = gate.Outcome({n: "FAIL" for n in gate.layer_entry(self.layers, "holt")["needs"]}
                                 if cell == "gate:holt" else
                                 {"t2-self-test": "FAIL", "drive-self-test": "FAIL"}, ["x" * 300] * 30)

                class E:
                    run, word, family, set_name = "t2g-20261108T0500-4f2a", "GateTest2All", "gate", "bko-bin"
                full = gate.make_row(E, cell, 2, o, {"inputs": r.inputs, "key": r.key, "spec": None},
                                     "2026-11-08T05:00:00Z", "rerun", ["y" * 300] * 30, r.key, "mac-x" * 10)
                full.update(groups=r.groups, key=r.key, host="mac", commit="0" * 40, committed=True,
                            dirty={}, copy="6fff54b")
                self.assertLess(len(canonical(full)), 60000)

    def test_holt_keys_its_corpus_as_one_tree_input(self):
        """gate:holt: holt/tests/corpus/** is one tree: input (a dump added moves the key, not
        the row's size); holt's own source is still keyed a file each."""
        src = keys.TreeSource(REPO)
        r = keys.resolve("gate:holt", src, facts(), keys.Specs(src), dict(GIT, set="bko-bin"))
        h = r.inputs["harness"]
        self.assertTrue(h.get("tree:holt/tests/corpus/**", "").startswith("dir:"), h.get("tree:holt/tests/corpus/**"))
        self.assertEqual([p for p in h if p.startswith("holt/tests/corpus/")], [])
        # the tests' fixtures too (og2's: one or more a finding), which took the row over its budget
        fixtures = "tree:holt/tests/fixtures/**"
        self.assertTrue(h.get(fixtures, "").startswith("dir:"), h.get(fixtures))
        self.assertEqual([p for p in h if p.startswith("holt/tests/fixtures/")], [])
        # and the scenarios, which only the tests are built with
        scenarios = "tree:holt/src/scenarios/**"
        self.assertTrue(h.get(scenarios, "").startswith("dir:"), h.get(scenarios))
        self.assertEqual([p for p in h if p.startswith("holt/src/scenarios/")], [])
        with open(os.path.join(REPO, "holt/src/lib.rs"), encoding="utf-8") as f:
            self.assertIn("#[cfg(test)]\nmod scenarios;", f.read())
        self.assertIn("holt/src/scenarios.rs", h)
        self.assertIn("holt/tests/common/skip.rs", h)
        self.assertIn("holt/src/boot.rs", h)
        self.assertIn("holt/Cargo.toml", h)
        self.assertIn("testvm/test2/gate/holt-test.sh", h)

    def test_the_judge_keys_every_layer(self):
        """gate_judge.py holds every layer's verdict rules: a change to it makes them all due."""
        src = repo_source()
        specs = keys.Specs(src)
        for cell in gate.universe(self.layers):
            r = keys.resolve(cell, src, facts(), specs, dict(GIT, set="bko-bin"))
            self.assertIn("testvm/test2/t2lib/gate_judge.py", r.inputs.get("judge", {}), cell)
            self.assertNotIn("testvm/test2/t2lib/gate.py", r.inputs.get("judge", {}), cell)
        st = keys.resolve("gate:selftest", src, {"host": "mac"}, specs, {"set": "bko-bin"})
        h = st.inputs["harness"]
        # leakscan's input is keyed: every fixture, in one tree: input, and so are the unit tests
        for tree in ("tree:testvm/test2/tests/fixtures/**", "tree:testvm/test2/tests/*.py"):
            self.assertTrue(h.get(tree, "").startswith("dir:"), tree)
        self.assertEqual([n for n in h if n.startswith("testvm/test2/tests/")], [])   # in no other input
        # the self-test runs BackShot2's unit tests too (t2 UNIT_DIRS): their code, cases and
        # tests, one tree: input
        self.assertTrue(h.get("tree:testvm/backshot2/**", "").startswith("dir:"))
        self.assertEqual([n for n in h if n.startswith("testvm/backshot2/")], [])
        # and, since 2026-12-22, those of the stick stacks' harness, vm-store, RescueGrind1, the
        # OtterGrind tools and judge.py; stick/, whose scripts the tests run, read and lint, is one too
        for tree in ("testvm/realworld/**", "testvm/store/**", "testvm/rescuegrind/**", "testvm/ottergrind/**",
                     "testvm/holttest1d/**", "stick/**"):
            self.assertTrue(h.get("tree:" + tree, "").startswith("dir:"), tree)
        self.assertIn("testvm/test2/stic/check-manifests.py", h)         # ?testvm/test2/*/*.py's other hits
        self.assertIn("testvm/test2/t2lib/plan.py", h)


class LayerInputs(unittest.TestCase):
    """U3.1: the inputs of each layer on a fixture repo (only the files layers.json names)."""

    @classmethod
    def setUpClass(cls):
        cls.root = tempfile.mkdtemp(prefix="t2-gate-repo-", dir=_tmp)
        layers = gate.load_layers(REPO)
        files = {gate.LAYERS_PATH: json.dumps(layers)}
        for n, e in gate.layer_entries(layers):
            for g in ("harness", "judge"):
                for p in e.get(g) or []:
                    if not keys.is_glob(p):
                        files[p] = f"{p}\n"
        files.update({"holt/Cargo.toml": '[package]\nname = "bko-holt"\nversion = "0.2.4"\n',
                      "holt/src/main.rs": "fn main() {}\n", "holt/tests/cli.rs": "",
                      "holt/tests/corpus/debian13/src.json": "{}\n",
                      "holt/tests/fixtures/og2/json/0011.bin": "x", "holt/README.md": "x\n",
                      "testvm/test2/t2lib/x.py": "", "testvm/stictest1/drive.py": "", "testvm/holttest1d/ht1.sh": "",
                      "testvm/test2/classes.json": "{}", "testvm/test2/estimates.tsv": "", "testvm/test2/tests/test_x.py": "",
                      "testvm/stictest1/debian12/check.sh": ""})
        for p, t in files.items():
            os.makedirs(os.path.dirname(os.path.join(cls.root, p)), exist_ok=True)
            with open(os.path.join(cls.root, p), "w") as f:
                f.write(t)
        cls.src = keys.TreeSource(cls.root)

    def res(self, cell, f=None, **opts):
        return keys.resolve(cell, self.src, f or facts(), keys.Specs(self.src), dict(GIT, set="bko-bin", **opts))

    def test_an_og2_fixture_added_changed_or_gone_moves_gate_holts_key_not_its_size(self):
        d = os.path.join(self.root, "holt/tests/fixtures/og2/json")
        fx = os.path.join(d, "00aa.bin")

        def res():
            r = keys.resolve("gate:holt", keys.TreeSource(self.root), facts(), keys.Specs(self.src), dict(GIT, set="bko-bin"))
            return r.key, len(canonical(r.inputs))
        first = res()
        self.addCleanup(lambda: os.path.exists(fx) and os.remove(fx))
        got = []
        for text in ("one", "two"):
            with open(fx, "w") as f:
                f.write(text)
            got.append(res())
        self.assertEqual(len({first[0], got[0][0], got[1][0]}), 3)        # added, then changed: a new key each time
        self.assertEqual({x[1] for x in got}, {first[1]})
        os.remove(fx)
        self.assertEqual(res(), first)

    def test_bin_abi(self):
        r = self.res("gate:bin:abi")
        b = r.inputs["bin"]
        self.assertEqual(b["freebsd/restic-bko"], "sha256:" + H["a"])
        self.assertEqual(b["freebsd/rustic-bko"], "sha256:" + H["a"])
        self.assertEqual(b["freebsd/bko-holt"], "absent")               # holt-bin/CODE not built
        self.assertNotIn("linux/restic-bko", b)
        self.assertEqual(r.inputs["judge"]["testvm/test2/gate/freebsd-14.5.abi"],
                         "sha256:" + keys.sha256_hex("testvm/test2/gate/freebsd-14.5.abi\n"))
        self.assertEqual(r.inputs["host"], {"pkg:binutils": "ver:2.44-3"})
        code = keys.holt_code(self.src)
        built = self.res("gate:bin:abi", facts(holt_code=code))
        self.assertEqual(built.inputs["bin"]["freebsd/bko-holt"], "sha256:" + H["2"])
        self.assertNotEqual(built.key, r.key)                            # R14: building bko-holt makes it due

    def test_bin_version_covers_every_os_and_bko_holt(self):
        r = self.res("gate:bin:version")
        b = r.inputs["bin"]
        for o in ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos"):
            self.assertIn(f"{o}/restic-bko", b)
            self.assertIn(f"{o}/rustic-bko", b)
        self.assertEqual(b["haiku/rustic-bko"], "sha256:" + H["b"])
        self.assertNotIn("haiku/restic-bko", b)
        self.assertEqual(b["linux/bko-holt"], "absent")
        self.assertIn("holt/Cargo.toml", r.inputs["harness"])          # a version bump makes it due (T2.2)
        self.assertIn("testvm/test2/gate/baseline.json", r.inputs["judge"])

    def test_bin_static(self):
        r = self.res("gate:bin:static")
        self.assertEqual(sorted(n for n in r.inputs["bin"] if not n.endswith("#digest")),
                         ["linux-arm64/bko-rescue", "linux/bko-rescue", "linux/restic-bko", "linux/rustic-bko"])
        self.assertEqual(r.inputs["bin"]["linux/bko-rescue"], "absent")   # (no rescue-bin: RT9, optional until RT13)

    def test_stock_paths_follow_audit_lib(self):
        """Each fork layer's stock baseline is audit-lib.sh's STOCK version (a new STOCK needs its
        paths here too: until F7 they named 0.19.1, 0.13.0 and 0.11.4, a path absent everywhere
        while fork-tests.sh read 0.20.0's), and needed: fork-tests.sh exits 2 without it."""
        text = read_file(os.path.join(REPO, "testvm", "audit", "audit-lib.sh"))
        stock = re.search(r'^STOCK="([^"]*)"', text, re.M).group(1)
        e = dict(gate.layer_entries(gate.load_layers(REPO)))
        for line in stock.splitlines():
            n, v, _ = line.split()
            want = f"~/backotter-work/bko-audit/stock/{n}-{v}/results.tsv"
            self.assertEqual([x for x in gate.needed_inputs(e["fork:" + n]) if "/stock/" in x], [want], n)
            self.assertEqual(STOCK_TSV[n], want)

    def test_holt_needs_the_toolchains_holt_test_pins(self):
        # layers.json's toolchain inputs are holt-test.sh's own defaults: a pin bumped in one
        # place only would key (and place) the cell on a compiler it doesn't use
        e = json.load(open(os.path.join(REPO, "testvm/test2/gate/layers.json"), encoding="utf-8"))["layers"]["holt"]
        with open(os.path.join(REPO, "testvm/test2/gate/holt-test.sh"), encoding="utf-8") as f:
            sh = f.read()
        tc = re.search(r"^tc=\$\{HOLT_RUST_TOOLCHAIN:-([^}]+)\}$", sh, re.M).group(1)
        msrv = re.search(r"^msrv_tc=\$\{HOLT_MSRV_TOOLCHAIN:-([^}]+)\}$", sh, re.M).group(1)
        haiku = re.search(r"^haiku_tc=\$\{HOLT_HAIKU_TOOLCHAIN:-([^}]+)\}$", sh, re.M).group(1)
        want = [f"~/.rustup/toolchains/{t}-x86_64-unknown-linux-gnu/bin/rustc" for t in dict.fromkeys((tc, msrv, haiku))]
        self.assertEqual(want, [HOLT_TC_RUSTC, HAIKU_TC_RUSTC])      # (one more once the pin is newer)
        self.assertEqual(gate.needed_inputs(e), want)
        self.assertNotIn("rustc", e["host"])
        self.assertEqual(gate.lacking(e, {"host_inputs": {HOLT_TC_RUSTC: "absent"}}), [HOLT_TC_RUSTC])

    def test_needed_inputs_and_what_a_host_lacks(self):
        e = {"host_inputs": ["/plain", {"path": "/judge", "group": "judge"}, {"path": "/need", "need": True}]}
        self.assertEqual(gate.needed_inputs(e), ["/need"])
        self.assertEqual(gate.lacking(e, {"host_inputs": {"/need": "absent", "/plain": "absent"}}), ["/need"])
        self.assertEqual(gate.lacking(e, {"host_inputs": {"/need": "sha256:" + H["c"]}}), [])
        self.assertEqual(gate.lacking(e, {"host_inputs": {}}), [])        # not measured: its key says so
        self.assertEqual(gate.lacking(e, {}), [])                          # old facts
        self.assertEqual(gate.lacking({}, {"host_inputs": {"/need": "absent"}}), [])

    def test_fast_place_spreads_the_forks_and_puts_the_shared_host_last(self):
        every = ["chopin", "cinqcent", "copland", "cage"]
        cells = {"gate:fork:restic": every, "gate:fork:rustic_core": every, "gate:fork:rustic": every,
                 "gate:holt": every, "gate:fork-root:restic": every, "gate:bin:abi": ["chopin"]}
        got = gate.fast_place(list(cells), cells, {"chopin"})
        self.assertEqual(got["gate:holt"], "cinqcent")              # a big host, not the shared one
        self.assertEqual(len({got[f"gate:fork:{n}"] for n in ("restic", "rustic_core", "rustic")}), 3)
        self.assertNotIn("chopin", {got[c] for c in cells if c != "gate:bin:abi"})
        self.assertEqual(got["gate:bin:abi"], "chopin")             # its one host, shared or not
        self.assertEqual(got["gate:fork-root:restic"], "cinqcent")  # runs alone: not spread
        self.assertEqual(gate.fast_place(["gate:holt"], {"gate:holt": []}, set()), {})
        self.assertIn("chopin", gate.shared_hosts())                # the fleet role

    def test_holt_keys_its_tree_and_the_raw_dumps(self):
        a = self.res("gate:holt")
        self.assertIn("holt/src/main.rs", a.inputs["harness"])
        self.assertTrue(a.inputs["harness"]["tree:holt/tests/corpus/**"].startswith("dir:"))   # the corpus, as one
        self.assertNotIn("holt/tests/corpus/debian13/src.json", a.inputs["harness"])
        self.assertIn("testvm/test2/gate/holt-test.sh", a.inputs["harness"])
        # keyed on the toolchain holt-test.sh pins, not the host's rustup default (which
        # no longer decides anything: a host whose default changes doesn't re-key the cell)
        self.assertNotIn("rustc", a.inputs["host"])
        self.assertEqual(a.inputs["host"][f"host:{HOLT_TC_RUSTC}"], "sha256:" + H["f"])
        f = facts()
        f["versions"]["rustc"] = "rustc 1.85.1 (4eb161250 2025-03-15)"           # cinqcent's default
        self.assertEqual(self.res("gate:holt", f).key, a.key)
        f = facts()
        f["host_inputs"][HOLT_TC_RUSTC] = "sha256:" + H["c"]                     # a reinstalled 1.95.0
        self.assertNotEqual(self.res("gate:holt", f).key, a.key)
        for p in ("util-linux", "fdisk", "gdisk", "e2fsprogs", "xfsprogs", "btrfs-progs", "dosfstools", "cryptsetup-bin"):
            self.assertIn("pkg:" + p, a.inputs["host"])                  # R23
        self.assertNotIn("host:/bkoscratch/test2/h1-raw", a.inputs["host"])   # F7: on no host
        self.assertNotIn("bin", a.inputs)
        c = self.res("gate:holt", facts(pkgs={"gdisk": "1.0.10-3"}))
        self.assertNotEqual(a.key, c.key)
        self.assertIsNone(a.pin)

    def test_fork_layers_key_the_commits_tested(self):
        r = self.res("gate:fork:restic")
        self.assertEqual(r.inputs["harness"]["git:restic"], "git:" + "1" * 40)
        self.assertIn("testvm/audit/fork-tests.sh", r.inputs["harness"])
        self.assertIn("testvm/audit/audit-lib.sh", r.inputs["harness"])
        self.assertEqual(r.inputs["judge"]["host:" + STOCK_TSV["restic"]], "sha256:" + H["c"])
        self.assertEqual(r.inputs["host"], {"go": "ver:go version go1.25.10 linux/amd64"})
        u = self.res("gate:fork:rustic")
        self.assertEqual(u.inputs["harness"]["git:rustic"], "git:" + "3" * 40)
        self.assertEqual(u.inputs["harness"]["git:rustic_core"], "git:" + "2" * 40)   # rustic is built against it
        self.assertIn("stick/prep-rustic-src.sh", u.inputs["harness"])
        moved = keys.resolve("gate:fork:rustic", self.src, facts(), keys.Specs(self.src),
                             {"set": "bko-bin", "gitrepos": dict(GIT["gitrepos"], rustic_core="4" * 40)})
        self.assertNotEqual(moved.key, u.key)
        rc = self.res("gate:fork:rustic_core")
        self.assertNotIn("git:rustic", rc.inputs["harness"])

    def test_the_spec_checker_passes_it(self):
        """P4's check-manifests.py --spec over layers.json (R5 (c)): t2 self-test runs it."""
        chk = os.path.join(REPO, "testvm", "test2", "stic", "check-manifests.py")
        if not os.path.exists(chk):
            self.skipTest("no check-manifests.py (P4)")
        import subprocess
        r = subprocess.run([sys.executable, "-B", chk, "--spec", gate.LAYERS_PATH], cwd=REPO, capture_output=True,
                           text=True)
        self.assertEqual(r.returncode, 0, "\n".join(l for l in (r.stdout + r.stderr).splitlines() if "ERROR" in l)[:3000])

    def test_fork_root(self):
        r = self.res("gate:fork-root:restic")
        self.assertIn("testvm/test2/gate/restic-root-tests.txt", r.inputs["harness"])
        self.assertIn("testvm/test2/gate/fork-root.sh", r.inputs["harness"])
        self.assertEqual(r.inputs["harness"]["git:restic"], "git:" + "1" * 40)
        self.assertIn("kernel", r.inputs["host"])

    def test_loop_layers_are_per_host(self):
        a = self.res("gate:loop:linux@chopin", facts("chopin"))
        b = self.res("gate:loop:linux@cinqcent", facts("cinqcent"))
        self.assertNotEqual(a.key, b.key)                                # the cell name is in the key
        self.assertIn("testvm/compare/expected-coverage.json", a.inputs["judge"])
        self.assertIn("testvm/compare/verdict.py", a.inputs["judge"])
        self.assertIn("testvm/compare/compare.py", a.inputs["harness"])  # fs_roundtrip.py imports it (R5)
        self.assertEqual(a.inputs["host"]["kernel"], "ver:6.12.115+deb13-amd64")
        k = self.res("gate:loop:linux@chopin", facts("chopin", pkgs={"xfsprogs": "6.14.0-1"}))
        self.assertNotEqual(a.key, k.key)
        s = self.res("gate:loop:sparse@chopin", facts("chopin"))
        self.assertIn("testvm/compare/sparse-rt.sh", s.inputs["harness"])
        self.assertIn("testvm/compare/run-all.sh", s.inputs["harness"])     # run-all.sh as the spec checker reads it
        self.assertNotIn("pkg:f2fs-tools", s.inputs["host"])

    def test_selftest_keys_the_test2_code_and_specs(self):
        r = self.res("gate:selftest", {"host": "mac"})
        self.assertIn("testvm/test2/t2lib/x.py", r.inputs["harness"])
        self.assertIn("testvm/test2/gate/layers.json", r.inputs["harness"])
        # drive.py with stictest1's others, and holt/** (its corpus too), as one tree: input each
        for tree in ("tree:testvm/stictest1/**", "tree:holt/**"):
            self.assertTrue(r.inputs["harness"].get(tree, "").startswith("dir:"), tree)
        self.assertEqual([n for n in r.inputs["harness"] if n.startswith(("holt/", "testvm/stictest1/"))], [])
        self.assertEqual(list(r.inputs["host"]), ["controller"])        # (no farm host's facts)


# --- U3.2 ----------------------------------------------------------------------------------

class Parsers(unittest.TestCase):
    def test_cargo_pass_log_from_chopin(self):
        c = gate.parse_cargo(fx("holt", "cargo-test-pass.log"))
        self.assertEqual((c["results"], c["passed"], c["failed"], c["ignored"]), (8, 247, 0, 2))   # 249 #[test]
        self.assertEqual(c["failed_tests"], [])

    def test_cargo_failure_and_compile_error(self):
        c = gate.parse_cargo(fx("holt", "cargo-test-fail.log"))
        self.assertEqual((c["passed"], c["failed"]), (223, 1))
        self.assertEqual(c["failed_tests"], ["load::commands::tests::sfdisk_script_for_gpt"])
        e = gate.parse_cargo(fx("holt", "cargo-test-compile.log"))
        self.assertEqual(e["results"], 0)
        self.assertEqual(e["errors"][0], "cannot find value `stage` in this scope")

    def holt(self, steps, cargo="cargo-test-pass.log", diff=None, corpus=None, raw=None):
        logs = {"cargo-test.log": fx("holt", cargo)}
        if corpus:
            logs["redact-corpus.log"] = fx("holt", corpus)
        return gate.holt_outcome(gate.parse_steps(fx("holt", steps)), logs,
                                 fx_json("holt", diff) if diff else None, fx("holt", raw) if raw else None,
                                 {"ram_peak_kib": "812345"})

    def test_holt_without_h1_fails(self):
        """holt at 6fff54b had no golden test or corpus (golden and redact-corpus skip): with H1
        in the tree that is a broken copy, a FAIL, never a PASS on cargo test alone."""
        o = self.holt("steps-pass.tsv")
        self.assertEqual(o.needs, {"msrv": "FAIL", "haiku": "FAIL", "cargo-test": "PASS", "golden-plans": "FAIL", "invariants": "FAIL",
                                   "redact-dumps": "FAIL", "skips": "PASS", "pinned": "PASS"})
        self.assertEqual(o.verdict, "FAIL")
        self.assertIn("msrv: didn't run", o.fails)            # a steps.tsv from before the msrv step
        self.assertIn("haiku: didn't run", o.fails)
        self.assertTrue(any(f.startswith("golden-plans: skipped") for f in o.fails), o.fails)
        self.assertTrue(any(f.startswith("redact-corpus: skipped") for f in o.fails), o.fails)
        self.assertEqual(o.extra["cargo"]["passed"], 247)
        self.assertEqual(o.ram_peak_kib, 812345)

    def test_holt_full_pass_and_diff(self):
        o = self.holt("steps-full.tsv", diff="diff-clean.json", corpus="redact-corpus-pass.log", raw="redact-raw-pass.tsv")
        self.assertEqual(o.needs, {"msrv": "PASS", "haiku": "PASS", "cargo-test": "PASS", "golden-plans": "PASS", "invariants": "PASS",
                                   "redact-dumps": "PASS", "skips": "PASS", "pinned": "PASS"})
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.extra["plan_diff"], {})
        self.assertEqual(o.extra["redact"], "raw 3 ok; corpus 3 ok")
        d = self.holt("steps-full.tsv", diff="diff-differ.json", corpus="redact-corpus-pass.log", raw="redact-raw-pass.tsv")
        self.assertEqual(d.needs["golden-plans"], "DIFF")
        self.assertEqual(d.verdict, "PASS")                              # R23: a DIFF doesn't fail the gate
        self.assertEqual(sorted(d.extra["plan_diff"]), ["fedora44", "rocky10-raid5"])
        self.assertTrue(d.note.startswith("plan diff not yet accepted: fedora44, rocky10-raid5; "), d.note)
        self.assertEqual(d.extra["invariants_skipped"], {"debian13": 1})   # counts; messages stay on the host

    def test_holt_on_the_h1_corpus_from_chopin(self):
        """holt-test.sh on Chopin over WT's holt with H1's corpus (2026-11-08): 249 passed
        (golden_ filtered out of cargo-test), the golden plans and 45 redacted dumps clean."""
        # That run had no msrv step yet (2026-12-09), nor haiku's: its row as holt-test.sh writes it now.
        steps = gate.parse_steps("msrv\t0\t21\t\nhaiku\t0\t21\t\n" + fx("holt", "corpus", "steps.tsv"))
        logs = {n: fx("holt", "corpus", n) for n in ("cargo-test.log", "golden.log", "redact-corpus.log")}
        o = gate.holt_outcome(steps, logs, fx_json("holt", "corpus", "diff.json"), None,
                              gate.parse_kv(fx("holt", "corpus", "info.txt")))
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.needs, {"msrv": "PASS", "haiku": "PASS", "cargo-test": "PASS", "golden-plans": "PASS", "invariants": "PASS",
                                   "redact-dumps": "PASS", "skips": "PASS", "pinned": "PASS"})
        self.assertEqual(o.extra["cargo"]["passed"], 249)
        self.assertEqual(o.extra["corpus"], 45)
        self.assertEqual(o.extra["redact"], "corpus 45 ok")
        self.assertEqual(o.extra["plan_diff"], {})
        self.assertTrue(all(isinstance(n, int) for n in o.extra["invariants_skipped"].values()))

    def test_holt_failures(self):
        o = self.holt("steps-full.tsv", diff="diff-invariants.json", corpus="redact-corpus-pass.log")
        self.assertEqual(o.needs["invariants"], "FAIL")
        self.assertEqual(o.verdict, "FAIL")
        self.assertTrue(any("omnios58-mirror: / mounted" in f for f in o.fails), o.fails)
        f = self.holt("steps-full.tsv", cargo="cargo-test-fail.log", diff="diff-clean.json",
                      corpus="redact-corpus-fail.log", raw="redact-raw-fail.tsv")
        self.assertEqual((f.needs["cargo-test"], f.needs["redact-dumps"]), ("FAIL", "FAIL"))
        self.assertIn("cargo-test: 1 failed: load::commands::tests::sfdisk_script_for_gpt", f.fails)
        joined = " ".join(f.fails)
        self.assertIn("redact-raw: exit 0, 1 ok: FAIL debian13", joined)   # only the guest's name leaves the host
        self.assertIn("FAIL debian13", joined)
        steps = gate.parse_steps("cargo-test\t0\t9\t\ngolden-plans\t101\t3\t\n")
        g = gate.holt_outcome(steps, {"cargo-test.log": fx("holt", "cargo-test-pass.log")}, None)
        self.assertEqual(g.needs["golden-plans"], "FAIL")

    def test_holt_msrv_fails_the_layer(self):
        """msrv FAILs when holt no longer builds on its declared rust-version: the layer
        fails though every other step passed, and the FAIL line names the rust-version,
        the MSRV toolchain's rustc and the compiler's first error."""
        steps = "msrv\t101\t19\t\n" + "".join(fx("holt", "steps-full.tsv").splitlines(True)[1:])
        logs = {"cargo-test.log": fx("holt", "cargo-test-pass.log"), "msrv.log": fx("holt", "msrv-fail.log"),
                "redact-corpus.log": fx("holt", "redact-corpus-pass.log")}
        info = {"toolchain": "1.94.1", "msrv_toolchain": "1.85.1", "rust_version": "1.85",
                "msrv_rustc": "rustc 1.85.1 (4eb161250 2025-03-15)", "ram_peak_kib": "812345"}
        o = gate.holt_outcome(gate.parse_steps(steps), logs, fx_json("holt", "diff-clean.json"),
                              fx("holt", "redact-raw-pass.tsv"), info)
        self.assertEqual(o.needs, {"msrv": "FAIL", "haiku": "PASS", "cargo-test": "PASS", "golden-plans": "PASS", "invariants": "PASS",
                                   "redact-dumps": "PASS", "skips": "PASS", "pinned": "PASS"})
        self.assertEqual(o.verdict, "FAIL")
        self.assertEqual(o.fails, ["msrv: holt no longer builds on its rust-version 1.85 (rustc 1.85.1 (4eb161250 "
                                   "2025-03-15)): `let` expressions in this position are unstable"])
        self.assertEqual(o.extra["toolchains"], {"toolchain": "1.94.1", "msrv_toolchain": "1.85.1", "rust_version": "1.85"})
        # No log fetched: the exit says it.
        n = gate.holt_outcome(gate.parse_steps(steps), {"cargo-test.log": fx("holt", "cargo-test-pass.log")},
                              fx_json("holt", "diff-clean.json"))
        self.assertEqual(n.needs["msrv"], "FAIL")
        self.assertIn("msrv: holt no longer builds on its rust-version ? (the MSRV toolchain): exit 101", n.fails)
        s = gate.holt_outcome(gate.parse_steps("msrv\tskip\t0\tno toolchain\n"), {}, None)
        self.assertEqual(s.needs["msrv"], "FAIL")              # never a SKIP: the toolchain is pinned
        self.assertIn("msrv: skipped: no toolchain", s.fails)

    def test_holt_that_haikus_rust_cannot_build_fails_the_layer(self):
        """Nothing else would say so before the build in Haiku's guest."""
        steps = fx("holt", "steps-full.tsv").replace("haiku\t0", "haiku\t101")
        logs = {"cargo-test.log": fx("holt", "cargo-test-pass.log"), "redact-corpus.log": fx("holt", "redact-corpus-pass.log"),
                "haiku.log": "error[E0658]: use of unstable library feature `x`\n --> src/lib.rs:3:8\n"}
        o = gate.holt_outcome(gate.parse_steps(steps), logs, fx_json("holt", "diff-clean.json"), fx("holt", "redact-raw-pass.tsv"),
                              {"haiku_rustc": "rustc 1.94.1 (e408947bf 2026-03-25)"})
        self.assertEqual((o.verdict, {n for n, v in o.needs.items() if v != "PASS"}), ("FAIL", {"haiku"}))
        self.assertEqual(o.fails, ["haiku: holt no longer builds with Haiku's own Rust (rustc 1.94.1 (e408947bf 2026-03-25)): "
                                   "use of unstable library feature `x`"])

    def test_the_haiku_steps_go_with_build_holts_switch(self):
        """Both are for as long as Haiku's packaged Rust is older than our rust-version."""
        build = read_file(os.path.join(REPO, "testvm", "holttest1d", "build-holt.sh"))
        for n in ("holt", "rescue"):
            self.assertEqual("step haiku " in read_file(os.path.join(REPO, "testvm", "test2", "gate", n + "-test.sh")),
                             "--ignore-rust-version" in build, n)
            e = gate.layer_entry(gate.load_layers(REPO), n)
            self.assertEqual(("haiku" in e["needs"], HAIKU_TC_RUSTC in gate.needed_inputs(e)), (True, True), n)

    def test_holt_layer_needs_the_msrv_step(self):
        e = gate.layer_entry(gate.load_layers(REPO), "holt")
        self.assertIn("msrv", e["needs"])
        o = self.holt("steps-full.tsv", diff="diff-clean.json", corpus="redact-corpus-pass.log", raw="redact-raw-pass.tsv")
        self.assertEqual(sorted(o.needs), sorted(e["needs"]))   # the judge decides every need the layer lists

    def test_fork_tests_that_stopped_running(self):
        base = baseline()
        report = fx("fork", "restic.report")
        self.assertEqual(gate.fork_outcome("restic", report, base).needs["suite"], "PASS")
        skipped = report.replace("Skipped on the fork, passing on stock: 0\n",
                                 "Skipped on the fork, passing on stock: 1\n  a/b :: TestGone  (stock: pass)\n")
        o = gate.fork_outcome("restic", skipped, base)
        self.assertEqual((o.needs["suite"], o.verdict), ("FAIL", "FAIL"))
        self.assertIn("a/b :: TestGone (skipped on the fork, passing on stock)", "\n".join(o.fails))
        missing = report.replace("On stock, missing on the fork: 0\n",
                                 "On stock, missing on the fork: 1\n  a/b :: TestGone  (stock: pass)\n")
        self.assertEqual(gate.fork_outcome("restic", missing, base).needs["suite"], "FAIL")
        lines = report.splitlines(True)
        i = next(i for i, l in enumerate(lines) if l.startswith("fork:"))
        lines[i + 1] = "  tests: 0 pass, 0 fail, 0 skip; builds: 13 pass, 0 fail\n"
        o = gate.fork_outcome("restic", "".join(lines), base)
        self.assertEqual((o.needs["suite"], o.verdict), ("FAIL", "FAIL"))
        self.assertIn("the fork's suite passed no test", "\n".join(o.fails))

    # A classed failure, as baseline.json's fork.NAME has them; the fork has repaired this one (2026-11-14).
    CLASSED = {"fork": {"rustic": [{"suite": "tests/backup_restore.rs [backup_restore]", "test": "test_backup_and_check_passes",
                                    "expect": "failed var.contains(Added to the repo: 0 B)", "why": "the shared TMPDIR"}]}}

    def test_a_failure_of_rustic_is_no_longer_classed(self):
        o = gate.fork_outcome("rustic", fx("fork", "rustic.report"), baseline())
        self.assertEqual((o.needs["suite"], o.verdict, o.extra.get("limits")), ("FAIL", "FAIL", None))

    def test_fork_reports(self):
        base = self.CLASSED
        r = gate.fork_outcome("restic", fx("fork", "restic.report"), base)
        self.assertEqual(r.needs, {"suite": "PASS", "build-targets": "PASS"})
        self.assertEqual(r.extra["added"], 187)
        self.assertEqual(r.extra["counts"], "tests: 1873 pass, 0 fail, 48 skip; builds: 13 pass, 0 fail")
        u = gate.fork_outcome("rustic", fx("fork", "rustic.report"), base)
        self.assertEqual(u.needs, {"suite": "LIMIT", "build-targets": "PASS"})
        self.assertEqual(u.verdict, "PASS")
        self.assertIn("tests/backup_restore.rs [backup_restore] :: test_backup_and_check_passes", u.extra["limits"])
        n = gate.fork_outcome("rustic", fx("fork", "rustic.report"), {})
        self.assertEqual((n.needs["suite"], n.verdict), ("FAIL", "FAIL"))
        self.assertEqual(n.fails, ["fork-only: tests/backup_restore.rs [backup_restore] :: test_backup_and_check_passes"
                                   " (stock: pass)"])
        # A baseline entry classes the one failure it names, not every failure of that test.
        damaged = "".join(("      | rustic check failed: repository is DAMAGED\n" if l.startswith("      |") else l)
                          for l in fx("fork", "rustic.report").splitlines(True))
        d = gate.fork_outcome("rustic", damaged, base)
        self.assertEqual((d.needs["suite"], d.verdict), ("FAIL", "FAIL"))
        c = gate.fork_outcome("rustic_core", fx("fork", "rustic_core.report"), base)
        self.assertEqual(c.needs, {"suite": "PASS", "build-targets": "PASS"})
        self.assertEqual(c.extra["added"], 186)
        built = fx("fork", "restic.report").replace(
            "Build targets that fail on the fork, not on stock: 0\n",
            "Build targets that fail on the fork, not on stock: 1\n  #cross freebsd/amd64  (stock: pass)\n      | x\n")
        b = gate.fork_outcome("restic", built, base)
        self.assertEqual(b.needs["build-targets"], "FAIL")
        self.assertEqual(b.fails, ["build: #cross freebsd/amd64 (stock: pass)"])
        h = gate.fork_outcome("restic", None, base, "fork-tests.sh exit 2, no restic.report")
        self.assertEqual(h.verdict, "HARNESS")

    def test_loop_summaries(self):
        o = gate.loop_outcome(fx_json("loop", "summary-linux.json"), 0, {"ram_peak_kib": "9123456"})
        self.assertEqual(len(o.needs), 15)
        self.assertTrue(all(v == "PASS" for v in o.needs.values()))
        self.assertIn("zfs-onto-ext4/restic-bko", o.needs)
        self.assertEqual(o.ram_peak_kib, 9123456)
        self.assertEqual(o.extra["peaks"], {"ram_kib": 9123456})
        f = gate.loop_outcome(fx_json("loop", "summary-linux-fail.json"), 1, {})
        self.assertEqual(f.verdict, "FAIL")
        self.assertEqual(f.needs["zfs-onto-ext4/restic-bko"], "FAIL")
        self.assertEqual(f.needs["bcachefs"], "FAIL")                    # a SKIP not allowed fails (verdict.py's rule)
        self.assertEqual(f.needs["jfs"], "SKIP")                          # an allowed one doesn't
        self.assertIn("zfs-onto-ext4/restic-bko: FAIL: xattr_order: user.zz-first not first; log tail: ...", f.fails)
        self.assertEqual(gate.loop_outcome(None, 2, {}, "run-all: refused: no /x\n").verdict, "HARNESS")
        self.assertEqual(gate.loop_outcome(fx_json("loop", "summary-linux.json"), 2, {}).verdict, "HARNESS")

    def test_bincheck_abi_and_static(self):
        o = gate.bin_outcome("abi", fx("bincheck", "abi-bko-bin.out"), 0)
        self.assertEqual(o.needs, {"freebsd/restic-bko": "PASS", "freebsd/rustic-bko": "PASS",
                                   "holt/freebsd/bko-holt": "PASS"})
        p = gate.bin_outcome("abi", fx("bincheck", "abi-prev.out"), 1)
        self.assertEqual(p.verdict, "FAIL")
        self.assertIn("setgroups@FBSD_1.8", p.fails[0])
        self.assertIn("posix_spawn_file_actions_addchdir@FBSD_1.9", p.fails[0])
        s = gate.bin_outcome("static", fx("bincheck", "static-bko-bin.out"), 0)
        self.assertEqual(s.verdict, "PASS")
        r = gate.bin_outcome("static", fx("bincheck", "static-round14.out"), 1)
        self.assertIn("NT_GNU_ABI_TAG", r.fails[0])
        self.assertIn("nsswitch.conf", r.fails[0])
        self.assertEqual(gate.bin_outcome("abi", "", 2).verdict, "HARNESS")
        for out, rc in (("abi-prev.out", 1), ("static-round14.out", 1)):  # never a LIMIT
            self.assertNotIn("LIMIT", gate.bin_outcome(out.split("-")[0], fx("bincheck", out), rc,
                                                      baseline()).needs.values())

    def bko_bin_commits(self):
        return bko_bin_commits()

    def test_bincheck_version_and_agreement(self):
        base = baseline()
        sums = {"haiku/rustic-bko": "12181a04a6f5143c5265c9ec38ca7af9f6d3ab560882326cf278aebb21386e65"}
        o = gate.bin_outcome("version", fx("bincheck", "version-bko-bin.out"), 0, base, sums, self.bko_bin_commits())
        self.assertEqual(o.needs["agree"], "LIMIT")                       # bko-bin's Haiku binary, classed
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.extra["versions"]["haiku/rustic-bko"], "0.11.4+backotter.7")
        self.assertEqual(o.extra["versions"]["holt/bko-holt"], "0.2.4")
        n = gate.bin_outcome("version", fx("bincheck", "version-bko-bin.out"), 0, {}, sums, self.bko_bin_commits())
        self.assertEqual(n.needs["agree"], "FAIL")
        self.assertIn("haiku/rustic-bko is rustic 6ccec58a83f8", n.fails[-1])
        other = dict(sums, **{"haiku/rustic-bko": "0" * 64})              # another binary than the one classed
        self.assertEqual(gate.bin_outcome("version", fx("bincheck", "version-bko-bin.out"), 0, base, other,
                                          self.bko_bin_commits()).needs["agree"], "FAIL")
        one = {k: v for k, v in self.bko_bin_commits().items() if not k.startswith("haiku/")}
        txt = "\n".join(l for l in fx("bincheck", "version-bko-bin.out").splitlines() if "haiku/rustic" not in l)
        self.assertEqual(gate.bin_outcome("version", txt, 0, base, sums, one).needs["agree"], "PASS")
        p = gate.bin_outcome("version", fx("bincheck", "version-planted.out"), 1, base, sums, self.bko_bin_commits())
        self.assertEqual(p.needs["linux/rustic-bko"], "FAIL")
        self.assertEqual(p.verdict, "FAIL")
        bad = txt.replace("PASS version freebsd/restic-bko [0.19.1+backotter.5]", "PASS version freebsd/restic-bko [0.19.1+backotter.4]")
        self.assertEqual(gate.bin_outcome("version", bad, 0, base, sums, one).needs["agree"], "FAIL")

    def test_root_list_is_reviewed(self):
        text = read_file(os.path.join(REPO, gate.ROOT_LIST_PATH))
        runs, outs = gate.parse_root_list(text)
        self.assertEqual(len(runs), 32)
        self.assertEqual(sorted({p for p, _ in runs}), ["internal/fs", "internal/restorer"])
        for line in text.splitlines():
            if line.startswith("run "):
                self.assertIn("#", line, line)                            # each run line carries its review
                self.assertGreater(len(line.split("#", 1)[1].strip()), 40, line)

    def forkroot(self, d):
        listing = read_file(os.path.join(REPO, gate.ROOT_LIST_PATH))
        files = {n: fx("forkroot", d, n) for n in os.listdir(os.path.join(FX, "forkroot", d))}
        return gate.fork_root_outcome(listing, files)

    def test_fork_root_pass(self):
        o = self.forkroot("pass")
        self.assertEqual(o.needs["TestFATAttributesOnVfat"], "PASS")
        self.assertEqual(o.needs["TestNodeProjectIDBcachefs"], "PASS")
        self.assertEqual(o.needs["TestRestorerOverRestrictingFlags"], "PASS")
        self.assertEqual(o.needs["root-list"], "PASS")
        self.assertEqual(len(o.needs), 33)
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.extra["cleanup"], "nothing was left mounted or attached")
        self.assertIsNone(o.note)

    def test_fork_root_a_listed_test_that_skips_did_not_run(self):
        listing = read_file(os.path.join(REPO, gate.ROOT_LIST_PATH))
        files = {n: fx("forkroot", "pass", n) for n in os.listdir(os.path.join(FX, "forkroot", "pass"))}
        files["run-internal_fs.log"] = files["run-internal_fs.log"].replace(
            "--- PASS: TestNodeProjectIDBcachefs (0.03s)",
            "    flags_linux_test.go:310: bcachefs format: exit status 134: malloc(): unaligned tcache chunk detected\n"
            "--- SKIP: TestNodeProjectIDBcachefs (0.03s)")
        o = gate.fork_root_outcome(listing, files)
        self.assertEqual((o.needs["TestNodeProjectIDBcachefs"], o.verdict), ("FAIL", "FAIL"))
        self.assertIn("TestNodeProjectIDBcachefs: skipped, so it did not run: ", "\n".join(o.fails))

    def test_fork_root_failures(self):
        o = self.forkroot("fail")
        self.assertEqual(o.verdict, "FAIL")
        self.assertEqual(o.needs["TestBcachefsDirOptionsInherited"], "FAIL")   # skipped for root, as root
        self.assertEqual(o.needs["TestFATAttributesOnVfat"], "FAIL")
        self.assertEqual(o.needs["TestXFSOptionsOnXFS"], "FAIL")           # the binary panicked in it
        self.assertEqual(o.needs["TestPreallocateBtrfs"], "FAIL")           # never ran: the binary ended
        self.assertEqual(o.needs["TestRestorerXFSOptions"], "FAIL")         # its package didn't compile
        self.assertEqual(o.needs["TestClearRestrictingFlagsFile"], "PASS")
        self.assertEqual(o.needs["root-list"], "FAIL")
        joined = "\n".join(o.fails)
        self.assertIn("TestPreallocateBtrfs: didn't run: the test binary ended first", joined)
        self.assertIn("internal/restorer didn't compile", joined)
        self.assertIn("internal/fs TestBrandNewMountTest", joined)
        self.assertIn("unmounted /mnt/bko-ram/", o.note)                   # R23: the row says what it removed
        self.assertEqual(len(o.extra["cleanup"]), 2)

    def test_root_list_on_the_m_run_of_d2112d6(self):
        """fork-root.sh's skips.tsv of Chopin's fork run of restic d2112d6 (2026-11-04): its 13
        root skips are all on the list (TestPreallocateBtrfs came after it)."""
        files = {n: fx("forkroot", "pass", n) for n in os.listdir(os.path.join(FX, "forkroot", "pass"))}
        files["skips.tsv"] = fx("forkroot", "skips-d2112d6.tsv")
        rootish = [l for l in files["skips.tsv"].splitlines() if gate.ROOTISH.search(l.split("\t")[2])]
        self.assertEqual(len(rootish), 13)
        self.assertFalse(any("TestZFSDosFlagsRoundTrip" in l or "TestBackupVSS" in l for l in rootish))
        o = gate.fork_root_outcome(read_file(os.path.join(REPO, gate.ROOT_LIST_PATH)), files)
        self.assertEqual(o.needs["root-list"], "PASS")

    def test_go_v_parser(self):
        r = gate.parse_go_v(fx("forkroot", "pass", "run-internal_restorer.log"))
        self.assertEqual(r["TestRestorerOverRestrictingFlags"][0], "PASS")
        self.assertEqual(r["TestRestorerTargetNodeMountedBelow"][0], "PASS")
        self.assertNotIn("TestRestorerOverRestrictingFlags/backotter", r)
        f = gate.parse_go_v(fx("forkroot", "fail", "run-internal_fs.log"))
        self.assertEqual(f["TestXFSOptionsOnXFS"][0], "NORESULT")
        self.assertEqual(f["TestBcachefsDirOptionsInherited"], ("SKIP", ["bcachefs_linux_test.go:55: needs root, to mount a file system"]))

    def test_selftest_outcome(self):
        o = gate.selftest_outcome({"t2-self-test": (0, "ok"), "drive-self-test": (1, "a\nFAIL: queue\n")})
        self.assertEqual(o.needs, {"t2-self-test": "PASS", "drive-self-test": "FAIL"})
        self.assertEqual(o.fails, ["drive-self-test: exit 1: a | FAIL: queue"])
        m = gate.selftest_outcome({"t2-self-test": (None, "no testvm/test2/t2")})
        self.assertEqual((m.needs, m.verdict), ({"t2-self-test": "FAIL"}, "FAIL"))   # in the tree: never a SKIP

    def test_no_needs_is_never_a_pass(self):
        self.assertEqual(gate.verdict_of({}), "HARNESS")
        self.assertEqual(gate.Outcome({}).verdict, "HARNESS")
        h = gate.harness(None)
        self.assertEqual((h.verdict, h.fails), ("HARNESS", ["harness: unknown harness failure"]))
        self.assertTrue(gate.harness(gate.JobFailure("x", still_running=True)).still_running)
        self.assertFalse(gate.harness("x").still_running)

    def test_version_unchecked_binaries_fail(self):
        commits = {"linux/restic-bko": "1" * 40, "openbsd/restic-bko": "1" * 40, "haiku.rel4/rustic-bko": "2" * 40}
        exp = {"linux/restic-bko": ("0.19.1+backotter.5", ""), "haiku.rel4/rustic-bko": ("0.11.4+backotter.6", "")}
        text = ("PASS version linux/restic-bko [0.19.1+backotter.5]: prints 0.19.1+backotter.5\n"
                "SKIP version openbsd/restic-bko [0.18.0+backotter.1]: holds 0.18.0+backotter.1; no expected version\n"
                "SKIP version netbsd/rustic-bko [0.11.4+backotter.6]: holds 0.11.4+backotter.6; no expected version\n"
                "SKIP version holt/freebsd/bko-holt: not built (no such file)\n")
        o = gate.version_unchecked(gate.bin_outcome("version", text, 0), commits, exp)
        self.assertEqual(o.verdict, "FAIL")
        self.assertEqual(o.needs["openbsd/restic-bko"], "FAIL")          # in commits, no expectation
        self.assertEqual(o.needs["haiku.rel4/rustic-bko"], "FAIL")       # expected, but no line
        self.assertEqual(o.needs["netbsd/rustic-bko"], "FAIL")           # a set binary that SKIPs
        self.assertEqual(o.needs["holt/freebsd/bko-holt"], "SKIP")       # bko-holt not built yet
        self.assertIn("haiku.rel4/rustic-bko: bincheck.sh gave it no result line", o.fails)

    def test_reserve_from_peaks(self):
        e = {"reserve": [14, 4], "peak_reserve": True}
        self.assertEqual(gate.reserve_for(e, [], "gate:loop:linux@chopin"), (14.0, 4.0))
        rows = [{"cell": "gate:loop:linux@chopin", "kind": "run", "t": f"2026-11-0{i}T00:00:00Z", "ram_peak_kib": k,
                 "verdict": "PASS", "meta": {"loop": {"linux_fs": "default", "sparse_fs": "default"}}}
                for i, k in ((1, 20 * 1048576), (2, 4 * 1048576), (3, 5 * 1048576), (4, 3 * 1048576))]
        self.assertEqual(gate.reserve_for(e, rows, "gate:loop:linux@chopin"), (5.8, 4.0))   # 1.1 x 5 + 0.25
        self.assertEqual(gate.reserve_for({"reserve": [2, 4]}, rows, "gate:holt"), (2.0, 4.0))
        # Cut-down runs and runs that didn't finish say nothing of a whole run's peak.
        short = [dict(rows[0], t=f"2026-11-1{i}T00:00:00Z", ram_peak_kib=1572864,
                      meta={"loop": {"linux_fs": "xfs", "sparse_fs": "default"}}) for i in range(3)]
        harn = [dict(rows[0], t=f"2026-11-2{i}T00:00:00Z", ram_peak_kib=200, verdict="HARNESS") for i in range(3)]
        self.assertEqual(gate.reserve_for(e, rows + short + harn, "gate:loop:linux@chopin"), (5.8, 4.0))
        self.assertTrue(gate.full_run({"verdict": "FAIL"}))
        self.assertFalse(gate.full_run({"verdict": "LOST"}))


# --- U3.3 ----------------------------------------------------------------------------------

class FakeIO:
    """A host without a host: sh, start, alive and fetch answer from canned state; script
    measures and appends the way HOST_SCRIPT would."""

    def __init__(self, key="k" * 64, exit_after=1, never_exit=False):
        self.calls, self.rows, self.key = [], [], key
        self.exit_after, self.never_exit = exit_after, never_exit
        self.polls, self.needles = {}, []
        self.lock = threading.Lock()

    def sh(self, host, cmd, timeout=60, input=None):
        with self.lock:
            self.calls.append(("sh", host, cmd))
        if "cat .exit" in cmd:
            n = self.polls.get(cmd, 0) + 1
            self.polls[cmd] = n
            if self.never_exit or n < self.exit_after:
                return 0, "\n", ""
            return 0, "0\n1000\n", ""
        return 0, "", ""

    def start(self, host, cmd, log, pidfile):
        self.calls.append(("start", host, cmd))
        return 4242

    def alive(self, host, pid, needle=None):
        self.needles.append(needle)
        return not self.never_exit

    def fetch(self, host, d, names):
        out = {}
        if ".submitted" in names:
            out = {".submitted": "990\n", ".began": "1000\n", ".ended": "1100\n", ".exit": "0\n"}
        return out

    def script(self, host, script, data, timeout=120):
        with self.lock:
            if data.get("measure"):
                return {"measure": {c: {"inputs": {"harness": {"x": "absent"}}, "key": self.key,
                                        "groups": {}, "spec": None, "unknown": []} for c in data["measure"]}}
            if data.get("append"):
                self.rows += data["append"]
                return {"ids": [[f"{host}-20261108T050000Z-{len(self.rows):08x}", True] for _ in data["append"]]}
        return {"tree": {"commit": "c" * 40, "dirty": {}}}

    def local(self, argv, cwd=None, env=None, timeout=None):
        return 0, ""

    def sleep(self, s):
        pass


class PC:
    def __init__(self, cell, status="due", rule="changed:harness", key="k" * 64, host=None):
        self.cell, self.status, self.rule, self.reasons = cell, status, rule, ["testvm/x 4be1..->9a07.."]
        self.keys = {host: key} if host else {}
        self.key, self.placed, self.host = key, None, "any"


class Plan:
    def __init__(self, cells):
        self.cells = cells
        self.family, self.word = "gate", "GateTest2"
        self.set = {"name": "bko-bin", "dir": "~/backotter-work/bko-bin"}


class Ctx:
    def __init__(self):
        self.checkout = REPO
        self.hosts = ["chopin", "cinqcent"]
        self.facts = {"chopin": facts("chopin"), "cinqcent": facts("cinqcent")}
        self.ledger = []
        self.options = {}


class RS:
    """run.py's RunState, as much of it as the gate reads."""

    def __init__(self, run="t2g-20261108T0500-4f2a"):
        self.run, self.family = run, "gate"
        self.word = type("W", (), {"text": "GateTest2", "word": "GateTest2"})()
        self.mac_root = os.environ["T2_MAC_ROOT"]
        self.host_root = "/bkoscratch/t2core-p3-test"
        self.copy = {"chopin": {"id": "6fff54b", "path": "/home/m/c/6fff54b"},
                     "cinqcent": {"id": "6fff54b", "path": "/home/m/c/6fff54b"}}
        self.logs = []
        self.cells_written = 0

    def log(self, text):
        self.logs.append(text)

    def write_cells(self, plan, attempt=1):
        self.cells_written += 1


def env_with(io, cells=(), ctx=None):
    ctx = ctx or Ctx()
    ctx.run = RS()
    return gate.RunEnv(ctx, Plan([PC(c) for c in cells]), io=io), ctx


class Runner(unittest.TestCase):
    def test_env_reads_runstate(self):
        env, _ = env_with(FakeIO())
        self.assertEqual(env.run, "t2g-20261108T0500-4f2a")
        self.assertEqual(env.copy_path("chopin"), "/home/m/c/6fff54b")
        self.assertEqual(env.out_dir("loop:linux", 2), "/bkoscratch/t2core-p3-test/runs/t2g-20261108T0500-4f2a-r2/gate/loop-linux")
        self.assertEqual(env.ram_dir("fork-root:restic", 1), "/mnt/bko-ram/t2g-20261108T0500-4f2a-fork-root-restic")
        self.assertEqual(env.host_for("gate:holt"), "cinqcent")      # no pin (F7), no placement: the tie
        self.assertEqual(env.host_for("gate:fork:rustic"), "cinqcent")
        self.assertEqual(env.host_for("gate:loop:sparse@cinqcent"), "cinqcent")
        self.assertEqual(env.host_for("gate:selftest"), "mac")
        self.assertEqual(env.set_dir, "~/backotter-work/bko-bin")

    def test_host_job_waits_and_times(self):
        io = FakeIO(exit_after=3)
        env, _ = env_with(io)
        rc, out, t, why = gate.host_job(env, "chopin", "holt", 1, "bash testvm/test2/gate/holt-test.sh", (2, 4),
                                        "gate:t2g-20261108T0500-4f2a:holt")
        self.assertEqual((rc, why), (0, None))
        self.assertEqual(gate.job_times(t), (100, 10))
        start = [c for c in io.calls if c[0] == "start"][0][2]
        self.assertIn("WEAR_TAG=gate:t2g-20261108T0500-4f2a:holt ~/backotter-work/cmp-run.sh --reserve 2 4", start)
        self.assertIn("PYTHONDONTWRITEBYTECODE=1", start)
        self.assertNotIn("export WEAR_TAG", start)                        # per command, never exported
        # cmp-run.sh runs its command in ~/backotter-work: the job goes back to the copy first
        self.assertIn("bash -c 'cd /home/m/c/6fff54b || exit 2; date +%s >", start.replace("'\"'\"'", "'"))
        dead = FakeIO(never_exit=True)
        env, _ = env_with(dead)
        rc, _, _, why = gate.host_job(env, "chopin", "holt", 1, "true")
        self.assertIsNone(rc)
        self.assertIn("ended without an exit status", why)
        self.assertTrue(dead.needles[0].endswith("/gate/holt/"))      # alive() checks the PID is still ours

    def outcomes(self, *verdicts):
        seq = iter(verdicts)

        def fn(a):
            v = next(seq)
            if v == "HARNESS":
                return gate.harness("ssh dropped")
            return gate.Outcome({"x": "PASS" if v == "PASS" else "FAIL"}, [] if v == "PASS" else ["x: FAIL"])
        return fn

    def test_rerun_once_flaky_and_harness(self):
        io = FakeIO()
        env, _ = env_with(io, ["gate:bin:abi"])
        r = gate.run_one(env, "gate:bin:abi", self.outcomes("FAIL", "PASS"))
        self.assertEqual(r["verdict"], "FLAKY-FAIL")
        self.assertEqual(len(r["rows"]), 2)
        a1, a2 = io.rows
        self.assertEqual((a1["attempt"], a1["verdict"], a1["rule"]), (1, "FAIL", "changed:harness"))
        self.assertEqual((a2["attempt"], a2["verdict"], a2["rule"]), (2, "FLAKY-FAIL", "rerun"))
        self.assertEqual(a1["origin"], "gate:t2g-20261108T0500-4f2a:gate:bin:abi:1")
        self.assertEqual(a2["origin"], "gate:t2g-20261108T0500-4f2a:gate:bin:abi:2")
        self.assertEqual(a2["extra"]["rerun_of"], r["rows"][0])
        self.assertEqual(a2["class"], "fail")
        self.assertTrue(a1["valid"])                                      # measured key == planned
        io2 = FakeIO()
        env2, _ = env_with(io2, ["gate:bin:abi"])
        self.assertEqual(gate.run_one(env2, "gate:bin:abi", self.outcomes("HARNESS", "PASS"))["verdict"], "PASS")
        self.assertEqual([x["verdict"] for x in io2.rows], ["HARNESS", "PASS"])
        io3 = FakeIO()
        env3, _ = env_with(io3, ["gate:bin:abi"])
        self.assertEqual(gate.run_one(env3, "gate:bin:abi", self.outcomes("FAIL", "FAIL"))["verdict"], "FAIL")
        io4 = FakeIO()
        env4, _ = env_with(io4, ["gate:bin:abi"])
        self.assertEqual(gate.run_one(env4, "gate:bin:abi", self.outcomes("PASS"))["verdict"], "PASS")
        self.assertEqual(len(io4.rows), 1)

    def test_row_invalid_when_keys_differ_or_unmeasured(self):
        io = FakeIO(key="z" * 64)
        env, _ = env_with(io, ["gate:bin:abi"])
        entry = gate.run_one(env, "gate:bin:abi", self.outcomes("PASS"))
        row = io.rows[0]
        self.assertFalse(row["valid"])
        self.assertIn("differ from the plan's", row["note"])
        # the entry says so too, so a child's report doesn't print a bare "ran ... PASS"
        self.assertFalse(entry["valid"])
        self.assertTrue(entry["reasons"][0].startswith("row invalid: its inputs as run differ"), entry["reasons"])
        ok_io = FakeIO()
        ok_env, _ = env_with(ok_io, ["gate:bin:abi"])
        ok = gate.run_one(ok_env, "gate:bin:abi", self.outcomes("PASS"))
        self.assertTrue(ok["valid"])
        self.assertFalse([x for x in ok["reasons"] if x.startswith("row invalid")])
        self.assertEqual(row["planned_key"], "k" * 64)
        self.assertEqual(row["gm"], 0.0)
        self.assertEqual(row["counts"], {"PASS": 1, "FAIL": 0, "LIMIT": 0})

    def test_bko_holt_built_since_the_plan(self):
        """A HoltTest2 beside the gate builds this very code's bko-holt after the gate's plan keyed
        it absent (t2g-20261222T1613-eeb2, copland): gate:bin:version checked it, so its PASS counts."""
        cell, code = "gate:bin:version", H["9"]

        def go(now, needs, at_plan=None, planned_other=None, checked=None):
            """run_one with bko-holt NOW ({PLAT: sha256}) at the measure, AT_PLAN when planned, and
            CHECKED (default NOW) there while bincheck.sh ran."""
            def inputs(sums, other="ver:1"):
                return {"bin": dict({"linux/restic-bko": other},
                                    **{f"{p}/bko-holt": "sha256:" + sums[p] if p in sums else "absent"
                                       for p in ("linux", "freebsd")})}

            class IO(FakeIO):
                def script(self, host, script, data, timeout=120):
                    if not data.get("measure"):
                        return super().script(host, script, data, timeout)
                    i = inputs(now)
                    return {"measure": {cell: {"inputs": i, "key": keys.key(cell, i), "groups": keys.groups(i),
                                               "spec": None, "unknown": []}}}
            io, ctx = IO(), Ctx()
            for f in ctx.facts.values():
                f["holt_bins"] = {code: {"path": "x", "sums": dict(at_plan)}} if at_plan else {}
            env, _ = env_with(io, [cell], ctx)
            planned = keys.key(cell, inputs(at_plan or {}, planned_other or "ver:1"))
            env.plan.cells[0].key = planned
            o = gate.Outcome(dict(needs, agree="PASS"))
            o.meta = {"bin": {"holt_code": code, "holt": now if checked is None else checked}}
            entry = gate.run_one(env, cell, lambda a: o)
            row = io.rows[0]
            self.assertEqual(entry["valid"], row["valid"])
            self.assertEqual(row["planned_key"], planned)
            from t2lib import ledger
            full = ledger.complete(dict(row, commit="a" * 40, committed=True, dirty={}, copy="c"), host="copland")
            self.assertEqual(ledger.validate(full), [])
            return row

        linux, both = {"linux": H["1"]}, {"linux": H["1"], "freebsd": H["2"]}
        r = go(linux, {"holt/bko-holt": "PASS", "holt/freebsd/bko-holt": "SKIP"})
        self.assertTrue(r["valid"], r["note"])
        self.assertEqual(r["extra"]["made"], ["bin/linux/bko-holt"])
        self.assertIn("built since the plan", r["note"])
        # one there at the plan, the other built since
        r = go(both, {"holt/bko-holt": "PASS", "holt/freebsd/bko-holt": "PASS"}, at_plan=linux)
        self.assertTrue(r["valid"], r["note"])
        self.assertEqual(r["extra"]["made"], ["bin/freebsd/bko-holt"])
        for why, a in (
                ("it came after the check, which had none", (linux, {"holt/bko-holt": "SKIP"})),
                ("no line of it", (linux, {})),
                ("only one of the two was checked", (both, {"holt/bko-holt": "PASS", "holt/freebsd/bko-holt": "SKIP"})),
                ("another input changed too", (linux, {"holt/bko-holt": "PASS"}, None, "ver:2")),
                ("another build of it than the plan's", (linux, {"holt/bko-holt": "PASS"}, {"linux": H["3"]})),
                ("another build of it than the check read", (linux, {"holt/bko-holt": "PASS"}, None, None,
                                                             {"linux": H["3"]})),
                ("not known which build the check read", (linux, {"holt/bko-holt": "PASS"}, None, None, {}))):
            with self.subTest(why):
                r = go(*a)
                self.assertFalse(r["valid"])
                self.assertNotIn("made", r["extra"])
                self.assertIn("differ from the plan's", r["note"])

    def test_fast_in_order_slow_at_once_and_stops(self):
        order, live, peak = [], [0], [0]
        lock = threading.Lock()

        def fake_cell(env, cell, commits=None):
            with lock:
                order.append(cell)
                live[0] += 1
                peak[0] = max(peak[0], live[0])
            if env.on_submitted is not None:   # (host_job's: the job is in cmp-run.sh's line)
                env.on_submitted(env.host_for(cell), gate.split_cell(cell)[0])
            time.sleep(0.05)
            with lock:
                live[0] -= 1
            v = "FAIL" if cell in ("gate:bin:static", "gate:loop:sparse@cinqcent") else "PASS"
            return {"cell": cell, "verdict": v, "rows": [cell + "-row"], "host": "chopin"}

        def fake_forks(env, cells, commits):
            order.extend(cells)
            return {c: {"cell": c, "verdict": "PASS", "rows": [], "host": "cinqcent"} for c in cells}

        saved = (gate.run_cell, gate.run_fork_cells, gate.fork_commits)
        gate.run_cell, gate.run_fork_cells = fake_cell, fake_forks
        gate.fork_commits = lambda env, names: {n: "1" * 40 for n in names}
        try:
            env, ctx = env_with(FakeIO())
            r = gate.run_layers(ctx, ["selftest", "bin:version", "bin:static", "fork:restic", "holt",
                                      "fork-root:restic", "fork:rustic"], "fast", env=env)
            self.assertEqual(order, ["gate:holt", "gate:fork:restic", "gate:fork:rustic", "gate:fork-root:restic",
                                     "gate:bin:static", "gate:bin:version", "gate:selftest"])
            self.assertEqual(peak[0], 1)                                  # one after another
            self.assertEqual(r["stop"], "stop-family")
            self.assertEqual(r["stops"], ["stop-family: fast gate gate:bin:static FAIL"])
            self.assertFalse(r["ok"])
            self.assertIn("gate:bin:static-row", r["rows"])
            order.clear()
            peak[0] = 0
            s = gate.run_layers(ctx, ["loop:linux", "loop:sparse"], "slow", env=env)
            self.assertEqual(sorted(order), ["gate:loop:linux@chopin", "gate:loop:linux@cinqcent",
                                             "gate:loop:sparse@chopin", "gate:loop:sparse@cinqcent"])
            self.assertGreater(peak[0], 1)                                # all at once
            self.assertEqual(s["stop"], "stop-starts")
            self.assertEqual(s["exit"], 1)
            ok = gate.run_layers(ctx, ["loop:linux"], "slow", env=env)
            self.assertEqual((ok["stop"], ok["ok"], ok["exit"]), (None, True, 0))
        finally:
            gate.run_cell, gate.run_fork_cells, gate.fork_commits = saved

    def test_slow_layers_go_into_the_line_largest_first(self):
        """Each slow layer's job goes into cmp-run.sh's line after the one before it is there,
        the largest --reserve first; one that never gets there holds the next SUBMIT_WAIT_S only.
        ON_SUBMITTED hears of every job."""
        order, heard, lock = [], [], threading.Lock()
        stuck = {"gate:loop:sparse@cinqcent"}
        release, began = threading.Event(), {}

        def fake_cell(env, cell, commits=None):
            with lock:
                order.append(cell)
                began[cell] = time.time()
            if cell in stuck:   # waits for room it never gets in this test: no submission
                release.wait(5)
            else:
                env.on_submitted(env.host_for(cell), gate.split_cell(cell)[0])
            return {"cell": cell, "verdict": "PASS", "rows": [], "host": env.host_for(cell)}

        saved = (gate.run_cell, gate.SUBMIT_WAIT_S)
        gate.run_cell, gate.SUBMIT_WAIT_S = fake_cell, 0.2
        try:
            env, ctx = env_with(FakeIO())
            env.rows = [{"cell": "gate:loop:linux@chopin", "kind": "run", "t": "2026-11-18T10:00:00Z", "id": "a",
                         "ram_peak_kib": 30 * 1048576, "meta": {"loop": {"linux_fs": "default", "sparse_fs": "default"}}}]
            cells = gate.cells_of(env, ["loop:linux", "loop:sparse"])
            want = gate.slow_order(env, cells)
            ds = [gate.reserve_for(gate.entry_or_empty(env.layers, gate.split_cell(c)[0]), env.rows, c) for c in want]
            self.assertEqual(ds, sorted(ds, reverse=True))   # largest first
            threading.Timer(2, release.set).start()
            r = gate.run_layers(ctx, ["loop:linux", "loop:sparse"], "slow", env=env,
                                on_submitted=lambda h, n: heard.append((h, n)))
            self.assertEqual(order, want)
            i = want.index("gate:loop:sparse@cinqcent")
            if i + 1 < len(want):   # the stuck one held the next 0.2 s, not until its end
                self.assertLess(began[want[i + 1]] - began[want[i]], 1.5)
            self.assertEqual(sorted(heard), sorted((env.host_for(c), gate.split_cell(c)[0]) for c in cells if c not in stuck))
            self.assertTrue(r["ok"])
        finally:
            gate.run_cell, gate.SUBMIT_WAIT_S = saved

    def test_a_loop_that_doesnt_fit_beside_the_larger_starts_after_it(self):
        """The two loops' reservations are over a small host's ceiling together: the smaller starts
        once the larger has ended there, in no line until then (cmp-run.sh passes a waiter for 30 min
        and then holds the host for it).  Its submission is said at once, and once."""
        def go(ceiling, end="PASS"):
            said, lock = [], threading.Lock()

            def fake_cell(env, cell, commits=None):
                name = gate.split_cell(cell)[0]
                with lock:
                    said.append(("began", name))
                env.on_submitted("copland", name)
                time.sleep(0.3)
                env.on_submitted("copland", name)       # (attempt 2's job)
                with lock:
                    said.append(("ended", name))
                return {"cell": cell, "verdict": end, "rows": [], "host": "copland"}
            ctx = Ctx()
            ctx.hosts, ctx.facts = ["copland"], {"copland": facts("copland")}
            ctx.facts["copland"]["preflight"] = {"ram": {"ceiling": ceiling}}
            env, _ = env_with(FakeIO(), ctx=ctx)
            heard = []
            with mock.patch.object(gate, "run_cell", fake_cell):
                r = gate.run_layers(ctx, ["loop:linux", "loop:sparse"], "slow", env=env,
                                    on_submitted=lambda h, n: (heard.append(n), said.append(("in line", n))))
            self.assertEqual(sorted(heard), ["loop:linux", "loop:sparse"])
            self.assertEqual(len(r["cells"]), 2)
            return [x for x in said if x[0] != "in line"], said, env
        L, S = "loop:linux", "loop:sparse"
        order, said, env = go([9.0, 13.1])
        self.assertEqual(order, [("began", L), ("ended", L), ("began", S), ("ended", S)])
        self.assertLess(said.index(("in line", S)), said.index(("ended", L)))
        self.assertIn(f"gate: gate:{S}@copland starts once gate:{L}@copland has ended: copland has no room for both", env.rs.logs)
        self.assertEqual(go([9.0, 13.1], end="FAIL")[0], order)     # however it ended
        for ceiling in ([29.0, 23.2], None):        # room for both, or not known: both at once
            self.assertEqual([x[0] for x in go(ceiling)[0]], ["began", "began", "ended", "ended"], ceiling)

    def test_a_layer_another_run_passed_keeps_nobody_waiting_for_its_job(self):
        heard, (env, ctx) = [], env_with(FakeIO())
        with mock.patch.object(gate, "locked", lambda env, c, fn: {"cell": c, "outcome": "adopted", "verdict": "PASS",
                                                                       "rows": ["r1"], "host": "cage"}):
            gate.run_layers(ctx, ["loop:sparse"], "slow", env=env, on_submitted=lambda h, n: heard.append((h, n)))
        self.assertEqual(sorted(heard), [("chopin", "loop:sparse"), ("cinqcent", "loop:sparse")])

    def test_run_the_word(self):
        seen = []

        def fake_layers(ctx, names, part=None, plan=None, env=None, io=None, log=None):
            seen.append((part, list(names)))
            return {"cells": [{"cell": c, "verdict": "PASS", "rows": ["r"], "host": "chopin", "note": None}
                              for c in names], "stops": [], "stop": None, "ok": True, "exit": 0}

        saved = gate.run_layers
        gate.run_layers = fake_layers
        try:
            ctx = Ctx()
            ctx.run = RS()
            plan = Plan([PC("gate:loop:linux@chopin"), PC("gate:holt"), PC("gate:bin:abi", status="current"),
                         PC("gate:selftest")])
            r = gate.run(ctx, plan, io=FakeIO())
            self.assertEqual(seen, [("fast", ["gate:holt", "gate:selftest"]), ("slow", ["gate:loop:linux@chopin"])])
            self.assertEqual(r["exit"], 0)
            self.assertEqual(r["family"], "gate")
            self.assertEqual(r["run"], "t2g-20261108T0500-4f2a")
            self.assertEqual(ctx.run.cells_written, 1)                    # R1's step 6
            self.assertEqual(r["copy"], "6fff54b")
        finally:
            gate.run_layers = saved

    def test_layer_lock_makes_a_second_run_wait(self):
        env, _ = env_with(FakeIO())
        got = []
        saved, gate.LOCK_POLL_S = gate.LOCK_POLL_S, 0.05
        self.addCleanup(setattr, gate, "LOCK_POLL_S", saved)
        with gate.LayerLock(env, "gate:bin:abi"):
            t = threading.Thread(target=lambda: got.append(gate.locked(env, "gate:bin:abi", lambda: "ran")))
            t.start()
            time.sleep(0.3)
            self.assertEqual(got, [])                                     # waits while held
        t.join(15)
        self.assertEqual(got, ["ran"])

    def test_bin_layer_end_to_end_with_a_fake_host(self):
        out = fx("bincheck", "version-bko-bin.out")

        class IO(FakeIO):
            def fetch(self, host, d, names):
                return {"bincheck.out": out, ".exit": "0\n"}

            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[:2] == ["git", "-C"] and argv[3] == "show":
                    rev, path = argv[4].split(":", 1)
                    if path.endswith("global.go"):
                        return 0, 'const Version = "0.19.1+backotter.5"\n'
                    if path == "Cargo.toml":
                        return 0, '[package]\nversion = "%s"\n' % ("0.11.4+backotter.7" if rev.startswith("6ccec58")
                                                                   else "0.11.4+backotter.6")
                    return 0, '[package]\nversion = "%s"\n' % ("0.13.0+backotter.6" if rev.startswith("96596bb")
                                                               else "0.13.0+backotter.5")
                return 1, ""

        io = IO()
        ctx = Ctx()
        f = ctx.facts["chopin"]["sets"]["bko-bin"]
        f["commits"] = bko_bin_commits()
        f["sums"]["haiku/rustic-bko"] = "12181a04a6f5143c5265c9ec38ca7af9f6d3ab560882326cf278aebb21386e65"
        env, _ = env_with(io, ["gate:bin:version"], ctx)
        o = gate.run_bin(env, "version", "chopin", 1)
        self.assertEqual(o.verdict, "PASS")
        self.assertEqual(o.needs["agree"], "LIMIT")
        expect = [c for c in io.calls if c[0] == "sh" and "expect.tsv" in c[2] and c[2].startswith("cat >")]
        self.assertTrue(expect)
        cmd = [c for c in io.calls if c[0] == "sh" and "bincheck.sh version" in c[2]][0][2]
        self.assertIn('--set "$HOME"/backotter-work/bko-bin', cmd)
        self.assertIn("--expect", cmd)
        exp = gate.expected_versions(env, f["commits"])
        self.assertEqual(exp["haiku/rustic-bko"], ("0.11.4+backotter.7", "0.13.0+backotter.6"))
        self.assertEqual(exp["linux/restic-bko"], ("0.19.1+backotter.5", ""))

    def test_bin_layer_says_which_bko_holt_it_read(self):
        """run_bin's own shell line: the sha256 of each bko-holt that was there all through the check."""
        import hashlib
        tmp = tempfile.mkdtemp(prefix="t2-bin-holt-")
        self.addCleanup(shutil.rmtree, tmp, True)
        code = keys.holt_code(keys.TreeSource(REPO))
        hd = os.path.join(tmp, "holt-bin", code)

        class IO(FakeIO):
            def sh(self, host, cmd, timeout=60, input=None):
                p = subprocess.run(["bash", "-c", cmd], input=input, capture_output=True, timeout=60)
                return p.returncode, p.stdout.decode(), p.stderr.decode()

            def fetch(self, host, d, names):
                out = {}
                for n in names:
                    p = os.path.join(d, n)
                    if os.path.exists(p):
                        with open(p) as f:
                            out[n] = f.read()
                return out

        def go(during="", there=("bko-holt", "freebsd/bko-holt")):
            shutil.rmtree(tmp)
            for n in there:
                os.makedirs(os.path.dirname(os.path.join(hd, n)), exist_ok=True)
                with open(os.path.join(hd, n), "w") as f:
                    f.write(n)
            env, _ = env_with(IO(), ["gate:bin:abi"])
            env.host_root = tmp
            copy = os.path.join(tmp, "copy")
            os.makedirs(os.path.join(copy, "testvm", "test2", "gate"))
            with open(os.path.join(copy, "testvm", "test2", "gate", "bincheck.sh"), "w") as f:
                f.write("h=%s\n%s\necho PASS abi holt/freebsd/bko-holt: fine\nexit 1\n" % (hd, during))
            env.copy_path = lambda host: copy
            env.out_dir = lambda name, attempt: os.path.join(tmp, "out")
            o = gate.run_bin(env, "abi", "chopin", 1)
            self.assertNotEqual(o.verdict, "HARNESS", o.note)      # bincheck.sh's own exit is kept
            return o.meta["bin"].get("holt")
        def sha(s):
            return hashlib.sha256(s.encode()).hexdigest()
        linux, fbsd = sha("bko-holt"), sha("freebsd/bko-holt")
        self.assertEqual(go(), {"linux": linux, "freebsd": fbsd})
        self.assertEqual(go('echo other > "$h/bko-holt"'), {"freebsd": fbsd})             # another build came
        self.assertEqual(go('mkdir "$h/illumos"; echo x > "$h/illumos/bko-holt"'), {"linux": linux, "freebsd": fbsd})
        self.assertIsNone(go('mkdir -p "$h"; echo x > "$h/bko-holt"', there=()))          # it came during the check


class MacTree(unittest.TestCase):
    """What runs on the Mac runs from the run's frozen Mac tree (run.make_mac_tree), and
    gate:selftest's row says that tree's commit, dirty and copy, not the checkout's now."""

    def tree(self):
        t = tempfile.mkdtemp(prefix="t2-mac-tree-")
        self.addCleanup(shutil.rmtree, t, True)
        os.makedirs(os.path.join(t, "testvm", "test2", "gate"))
        shutil.copy(os.path.join(REPO, gate.LAYERS_PATH), os.path.join(t, gate.LAYERS_PATH))
        return t

    def test_selftest_runs_from_the_tree(self):
        t = self.tree()
        calls = []

        class IO(FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                calls.append((argv, cwd))
                return 0, "ok"

        ctx = Ctx()
        ctx.run = RS()
        dirty = {"testvm/test2/t2lib/gate.py": "ab" * 32}
        ctx.run.mac_tree = {"path": t, "id": "6fff54b.d0123abcd", "commit": "6fff54b" + "0" * 33, "dirty": dirty,
                            "digest": "x"}
        env = gate.RunEnv(ctx, Plan([PC("gate:selftest")]), io=IO())
        self.assertEqual((env.checkout, env.live), (t, REPO))
        self.assertEqual(env.mac_fields(), {"commit": "6fff54b" + "0" * 33, "committed": False, "dirty": dirty,
                                            "copy": "6fff54b.d0123abcd"})
        gate.run_selftest(env, 1)
        self.assertEqual([os.path.relpath(a[2], t) for a, _ in calls], ["testvm/stictest1/drive.py"])  # (no t2 there)
        self.assertEqual([c for _, c in calls], [t])
        rows, tree = gate.rows_since(env, "mac", "gate:selftest", "2026-11-18T00:00:00Z")
        self.assertEqual(tree, {"commit": "6fff54b" + "0" * 33, "dirty": dirty})

    def test_no_tree_or_a_tree_gone_is_the_checkout(self):
        env, _ = env_with(FakeIO())
        self.assertEqual((env.checkout, env.mac_tree), (REPO, None))
        ctx = Ctx()
        ctx.run = RS()
        ctx.run.mac_tree = {"path": os.path.join(tempfile.gettempdir(), "t2-no-such-tree"), "id": "x"}
        env = gate.RunEnv(ctx, Plan([]), io=FakeIO())
        self.assertEqual((env.checkout, env.mac_tree), (REPO, None))


class RunnerFailures(unittest.TestCase):
    """The review's failure paths (P3 fix round): a fetch or an ssh that fails, a job that
    has to be given up, fork-tests.sh that didn't finish, a ~/ HOST_ROOT, cut-down loops."""

    def test_a_fetch_that_fails_after_the_exit_is_no_pass(self):
        class IO(FakeIO):
            def fetch(self, host, d, names):
                return {}                                                 # HostIO.fetch after an ssh drop
        io = IO()
        env, _ = env_with(io, ["gate:holt"])
        rc, _, t, why = gate.host_job(env, "chopin", "holt", 1, "true")
        self.assertEqual((rc, why, t), (0, None, {"exit": 0}))           # the polled exit stands
        r = gate.run_one(env, "gate:holt", lambda a: gate.run_holt(env, "chopin", a))
        self.assertEqual([x["verdict"] for x in io.rows], ["HARNESS", "HARNESS"])
        self.assertNotEqual(r["verdict"], "PASS")
        self.assertTrue(all(x["needs"] == {} and x["fails"] for x in io.rows))
        # each row names the --reserve its job ran under (layers.json's)
        self.assertEqual([x["extra"]["reserve_gib"] for x in io.rows], [[7.0, 4.0], [7.0, 4.0]])

    def test_a_job_waiting_in_line_is_an_answer(self):
        """A job still in cmp-run.sh's line has no .began: the poll exits 0 (not 'no answer'),
        and with .exit there it gives the status (real sh, as on the host)."""
        import subprocess
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d)
        cmd = gate.job_poll_cmd(d)
        r = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, "\n"))
        with open(os.path.join(d, ".exit"), "w", encoding="utf-8") as f:
            f.write("3\n")
        with open(os.path.join(d, ".began"), "w", encoding="utf-8") as f:
            f.write("1000\n")
        r = subprocess.run(["/bin/sh", "-c", cmd], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, "3\n\n1000\n"))
        r = subprocess.run(["/bin/sh", "-c", gate.job_poll_cmd(d + "/gone")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)

    def test_an_ssh_that_fails_is_no_answer(self):
        class IO(FakeIO):
            def __init__(self):
                super().__init__(exit_after=4)
                self.answers = [None, None, True]

            def alive(self, host, pid, needle=None):
                return self.answers.pop(0) if self.answers else True
        io = IO()
        env, _ = env_with(io)
        rc, _, _, why = gate.host_job(env, "chopin", "holt", 1, "true")
        self.assertEqual((rc, why), (0, None))                            # never "ended without an exit status"

    def give_up(self, gone):
        class IO(FakeIO):
            def __init__(self):
                super().__init__(never_exit=True)
                self.stopped = []

            def alive(self, host, pid, needle=None):
                self.needles.append(needle)
                return True                                               # still queued in cmp-run.sh

            def stop(self, host, pid, needle, wait_s=300):
                self.stopped.append((host, pid, needle))
                return gone
        io = IO()
        env, _ = env_with(io, ["gate:holt"])
        starts = []

        def fn(a):
            starts.append(a)
            rc, out, t, why = gate.host_job(env, "chopin", "holt", a, "true", (2, 4), wait_s=-1)
            return gate.harness(why)
        r = gate.run_one(env, "gate:holt", fn)
        return io, r, starts

    def test_a_job_given_up_is_stopped_and_not_run_twice_beside_itself(self):
        io, r, starts = self.give_up(gone=False)
        self.assertEqual(starts, [1])                                     # no attempt 2 beside it
        self.assertEqual(len(io.stopped), 1)
        self.assertEqual(io.stopped[0][:2], ("chopin", 4242))
        self.assertIn("no room for it on chopin", r["fails"][0])
        self.assertIn("may still run", r["fails"][0])
        io, r, starts = self.give_up(gone=True)
        self.assertEqual(starts, [1, 2])                                  # stopped: the rerun may start
        self.assertEqual(len(io.stopped), 2)

    def test_a_host_root_under_home(self):
        env, ctx = env_with(FakeIO())
        ctx.run.host_root = "~/backotter-work/t2core-p3/state"
        io = FakeIO()
        env = gate.RunEnv(ctx, Plan([]), io=io)
        gate.host_job(env, "chopin", "loop:linux", 1, "true")
        start = [c for c in io.calls if c[0] == "start"][0][2]
        self.assertTrue(io.needles == [] or all(n in start for n in io.needles))
        needle = "/runs/t2g-20261108T0500-4f2a/gate/loop-linux/"
        self.assertIn(needle, start)                                      # as written: "$HOME"/'backotter-work/...'
        home = os.path.join(_tmp, "home")
        d = os.path.join(home, "x")
        os.makedirs(d, exist_ok=True)
        with open(os.path.join(d, ".exit"), "w") as f:
            f.write("0\n")
        import contextlib
        import io as _io
        buf, saved = _io.StringIO(), os.environ.get("HOME")
        os.environ["HOME"] = home
        try:
            with contextlib.redirect_stdout(buf):
                exec(gate.FETCH_SCRIPT, {"_T2_DATA": json.dumps({"dir": "~/x", "names": [".exit", "none"]})})
        finally:
            os.environ["HOME"] = saved
        self.assertEqual(json.loads(buf.getvalue()), {".exit": "0\n"})

    def fork_env(self, rc, info_date=None, write=True, ans=None, more="", said=None):
        local_calls, sh_calls = [], []

        class IO(FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv and argv[0] == "bash" and argv[1].endswith("fork-tests.sh"):
                    local_calls.append(argv)
                    d = os.path.join(env["BKO_AUDIT_LOCAL"], "fork-tests")
                    if write:
                        os.makedirs(os.path.join(d, "rustic-x"), exist_ok=True)
                        with open(os.path.join(d, "rustic.report"), "w") as f:
                            f.write(fx("fork", "rustic.report"))
                        if info_date:
                            with open(os.path.join(d, "rustic-x", "info.txt"), "w") as f:
                                f.write(f"name=rustic\ndate={info_date}\ncommit={'3' * 40}\n{more}")
                    if said:
                        return rc, said
                    return rc, "cinqcent t2g-20261108T0500-4f2a-cinqcent: failed; see its log" if rc == 2 else "done"
                return 0, ""

            def sh(self, host, cmd, timeout=60, input=None):
                sh_calls.append(cmd)
                return 0, (("over" if rc == 2 else "runs") if ans is None else ans) if "echo over" in cmd else "", ""
        env, _ = env_with(IO(), ["gate:fork:rustic"])
        out = gate.run_forks(env, ["rustic"], 1, {"rustic": "3" * 40, "rustic_core": "2" * 40})
        return out["rustic"], local_calls, sh_calls

    def test_a_fork_rows_wait_is_what_its_job_didnt_take(self):
        """The planner's estimate is wall_s less waits_s (estimates.py, plan.py): the job's own seconds."""
        t = time.time()
        day = time.strftime("%Y-%m-%d %H:%M:%S +0000", time.gmtime(t))
        for rc, more, want in ((0, "seconds=67\n", 958), (1, "seconds=2000\n", 0), (0, "", 0), (2, "seconds=67\n", 0)):
            clock = iter([t, t + 1025])
            with mock.patch.object(gate.time, "time", lambda: next(clock, t + 1025)):
                o = self.fork_env(rc, day, more=more)[0]
            self.assertEqual((o.wall_s, o.waits_s), (1025, want), (rc, more))

    def test_a_fork_job_ended_at_its_limit_says_so(self):
        """Not only its log's place, the last lines of fork-tests.sh."""
        ended = "m@cinqcent.local: RUN-cinqcent was ended at its limit of 90m"
        o = self.fork_env(2, said=f"{ended}\nm@cinqcent.local RUN-cinqcent: failed; see its log in ~/x\n"
                                  "rustic: no complete results on m@cinqcent.local:x\n")[0]
        self.assertEqual((o.verdict, o.still_running, o.fails), ("HARNESS", False, [f"harness: fork-tests.sh exit 2 on cinqcent: {ended}"]))

    def test_wait_tag_takes_no_answer_for_no_answer(self):
        """ssh exit 255 isn't 'the job ended': wait_tag asks again until the host answers."""
        d = tempfile.mkdtemp(prefix="t2-wait-tag-")
        self.addCleanup(shutil.rmtree, d, True)
        ssh = os.path.join(d, "ssh")
        with open(ssh, "w") as f:
            f.write(f'#!/bin/bash\nn=$(cat {d}/n 2>/dev/null); n=$((n + 1)); echo $n > {d}/n\n'
                    f'(( n <= 3 )) && exit 255\necho 7\n')
        os.chmod(ssh, 0o755)
        lib = os.path.join(REPO, "testvm", "audit", "audit-lib.sh")
        script = f'sleep() {{ :; }}; log() {{ :; }}; RWORK=w; SSH=({ssh}); ' \
                 f'eval "$(sed -n "/^wait_tag()/,/^}}/p" {lib})"; wait_tag h t; echo "rc=$?"'
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.stdout.strip(), "rc=7", r.stderr)

    def test_cleanup_is_not_cut_by_the_stops_second_signal(self):
        for f in ("fork-root.sh", "fork-root-core.sh", "fork-race.sh", "holt-test.sh", "loop.sh"):
            text = read_file(os.path.join(REPO, "testvm", "test2", "gate", f))
            body = text[text.index("cleanup() {\n") + len("cleanup() {\n"):]
            self.assertTrue(body.lstrip().startswith("trap '' INT TERM HUP"), f)
            # The handler too: a signal between its exit and cleanup's first line ends the shell.
            self.assertIn("""trap 'trap "" INT TERM HUP; exit 130' INT TERM HUP""", text, f)

    def test_run_all_and_a_stopped_loop_clean_up_too(self):
        text = read_file(os.path.join(REPO, "testvm", "compare", "run-all.sh"))
        self.assertIn("""trap 'trap "" INT TERM HUP; echo "run-all: interrupted\"""", text)
        text = read_file(os.path.join(REPO, "testvm", "test2", "gate", "loop.sh"))
        self.assertIn('[[ -z ${stopped:-} ]] || sudo -n rm -rf --one-file-system /mnt/bko-ram/"$pfx"-*', text)

    def test_fork_tests_gets_the_reserve_of_its_host(self):
        """fork-tests.sh's RESERVE is the layers' reserve on the host it runs on: 6 12 on a big
        host, host_reserve's 6 10 on a small one (12 is over its ceiling's MEM 10.1)."""
        seen = []

        class IO(FakeIO):
            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv and argv[0] == "bash" and argv[1].endswith("fork-tests.sh"):
                    seen.append((argv[4], env["RESERVE"]))
                return 1, ""
        for hosts, want in ((["chopin", "cinqcent"], ("cinqcent", "6 12")), (["chopin", "copland"], ("copland", "6 10"))):
            ctx = Ctx()
            ctx.hosts = hosts
            ctx.facts = {h: facts(h) for h in hosts}
            ctx.facts["chopin"] = facts("chopin", stock=False)
            env, _ = env_with(IO(), ["gate:fork:rustic"], ctx)
            del seen[:]
            o = gate.run_forks(env, ["rustic"], 1, {"rustic": "3" * 40, "rustic_core": "2" * 40})
            self.assertEqual(seen, [want])
            self.assertEqual(o["rustic"].extra["reserve_gib"], [float(x) for x in want[1].split()])
            self.assertEqual(env.host_for("gate:fork:restic"), want[0])   # chopin hasn't the baseline
            self.assertEqual(env.host_for("gate:holt"), hosts_table.tie_first(hosts))   # it needs none

    def test_fork_job_that_may_still_run_keeps_its_tools(self):
        o, _, sh = self.fork_env(2, ans="runs")
        self.assertEqual((o.verdict, o.still_running), ("HARNESS", True))
        self.assertFalse(any("rm -rf" in c for c in sh))
        o, _, sh = self.fork_env(2, ans="")          # the host didn't answer
        self.assertTrue(o.still_running)
        self.assertFalse(any("rm -rf" in c for c in sh))
        o, _, sh = self.fork_env(2, ans="over")
        self.assertFalse(o.still_running)
        self.assertTrue(any("bin-t2g-20261108T0500-4f2a" in c for c in sh))

    def test_fork_tests_that_didnt_finish_is_harness_whatever_report_is_there(self):
        o, calls, _ = self.fork_env(2)
        self.assertEqual(len(calls), 1)
        self.assertEqual(o.verdict, "HARNESS")                            # never a PASS from older results
        self.assertIn("fork-tests.sh exit 2 on cinqcent", o.fails[0])
        self.assertFalse(o.still_running)
        ok, _, _ = self.fork_env(1, time.strftime("%Y-%m-%d %H:%M:%S +0000", time.gmtime()))
        self.assertNotEqual(ok.verdict, "HARNESS")                        # this attempt's results: judged
        self.assertEqual(ok.needs["suite"], "FAIL")                       # (the old report's failure)
        self.assertRegex(ok.start, r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")  # the attempt's own start
        old, _, _ = self.fork_env(1, "2026-11-01 10:00:00 +0100")
        self.assertEqual(old.verdict, "HARNESS")
        self.assertIn("before this attempt", old.fails[0])
        late, _, sh = self.fork_env(124)
        self.assertTrue(late.still_running)                               # its host jobs may still run
        self.assertFalse(any("bin-t2g" in c for c in sh))                 # their tools are left to them
        _, _, sh = self.fork_env(1, time.strftime("%Y-%m-%d %H:%M:%S +0000", time.gmtime()))
        self.assertTrue(any("bin-t2g-20261108T0500-4f2a" in c for c in sh))

    def test_a_row_takes_its_attempts_own_start(self):
        io = FakeIO()
        env, _ = env_with(io, ["gate:fork:restic"])

        def fn(a):
            o = gate.Outcome({"suite": "FAIL" if a == 1 else "PASS"}, ["x"] if a == 1 else [])
            o.start = f"2026-11-08T0{a + 2}:16:40Z"
            return o
        gate.run_one(env, "gate:fork:restic", fn)
        self.assertEqual([x["start"] for x in io.rows], ["2026-11-08T03:16:40Z", "2026-11-08T04:16:40Z"])

    def test_a_cut_down_loop_run_is_no_valid_row(self):
        summary = fx("loop", "summary-linux.json")

        class IO(FakeIO):
            def fetch(self, host, d, names):
                if "log/summary.json" in names:
                    return {"log/summary.json": summary, "info.txt": "linux_fs=xfs\nsparse_fs=default\n"}
                return super().fetch(host, d, names)
        io = IO()
        env, _ = env_with(io, ["gate:loop:linux@chopin"])
        os.environ["T2_LOOP_LINUX_FS"] = "xfs"
        try:
            gate.run_one(env, "gate:loop:linux@chopin", lambda a: gate.run_loop(env, "linux", "chopin", a))
        finally:
            os.environ.pop("T2_LOOP_LINUX_FS", None)
        row = io.rows[0]
        self.assertFalse(row["valid"])
        self.assertIn("a cut-down run (T2_LOOP_LINUX_FS=xfs)", row["note"])
        self.assertEqual(row["meta"]["loop"]["linux_fs"], "xfs")
        self.assertFalse(gate.full_run(row))
        self.assertEqual(row["extra"]["reserve_gib"][0], row["extra"]["peaks"]["reserved_gib"])
        start = [c for c in io.calls if c[0] == "start"][0][2]
        self.assertIn("T2_LOOP_LINUX_FS=xfs", start)
        self.assertRegex(start, r"--prefix bkog05004f2al\b")
        self.assertEqual(gate.loop_prefix("t2g-20261108T0500-4f2a", "sparse", 2), "bkog05004f2as2")

    def test_an_unwritten_row_is_lost(self):
        class IO(FakeIO):
            def script(self, host, script, data, timeout=120):
                if data.get("append"):
                    raise RuntimeError("chopin: script exit 255: ssh: connect timed out")
                return super().script(host, script, data, timeout)
        env, ctx = env_with(IO(), ["gate:bin:abi"])
        r = gate.run_one(env, "gate:bin:abi", lambda a: gate.Outcome({"x": "PASS"}))
        self.assertEqual((r["verdict"], r["class"], r["unwritten"]), ("PASS", "lost", 1))
        self.assertTrue(r["rows"][0].startswith("unwritten"))

    def test_hostio_alive_and_stop(self):
        class H(gate.HostIO):
            def __init__(self, answers):
                self.answers, self.cmds = list(answers), []

            def sh(self, host, cmd, timeout=60, input=None):
                self.cmds.append(cmd)
                return self.answers.pop(0)

            def sleep(self, s):
                pass
        self.assertIs(H([(0, "alive\n", "")]).alive("chopin", 42, "/gate/x/"), True)
        self.assertIs(H([(0, "gone\n", "")]).alive("chopin", 42, "/gate/x/"), False)
        self.assertIsNone(H([(255, "", "ssh: connect to host chopin.local port 22: timed out")]).alive("chopin", 42, "n"))
        h = H([(0, "alive\n", ""), (0, "sent\n", ""), (0, "bash: kill: (-42) - Operation not permitted\nrc=1\n", ""),
               (0, "bash: kill: (-42) - No such process\nrc=1\n", "")])
        self.assertTrue(h.stop("chopin", 42, "/gate/x/"))
        self.assertIn("kill -TERM -- -42", h.cmds[1])
        self.assertIn("ps -o pgid= -p 42", h.cmds[1])                     # only while 42 leads its group
        self.assertFalse(H([(255, "", "")]).stop("chopin", 42, "/gate/x/"))   # no answer: nothing sent
        self.assertFalse(H([]).stop("chopin", 1, "x"))


class HostScript(unittest.TestCase):
    """HOST_SCRIPT measured and appended through this tree's own t2lib, run locally
    (hostrun's host "local"): a gate row as a host writes it, valid against the plan."""

    def test_measure_and_append_locally(self):
        from t2lib import hostrun, ledger
        work = os.path.join(_tmp, "work")
        os.makedirs(os.path.join(work, "bko-bin", "linux"), exist_ok=True)
        for n in ("restic-bko", "rustic-bko"):
            with open(os.path.join(work, "bko-bin", "linux", n), "wb") as f:
                f.write(n.encode())
        with open(os.path.join(work, "bko-bin", "SHA256SUMS"), "w") as f:
            for n in ("restic-bko", "rustic-bko"):
                f.write(f"{keys.sha256_hex(n)} *linux/{n}\n")
        led = os.path.join(_tmp, "hostledger.jsonl")
        env_vars = {"T2_HOST_ROOT": os.path.join(_tmp, "host"), "T2_COPY_ROOT": os.path.join(_tmp, "copy"),
                    "T2_LEDGER": led, "T2_WORK": work, "PYTHONDONTWRITEBYTECODE": "1"}
        cell = "gate:bin:static"
        data = {"test2": os.path.join(REPO, "testvm", "test2"), "measure": [cell], "opts": {"set": "bko-bin"},
                "want": {"sets": ["bko-bin"], "plumbing": [], "host_inputs": []}, "env": env_vars}
        r = hostrun.ssh("local", script=gate.HOST_SCRIPT, data=data, timeout=120)
        self.assertEqual(r.rc, 0, r.errtext[-800:])
        m = json.loads(r.text)["measure"][cell]
        self.assertNotIn("error", m)
        self.assertEqual(m["inputs"]["bin"]["linux/restic-bko"], "sha256:" + keys.sha256_hex("restic-bko"))
        o = gate.Outcome({"linux/restic-bko": "PASS", "linux/rustic-bko": "PASS"})
        o.logs = "local:/tmp/x"

        class E:
            run, word, family, set_name = "t2g-20261108T0500-4f2a", "GateTest2 bin", "gate", "bko-bin"

        row = gate.make_row(E, cell, 1, o, m, "2026-11-08T05:00:00Z", "new", ["no PASS ever"], m["key"])
        data = {"test2": os.path.join(REPO, "testvm", "test2"), "append": [row], "env": env_vars}
        a = hostrun.ssh("local", script=gate.HOST_SCRIPT, data=data, timeout=120)
        self.assertEqual(a.rc, 0, a.errtext[-800:])
        rid, appended = json.loads(a.text)["ids"][0]
        self.assertNotEqual(rid, "error", appended)
        self.assertTrue(appended)
        rows = ledger.read(led).rows
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0]["cell"], cell)
        self.assertTrue(rows[0]["valid"])
        self.assertEqual(rows[0]["key"], m["key"])
        self.assertEqual(ledger.validate(rows[0]), [])
        again = hostrun.ssh("local", script=gate.HOST_SCRIPT, data=data, timeout=120)   # origin: no second row
        self.assertEqual(json.loads(again.text)["ids"][0], [rid, False])

        def rows_of(c, since="", **env):        # (gate.rows_since: one cell's rows, no other's)
            q = {"copy": "~/none", "rows_of": {"cell": c, "since": since}, "env": dict(env_vars, **env)}
            return [json.loads(x)["id"] for x in json.loads(hostrun.ssh("local", script=gate.ROWS_SCRIPT, data=q, timeout=120).text)["lines"]]
        with open(led, "a") as f:
            other = {k: v for k, v in rows[0].items() if k != "c"}
            other.update(cell="gate:bin:abi", id=rid[:-8] + "00000000", origin="other", reasons=[cell])
            f.write(ledger.encode(ledger.complete(other)).decode() + "{torn " + cell + "\n")
        self.assertEqual(rows_of(cell), [rid])
        self.assertEqual((rows_of(cell, rows[0]["t"]), rows_of(cell, "2099")), ([rid], []))
        self.assertEqual(rows_of(cell, T2_LEDGER=os.path.join(_tmp, "none.jsonl")), [])


FAKE_PROXY = r"""#!/bin/bash
# rustup's proxy, faked: +TOOLCHAIN first, else RUSTUP_TOOLCHAIN, else the default.
me=$(basename "$0")
echo "$me $* AUTO=${RUSTUP_AUTO_INSTALL-unset}" >>"$FAKE_LOG"
tc=${RUSTUP_TOOLCHAIN:-$FAKE_DEFAULT}
case ${1:-} in +*) tc=${1#+}; shift ;; esac
case " $FAKE_TCS " in *" $tc "*) ;; *) echo "error: toolchain '$tc' is not installed" >&2; exit 1 ;; esac
[[ ${1:-} == -V ]] && echo "$me $tc (fake 2026-01-01)"
exit 0
"""

HOLT_TOML = """[package]
name = "bko-holt"
version = "0.2.4"
edition = "2024"
rust-version = "%s"

[dependencies]
"""


class HoltTestScript(unittest.TestCase):
    """gate/holt-test.sh's toolchains (2026-12-09, option a): every cargo step on one pinned
    rustup toolchain whatever the host's default, the msrv step on holt/Cargo.toml's
    rust-version, and the refusals (exit 2).  Through --check, which resolves and checks
    them as a run does and prints each step's command (a run needs /mnt/bko-ram)."""

    SCRIPT = os.path.join(REPO, "testvm", "test2", "gate", "holt-test.sh")

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2-holt-test-sh-")
        self.addCleanup(shutil.rmtree, self.d, True)
        self.bin = os.path.join(self.d, "cargo-bin")
        os.makedirs(self.bin)
        for n in ("cargo", "rustc"):
            self.write(os.path.join(self.bin, n), FAKE_PROXY, 0o755)
        self.write(os.path.join(self.bin, "rustup"), "#!/bin/bash\nexit 0\n", 0o755)
        self.holt = self.tree("1.95")
        self.log = os.path.join(self.d, "calls.log")

    def write(self, path, text, mode=0o644):
        with open(path, "w") as f:
            f.write(text)
        os.chmod(path, mode)

    def tree(self, rv, name="holt"):
        h = os.path.join(self.d, name)
        os.makedirs(h, exist_ok=True)
        self.write(os.path.join(h, "Cargo.toml"), HOLT_TOML % rv)
        return h

    def run_check(self, holt=None, cargo=None, tcs="1.95.0 1.94.1", **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("HOLT_", "RUSTUP_", "CARGO"))}
        # The host's own choices, which the pin must override: a default and an override
        # of 1.85.1, a RUSTC of another compiler.
        e.update(CARGO=cargo or os.path.join(self.bin, "cargo"), FAKE_TCS=tcs, FAKE_LOG=self.log,
                 FAKE_DEFAULT="1.85.1", RUSTUP_TOOLCHAIN="1.85.1", RUSTC="/usr/bin/false")
        e.update(env)
        return subprocess.run(["bash", self.SCRIPT, "--check", "--holt", holt or self.holt],
                              capture_output=True, text=True, env=e, timeout=60)

    def test_steps_run_on_the_pinned_toolchains(self):
        r = self.run_check()
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = dict(l.split("=", 1) for l in r.stdout.splitlines() if "=" in l.split(" ")[0])
        self.assertEqual(lines["toolchain"], "1.95.0")              # not the host's default 1.85.1
        self.assertEqual(lines["rustc"], "rustc 1.95.0 (fake 2026-01-01)")
        self.assertEqual(lines["cargo"], "cargo 1.95.0 (fake 2026-01-01)")
        self.assertEqual(lines["msrv_toolchain"], "1.95.0")
        self.assertEqual(lines["msrv_rustc"], "rustc 1.95.0 (fake 2026-01-01)")
        self.assertEqual(lines["rust_version"], "1.95")
        cargo = os.path.join(self.bin, "cargo")
        steps = dict(l.split(": ", 1) for l in r.stdout.splitlines() if ": " in l)
        self.assertEqual(steps["msrv"], f"{cargo} +1.95.0 check --locked --offline --lib --bins")
        self.assertEqual(steps["haiku"], f"{cargo} +1.94.1 check --ignore-rust-version --locked --offline --lib --bins")
        self.assertEqual(steps["cargo-test"], f"{cargo} +1.95.0 test --locked --offline --no-fail-fast -- --skip golden_")
        for n in ("golden-plans", "redact-raw", "redact-corpus"):
            self.assertTrue(steps[n].startswith(f"{cargo} +1.95.0 test --locked --offline --test "), steps[n])
        calls = read_file(self.log).splitlines()
        self.assertTrue(calls and all(c.endswith("AUTO=0") for c in calls), calls)   # never installs one
        self.assertTrue(all(c.split(" ")[1].startswith("+") for c in calls), calls)   # always a named toolchain

    def test_the_pin_follows_HOLT_RUST_TOOLCHAIN(self):
        r = self.run_check(tcs="1.96.0 1.95.0 1.94.1", HOLT_RUST_TOOLCHAIN="1.96.0")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("cargo-test: " + os.path.join(self.bin, "cargo") + " +1.96.0 test", r.stdout)
        # The msrv step stays on holt's rust-version.
        self.assertIn("msrv: " + os.path.join(self.bin, "cargo") + " +1.95.0 check", r.stdout)
        self.assertIn("msrv_rustc=rustc 1.95.0 ", r.stdout)

    def test_a_missing_toolchain_refuses(self):
        for tcs, env, want in (("1.85.1", {}, "no Rust 1.95.0 (HOLT_RUST_TOOLCHAIN)"),
                               ("1.96.0", {"HOLT_RUST_TOOLCHAIN": "1.96.0"}, "no Rust 1.95.0 (HOLT_MSRV_TOOLCHAIN)"),
                               ("1.95.0", {}, "no Rust 1.94.1 (HOLT_HAIKU_TOOLCHAIN)")):
            r = self.run_check(tcs=tcs, **env)
            self.assertEqual(r.returncode, 2, (tcs, r.stdout))
            self.assertIn(want, r.stderr)
            self.assertNotIn("cargo-test:", r.stdout)

    def test_a_cargo_that_is_not_rustups_refuses(self):
        other = os.path.join(self.d, "usr-bin")
        os.makedirs(other)
        self.write(os.path.join(other, "cargo"), "#!/bin/bash\necho \"error: no such command: \\`$1\\`\" >&2; exit 101\n", 0o755)
        r = self.run_check(cargo=os.path.join(other, "cargo"))
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("isn't rustup's proxy", r.stderr)
        # A rustup beside it that hasn't the toolchain: refused too, nothing else used.
        self.write(os.path.join(other, "rustup"), "#!/bin/bash\nexit 0\n", 0o755)
        self.write(os.path.join(other, "rustc"), "#!/bin/bash\necho rustc 1.80.0\n", 0o755)
        r = self.run_check(cargo=os.path.join(other, "cargo"))
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("no Rust 1.95.0", r.stderr)

    def test_the_msrv_toolchain_must_be_holts_rust_version(self):
        r = self.run_check(holt=self.tree("1.96", "holt-196"))
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("the MSRV toolchain 1.95.0 is Rust 1.95, holt/Cargo.toml's rust-version is 1.96", r.stderr)
        r = self.run_check(tcs="1.95.0 1.94.1", HOLT_MSRV_TOOLCHAIN="1.94.1")
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("is Rust 1.94, holt/Cargo.toml's rust-version is 1.95", r.stderr)
        # Both moved together: fine; a patch level in rust-version is read to the minor.
        r = self.run_check(holt=self.tree("1.96.0", "holt-1960"), tcs="1.95.0 1.96.2 1.94.1", HOLT_MSRV_TOOLCHAIN="1.96.2")
        self.assertEqual(r.returncode, 0, r.stderr)
        no = os.path.join(self.d, "holt-none")
        os.makedirs(no)
        self.write(os.path.join(no, "Cargo.toml"), '[package]\nname = "bko-holt"\n\n[lints]\nrust-version = "1.95"\n')
        r = self.run_check(holt=no)
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("no rust-version in", r.stderr)

    def test_the_trees_rust_version_is_the_default_msrv(self):
        """This tree's holt/Cargo.toml (and clippy.toml) against the script's default MSRV
        toolchain: a bump of either alone fails here before it reaches a host."""
        r = self.run_check(holt=os.path.join(REPO, "holt"))
        self.assertEqual(r.returncode, 0, r.stderr)
        rv = re.search(r'^rust-version\s*=\s*"([^"]+)"', read_file(os.path.join(REPO, "holt", "Cargo.toml")), re.M)
        self.assertIn(f"rust_version={rv.group(1)}", r.stdout)
        msrv = re.search(r'^msrv\s*=\s*"([^"]+)"', read_file(os.path.join(REPO, "holt", "clippy.toml")), re.M)
        self.assertEqual(msrv.group(1), rv.group(1))

    def test_every_cargo_step_names_its_toolchain(self):
        text = read_file(self.SCRIPT)
        joined = re.sub(r"\\\n\s*", "", text)                        # continuation lines as one
        steps = [l.strip() for l in joined.splitlines() if re.match(r"\s*step [a-z-]+ ", l)]
        self.assertEqual([l.split()[1] for l in steps], ["msrv", "haiku", "cargo-test", "pinned", "golden-plans", "redact-raw",
                                                          "redact-corpus"])
        self.assertIn('step msrv "$out/msrv.log" "$msrv_tc" "${M[@]}"', steps)
        self.assertIn('step haiku "$out/haiku.log" "$haiku_tc" "${H[@]}"', steps)
        for l in steps[2:]:
            self.assertRegex(l, r'^step \S+ \S+ "\$tc" .*"\$\{C\[@\]\}"', l)
        self.assertIn('C=("$cargo" "+$tc" test --locked --offline)', text)
        self.assertIn('M=("$cargo" "+$msrv_tc" check --locked --offline --lib --bins)', text)
        self.assertIn('tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}', text)
        # The same default as holt-warm's (and build-holt.sh's).
        self.assertIn("TC=${HOLT_RUST_TOOLCHAIN:-1.95.0}", read_file(os.path.join(REPO, "testvm", "holt-warm")))
        self.assertIn("tc=${HOLT_RUST_TOOLCHAIN:-1.95.0}",
                      read_file(os.path.join(REPO, "testvm", "holttest1d", "build-holt.sh")))


class SparseRoomTest(unittest.TestCase):
    """gate:loop:sparse sizes sparse-rt.sh from its own cmp-run.sh reservation, not from what
    df shows the host's other reserved jobs leaving (copland 2026-11-18 06:19: 3.9 GiB free on
    a 10 GiB RAM disk, 2.7 GiB reserved, every row refused "too little room")."""

    def room(self, free_kib, res=None, img=16):
        """sparse-rt.sh's RAM disk room block on its own, df stubbed: (rc, W IMG_GB, stderr)."""
        text = read_file(os.path.join(REPO, "testvm", "compare", "sparse-rt.sh"))
        a = text.index('if [ "$W" != "$DISK_W" ]; then\n    # free:')
        block = text[a:text.index("\nfi\n", a) + 4]
        with tempfile.TemporaryDirectory() as d:
            with open(os.path.join(d, "df"), "w") as f:
                f.write(f"#!/bin/sh\necho 'Filesystem 1024-blocks Used Available Capacity Mounted on'\n"
                        f"echo 'bko-ram 10485760 1 {free_kib} 61% /mnt/bko-ram'\n")
            os.chmod(os.path.join(d, "df"), 0o755)
            e = dict(os.environ, PATH=d + os.pathsep + os.environ["PATH"])
            e.pop("SPARSE_RAM_GIB", None)
            if res is not None:
                e["SPARSE_RAM_GIB"] = res
            script = ('die() { echo "sparse-rt: $*" >&2; exit 2; }\n'
                      f'W=/mnt/bko-ram/p-ext4 DISK_W=/var/tmp/p/ext4 IMG_GB={img}\n{block}echo "$W $IMG_GB"\n')
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env=e, timeout=30)
        return r.returncode, r.stdout.strip(), r.stderr

    def test_a_reserved_run_takes_its_reservation(self):
        rc, out, err = self.room(4159612, "2.7")          # copland 06:19, as it was
        self.assertEqual((rc, out), (0, "/mnt/bko-ram/p-ext4 4"), err)
        self.assertIn("IMG_GB 16 lowered to 4, the room in /mnt/bko-ram (3.9 GiB free less 4, at least 4; "
                      "reserved 2.7 GiB)", err)
        self.assertEqual(self.room(10380000, "6")[:2], (0, "/mnt/bko-ram/p-ext4 5"))     # 9.8 GiB free: 9 - 4
        self.assertEqual(self.room(40 << 20, "20")[:2], (0, "/mnt/bko-ram/p-ext4 16"))   # room: IMG_GB as it is
        self.assertEqual(self.room(40 << 20, "20", 40)[:2], (0, "/mnt/bko-ram/p-ext4 36"))   # 40 - 4

    def test_short_room_goes_to_disk_with_the_figures(self):
        rc, out, err = self.room(2 << 20, "2.7")            # less free than reserved: someone outside the ledger
        self.assertEqual((rc, out), (0, "/var/tmp/p/ext4 16"), err)
        self.assertIn("sparse-rt: on disk: /mnt/bko-ram has 2.0 GiB free, under its reservation 2.7 GiB; "
                      "working in /var/tmp/p/ext4", err)
        rc, out, err = self.room(4159612)                   # no reservation: 8 GiB free, as before, else disk
        self.assertEqual((rc, out), (0, "/var/tmp/p/ext4 16"), err)
        self.assertIn("has 3.9 GiB free, under 8 GiB (no reservation: SPARSE_RAM_GIB unset)", err)
        self.assertEqual(self.room(9 << 20)[:2], (0, "/mnt/bko-ram/p-ext4 5"))
        rc, _, err = self.room(9 << 20, "lots")
        self.assertEqual(rc, 2)
        self.assertIn("SPARSE_RAM_GIB=lots: GiB, a number", err)

    def test_run_all_hands_each_sparse_step_its_share(self):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "work", "vms"))
            os.makedirs(os.path.join(d, "bin", "linux"))
            for t in ("restic", "rustic"):
                with open(os.path.join(d, "bin", "linux", f"{t}-bko"), "w") as f:
                    f.write("x 0.19.1+backotter.7\n")
                with open(os.path.join(d, "bin", "linux", f"{t}-commit"), "w") as f:
                    f.write("a" * 40 + "\n" + ("source digest x\n" if t == "restic" else "rustic_core " + "b" * 40 + "\n"))
            e = {k: v for k, v in os.environ.items()
                 if k not in ("LINUX_FS", "SPARSE_FS", "PORT_BASE", "MAX_GUESTS", "ANY_HOST", "JOBS_CAP", "SPARSE_RAM_GIB")}
            e.update(BKO_WORK=os.path.join(d, "work"), OLD_BIN="none", UNCHECKED_BINARIES="1")

            def dry(**kw):
                r = subprocess.run(["bash", os.path.join(REPO, "testvm", "compare", "run-all.sh"), "--host", "chopin",
                                    "--platforms", "sparse", "--dry-run", os.path.join(d, "bin"), os.path.join(d, "log")],
                                   capture_output=True, text=True, env=dict(e, **kw), timeout=120)
                return r.returncode, r.stdout + r.stderr
            rc, out = dry(SPARSE_RAM_GIB="5.4", SPARSE_JOBS="2")
            self.assertEqual(rc, 0, out[-800:])
            self.assertEqual(out.count("SPARSE_RAM_GIB=2.70 "), 2, out[-1500:])       # xfs and btrfs, 5.4 / 2
            rc, out = dry(SPARSE_RAM_GIB="2.7", SPARSE_JOBS="1")
            self.assertEqual(out.count("SPARSE_RAM_GIB=2.70 "), 2, out[-1500:])
            self.assertNotIn("SPARSE_RAM_GIB", dry()[1])
            rc, out = dry(SPARSE_RAM_GIB="x")
            self.assertNotEqual(rc, 0)
            self.assertIn("SPARSE_RAM_GIB=x: GiB, a number", out)

    def test_loop_hands_down_its_reservation(self):
        text = read_file(os.path.join(REPO, "testvm", "test2", "gate", "loop.sh"))
        self.assertIn('res=$(reserve_gib)\n    [[ -z $res ]] || env+=(SPARSE_RAM_GIB="$res")', text)
        if not os.path.isdir("/proc/self"):
            self.skipTest("reserve_gib reads /proc (Linux)")
        with tempfile.TemporaryDirectory() as d:
            # The row is an ancestor's: bash -c's, two shells up from the function.
            script = (f'eval "$(sed -n "/^reserve_gib()/,/^}}/p" {os.path.join(REPO, "testvm", "test2", "gate", "loop.sh")})"; '
                      f'echo "$$ 2.7 4 - reserve x" >{d}/.reserve; bash -c "$(declare -f reserve_gib); reserve_gib"; '
                      f': >{d}/.reserve; echo "[$(reserve_gib)]"')
            r = subprocess.run(["bash", "-c", script], capture_output=True, text=True, timeout=30,
                               env=dict(os.environ, CMP_LEDGER_DIR=d))
            self.assertEqual(r.stdout.split(), ["2.7", "[]"], r.stderr)

    def test_peaks_from_disk_runs_and_refusals_teach_nothing(self):
        o = gate.loop_outcome(fx_json("loop", "summary-linux.json"), 0, {"ram_peak_kib": "44", "ram_on_disk": "sparse-ext4 sparse-xfs"})
        self.assertIsNone(o.ram_peak_kib)
        self.assertEqual(o.extra["ram_on_disk"], ["sparse-ext4", "sparse-xfs"])
        self.assertNotIn("peaks", o.extra)
        e = {"reserve": [20, 4], "host_reserve": {"small": [6, 4]}, "peak_reserve": True}
        cell = "gate:loop:sparse@copland"
        good = {"cell": cell, "kind": "run", "t": "2026-11-18T03:46:00Z", "ram_peak_kib": 2344608, "verdict": "PASS",
                "counts": {"PASS": 3, "FAIL": 0, "LIMIT": 0}, "meta": {"loop": {"linux_fs": "default", "sparse_fs": "default"}}}
        refused = [dict(good, t=f"2026-11-18T06:{19 + i}:00Z", ram_peak_kib=44, verdict="FAIL",
                        counts={"PASS": 0, "FAIL": 3, "LIMIT": 0}) for i in range(3)]
        self.assertEqual(gate.reserve_for(e, [good] + refused, cell), (2.7, 4.0))       # not 0.3
        self.assertFalse(gate.full_run(refused[0]))
        self.assertTrue(gate.full_run(dict(refused[0], counts={"PASS": 1, "FAIL": 2, "LIMIT": 0})))


if __name__ == "__main__":
    unittest.main()
