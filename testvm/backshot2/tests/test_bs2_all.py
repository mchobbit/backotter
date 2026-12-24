"""BackShot2All (piece A9; bs2lib/allrun.py and bs2's BackShot2All word): its counts
(decision 5), the SKIPPED list by piece from the real corpus, a built source no host
holds SKIPPED rather than an exit, the verdict and the report, the word on the ledger's
rows, and the draws never reading the ledger (fresh).  Nothing here reaches a host:

    python3 -m unittest discover -s testvm/backshot2/tests
"""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import tempfile
import unittest
import sys
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
BS2_DIR = os.path.dirname(HERE)
sys.path.insert(0, BS2_DIR)
from bs2lib import allrun as AR, ledger as L, sources as S  # noqa: E402


def load(name, file):
    loader = importlib.machinery.SourceFileLoader(name, os.path.join(BS2_DIR, file))
    spec = importlib.util.spec_from_loader(name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


B = load("bs2_all_cli", "bs2")
H = load("bs2_all_host", "bs2-host")
HOSTS = ("chopin", "cinqcent", "copland", "cage")
RUN_HOSTS = {h: f"m@{h}.local" for h in HOSTS}


def fake_held(have):
    """A held() that answers HAVE ({host: sources}) and records it as held() does."""
    def held(sources, hosts=None):
        for h in hosts or B.RUN_HOSTS:
            B.LISTED[h] = set(have.get(h, ()))
            B.CEILINGS[h] = (29.0, 23.2) if h in ("chopin", "cinqcent") else (9.0, 10.1)
        return {h: set(have.get(h, ())) & set(sources) for h in hosts or B.RUN_HOSTS}
    return held


class Counts(unittest.TestCase):
    def test_decision_5(self):
        c = AR.counts(B.SOURCES, B.tier2_of, B.ALPINE_SOURCES)
        self.assertEqual({s: c[s] for s in B.ALPINE_SOURCES},
                         {"alpine324": (1000, 200, 0), "alpine324-uefi": (1000, 200, 10),
                          "alpine324-lvm": (1000, 200, 10), "alpine324-luks": (1000, 200, 10)})
        self.assertEqual(sum(c[s][2] for s in B.ALPINE_SOURCES), 30, "BackShot2Alpine's 30 tier 2 cases")
        self.assertEqual(c["guix15"], (1000, 20, 5))
        self.assertEqual(c["guix15-bios"], (1000, 20, 0))
        for s in B.OTHER_SOURCES:
            self.assertEqual(c[s], (1000, 20, 5 if S.uefi(s) else 0), s)

    def test_per_source_counts_reach_the_jobs_the_draws_and_the_sweeps(self):
        n = B.all_counts(list(B.SOURCES))
        with mock.patch.dict(B.COUNTS, {"sweep": AR.T0}):
            jobs = B.jobs_of(list(B.SOURCES), n)
            self.assertEqual(len([j for j in jobs if j[1] == 1]), 4 * 200 + 20 * (len(B.SOURCES) - 4 - len(B.TIER0_SOURCES)))
            self.assertTrue(B.TIER0_SOURCES and set(B.TIER0_SOURCES) <= set(B.SOURCES))
            self.assertEqual([j for j in jobs if j[0] in B.TIER0_SOURCES], [])   # (their tier 0 sweep only)
            self.assertEqual({n[s] for s in B.TIER0_SOURCES}, {0})
            self.assertEqual(len([j for j in jobs if j[0] == "alpine324-uefi" and j[1] == 2]), 10)
            self.assertEqual({B.sweep_n(n, s) for s in B.SOURCES}, {1000})
            c = B.draw_cmd("chopin", ["alpine324-uefi", "debian13"], list(B.SOURCES), n, "bs2all-x")
            self.assertIn("enqueue alpine324-uefi 200 --tier 1 ", c)
            self.assertIn("enqueue alpine324-uefi 10 --tier 2 ", c)
            self.assertIn("enqueue debian13 20 --tier 1 ", c)
            self.assertNotIn("enqueue debian13 5 --tier 2", c, "debian13 is BIOS: no tier 2")
            # (The BSDs through ht1-bsd.sh since 2026-12-20: alpinebsd, UEFI, takes tier 2.)
            c = B.draw_cmd("chopin", ["alpinebsd", "debian13"], list(B.SOURCES), n, "bs2all-x")
            self.assertIn("enqueue alpinebsd 20 --tier 1 ", c)
            self.assertIn("enqueue alpinebsd 5 --tier 2 ", c)
            self.assertEqual(B.tier2_of("alpinebsd", list(B.SOURCES)), 5)
            c = B.draw_cmd("chopin", ["omnios58", "debian13"], list(B.SOURCES), n, "bs2all-x")
            self.assertNotIn("enqueue omnios58", c)   # (tier 0 only: no tier 1 or 2 case)
            # (illumos through ht1-bsd.sh since 2026-12-20: oi2610, its one UEFI source, takes tier 2.)
            c = B.draw_cmd("chopin", ["oi2610", "omnios60"], list(B.SOURCES), n, "bs2all-x")
            self.assertIn("enqueue oi2610 20 --tier 1 ", c)
            self.assertIn("enqueue oi2610 5 --tier 2 ", c)
            self.assertIn("enqueue omnios60 20 --tier 1 ", c)
            self.assertNotIn("enqueue omnios60 5 --tier 2", c, "omnios60 is BIOS: no tier 2")
        # (A plain int n is as before: BackShot2's N, 5 x N tier 0.)
        self.assertEqual(B.sweep_n(200), 1000)
        self.assertEqual(B.n_of(7, "debian13"), 7)
        self.assertEqual((B.n_of(7, "omnios58"), B.sweep_n(7, "omnios58")), (0, 35))   # (BackShot2 omnios58 7)
        self.assertEqual(B.n_of(7, "haiku6"), 7)   # (Haiku's tier 1 is built: ht1-bsd-bs2-haiku.sh)
        self.assertEqual(B.n_of(7, "freebsd15"), 7)   # (the BSDs' tier 1 is built: bs2lib/bsd.py)


class Skipped(unittest.TestCase):
    def test_grouped_by_piece_from_the_real_corpus(self):
        sk = AR.skipped(S.table())
        pieces = [p for p, _ in AR.groups(sk)]
        for p in ("A5", "A8"):
            self.assertIn(p, pieces)
        self.assertNotIn("A6", pieces)   # (Sculpt OS, Haiku's and Redox's tier 1 built)
        self.assertNotIn("A4", pieces)   # (the BSDs' tiers 1 and 2 built 2026-12-20)
        self.assertNotIn("A3", pieces)   # (built 2026-12-17)
        self.assertEqual(pieces, sorted(pieces, key=list(AR.PIECES).index), "in PIECES' order")
        names = {x["name"] for x in sk if "tiers" not in x}
        self.assertEqual(names - {"tier 3"}, {n for n, c in S.skipped().items() if c.piece})
        self.assertEqual({x["name"] for x in sk if "tiers" in x}, set(S.tier0_only()))
        self.assertFalse({x["name"] for x in sk} & set(S.built()), "a built source is never SKIPPED by the table")
        self.assertIn({"name": "tier 3", "piece": "A8", "why": AR.TIER3["why"]}, sk)
        tiers = {p: [x["name"] for x in xs] for p, xs in AR.groups(sk) if "tiers" in xs[0]}
        whole = {p: [x["name"] for x in xs] for p, xs in AR.groups(sk) if "tiers" not in xs[0]}
        self.assertNotIn("A4", tiers)
        self.assertNotIn("A4", whole)   # (freebsd15-geli-ufs: its slot 1 key file at both tiers)
        self.assertIn("omnios58", tiers["A5"])
        self.assertNotIn("A6", tiers)   # (Sculpt OS, Haiku and Redox are built)
        self.assertIn("guix15-luks", whole["later"])
        text = "\n".join(AR.skipped_words(sk))
        self.assertNotIn("SKIPPED (A4", text)
        self.assertIn("tier 3: the Thinkpad tier", text)
        self.assertTrue(AR.best(sk).startswith(f"PARTIAL PASS at best ({AR.sources_skipped(sk)} sources SKIPPED: A8 2, "))
        self.assertIn(f"tiers 1 and 2 of {len(S.tier0_only())} tier-0-only sources SKIPPED: A5 ", AR.best(sk))
        self.assertIn("tier 3 SKIPPED", AR.best(sk))
        self.assertEqual(AR.tiers_skipped(sk), len(S.tier0_only()))
        self.assertEqual(AR.counts(["freebsd15", "debian13"], lambda s, ss: 0, (), ("freebsd15",)),
                         {"freebsd15": (AR.T0, 0, 0), "debian13": (AR.T0, AR.T1, 0)})
        self.assertEqual(AR.best([]), "PASS")

    def test_a_built_source_no_host_holds_is_skipped_not_an_exit(self):
        have = {h: set(B.SOURCES) - {"zorin18"} for h in HOSTS}
        with mock.patch.object(B, "RUN_HOSTS", RUN_HOSTS), mock.patch.dict(B.LISTED, clear=True), \
                mock.patch.dict(B.CEILINGS, clear=True), mock.patch.dict(B.SCRATCH, clear=True):
            fake_held(have)(B.SOURCES)
            run, missing, sk = B.all_layout(have)
            self.assertNotIn("zorin18", run)
            self.assertEqual(len(run), len(B.SOURCES) - 1)
            self.assertEqual(list(missing), ["zorin18"])
            self.assertIn("no vms/zorin18 on chopin, cinqcent, copland, cage", missing["zorin18"])
            z = [x for x in sk if x["name"] == "zorin18"]
            self.assertEqual(z[0]["piece"], "missing")
            self.assertTrue(z[0]["why"].startswith("not on any host in this run (no vms/zorin18 on "))
            # The room, and a host that didn't answer, in words.
            B.LISTED["copland"] = {"zorin18"}
            B.LISTED["cage"] = None
            w = B.missing_why("zorin18")
            self.assertIn("on copland, under its cases' --reserve ", w)
            self.assertIn("copland's cmp-run.sh --ceiling is 9 10.1", w)
            self.assertIn("cage didn't answer", w)

    def test_the_plan_lists_it_and_runs_on(self):
        have = {h: set(B.SOURCES) - {"zorin18"} for h in HOSTS}
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", RUN_HOSTS), mock.patch.object(B, "held", fake_held(have)), \
                mock.patch.dict(B.LISTED, clear=True), mock.patch.dict(B.CEILINGS, clear=True), \
                mock.patch.dict(B.SCRATCH, clear=True), mock.patch.dict(B.COUNTS, {"sweep": AR.T0}), \
                mock.patch.object(B, "rooms_of", lambda so: {h: {"free": 500 << 30, "sources": {}} for h in so}), \
                mock.patch.object(B.RM, "GROW_SAMPLE", 5), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            # (GROW_SAMPLE: the largest cases' room estimated over 5 seeds a source and tier, not
            # 200, which was 40 s of CPU here: test_bs2_lane.py holds that estimate to bs2-host's.)
            B.all_plan()
        t = out.getvalue()
        self.assertIn("SKIPPED (missing: built, but not on any host in this run): 1", t)
        self.assertIn("zorin18: not on any host in this run (no vms/zorin18", t)
        self.assertNotRegex(t, r"(?m)^zorin18 ", "not in the source table")
        self.assertRegex(t, r"(?m)^alpine324-uefi +chopin +1000 +200 +10 ")
        self.assertRegex(t, r"(?m)^debian13 +\S+ +1000 +20 +0 ")
        self.assertIn("then the corpus: ", t)
        self.assertIn("/bkoscratch (bs2lib/space.py", t)
        self.assertRegex(t, r"(?m)^  chopin: peak \+\d+ GiB \(once prepared .*: (OK|REFUSED)")
        # (Both leads hold its sources: a tie, which goes to chopin, the cooler big host
        # (hosts.json's heat), by hosts.tie_key since img-speed.md F13.)
        self.assertIn("then the leftovers set: 9 steps on one disk on chopin", t)
        self.assertRegex(t, r"in all: ~[\d.]+ h est\.")
        self.assertRegex(t, r"(?m)^verdict: PARTIAL PASS at best \(\d+ sources SKIPPED")


class Verdict(unittest.TestCase):
    def test_the_order(self):
        self.assertEqual(AR.verdict(1, ["x"], 3), "FAIL")
        self.assertEqual(AR.verdict(1, [], 0), "FAIL")
        self.assertEqual(AR.verdict(0, ["x"], 3), "INCOMPLETE")
        self.assertEqual(AR.verdict(0, ["x"], 0), "INCOMPLETE")
        self.assertEqual(AR.verdict(0, [], 3), "PARTIAL PASS")
        self.assertEqual(AR.verdict(0, [], 0), "PASS")


def row(source, tier, verdict="PASS", i=0, check=None):
    return {"case": f"{source}-{i:016x}", "source": source, "tier": tier, "verdict": verdict, "check": check,
            "why": [f"FAIL {check}"] if check else []}


class Summary(unittest.TestCase):
    def setUp(self):
        self.m = {"run": "bs2all-20261124-1500", "hosts": ["chopin"],
                  "planned": {"debian13": [3, 2, 0], "ubuntu26-uefi": [3, 1, 1]},
                  "skipped": [dict(AR.TIER3)], "corpus": ["fail-001-x"],
                  "leftovers": {"set": "leftovers", "steps": 2, "host": "chopin"}}
        self.rows = ([row("debian13", 0, i=i) for i in range(5)] + [row("debian13", 1, i=10 + i) for i in range(2)] +
                     [row("ubuntu26-uefi", 0, i=20 + i) for i in range(5)] + [row("ubuntu26-uefi", 1, i=30),
                                                                              row("ubuntu26-uefi", 2, i=31)])
        self.queued = [(1, "debian13-000000000000000a"), (1, "debian13-000000000000000b"), (1, "ubuntu26-uefi-000000000000001e"),
                       (2, "ubuntu26-uefi-000000000000001f")]
        self.corpus = [{"case": "fail-001-x", "source": "alpine324", "tier": 1, "verdict": "PASS"}]
        self.lo = [{"id": "L1-plain", "verdict": "PASS"}, {"id": "L2-lvm", "verdict": "PASS"}]

    def sm(self, **kw):
        a = dict(manifest=self.m, rows=self.rows, queued=self.queued, corpus_rows=self.corpus, leftovers_rows=self.lo)
        a.update(kw)
        return AR.summary(**a)

    def test_all_passed_but_skipped_is_partial(self):
        sm = self.sm()
        self.assertEqual(sm["verdict"], "PARTIAL PASS", sm["incomplete"])
        self.assertEqual(sm["sources"]["debian13"][1], dict(planned=2, PASS=2, FAIL=0, HARNESS=0, INVALID=0, UNSUPPORTED=0))
        self.assertIn("verdict: PARTIAL PASS (PARTIAL PASS at best (0 sources SKIPPED; tier 3 SKIPPED))",
                      "\n".join(AR.words(sm)))

    def test_nothing_skipped_is_pass(self):
        self.assertEqual(self.sm(manifest=dict(self.m, skipped=[]))["verdict"], "PASS")

    def test_a_fail_with_its_check(self):
        rows = self.rows[:-1] + [row("ubuntu26-uefi", 2, "FAIL", i=31, check="the restored disk boots by itself")]
        sm = self.sm(rows=rows)
        self.assertEqual(sm["verdict"], "FAIL")
        self.assertEqual([(f["case"], f["tier"], f["check"]) for f in sm["fails"]],
                         [("ubuntu26-uefi-000000000000001f", 2, "the restored disk boots by itself")])
        self.assertIn("FAIL ubuntu26-uefi-000000000000001f tier 2 (): the restored disk boots by itself", "\n".join(AR.words(sm)))
        self.assertEqual(self.sm(rows=rows, queued=[])["verdict"], "FAIL", "FAIL wins over INCOMPLETE")

    def test_a_queued_case_with_no_row_is_incomplete(self):
        sm = self.sm(rows=self.rows[:-1])
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertTrue(any("1 queued cases have no row yet (ubuntu26-uefi-000000000000001f t2)" in x for x in sm["pending"]))
        self.assertEqual(sm["no_verdict"], [])
        self.assertIn("still to run: ubuntu26-uefi tier 2: 0 of 1", "\n".join(AR.words(sm)))
        self.assertTrue(any(x.startswith("ubuntu26-uefi tier 2: 0 of 1") for x in sm["incomplete"]))

    def test_a_short_tier_0_is_incomplete(self):
        sm = self.sm(rows=self.rows[1:])
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertTrue(any(x.startswith("debian13 tier 0: 4 of 5 cases") for x in sm["incomplete"]))

    def test_harness_and_invalid_are_no_verdict(self):
        for v in ("HARNESS", "INVALID", "UNSUPPORTED"):
            rows = self.rows[:-1] + [row("ubuntu26-uefi", 2, v, i=31)]
            sm = self.sm(rows=rows)
            self.assertEqual(sm["verdict"], "INCOMPLETE", v)
            self.assertEqual(sm["sources"]["ubuntu26-uefi"][2][v], 1)
            self.assertIn(f"ubuntu26-uefi tier 2: 1 {v}", sm["no_verdict"])
            self.assertEqual(sm["pending"], [], "a final non-verdict is not a pending case")
            self.assertIn(f"no verdict (needs a fix or rerun): ubuntu26-uefi tier 2: 1 {v}", "\n".join(AR.words(sm)))

    def test_the_corpus_and_the_leftovers(self):
        sm = self.sm(corpus_rows=[], leftovers_rows=[])
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertIn("the corpus not run (1 cases: bs2 BackShot2All corpus bs2all-20261124-1500)", sm["pending"])
        self.assertIn("the leftovers set not run (2 steps: bs2 BackShot2All leftovers bs2all-20261124-1500)", sm["pending"])
        # A step without a verdict stops the set: no verdict, and the steps after it aren't pending.
        sm = self.sm(leftovers_rows=[{"id": "L1-plain", "verdict": "HARNESS"}])
        self.assertEqual((sm["verdict"], sm["pending"]), ("INCOMPLETE", []))
        self.assertEqual(sm["no_verdict"], ["the leftovers set: L1-plain without a verdict; the set stopped there"])
        sm = self.sm(leftovers_rows=self.lo[:1])
        self.assertEqual(sm["pending"], ["the leftovers set: 1 of 2 steps have a row"])
        sm = self.sm(leftovers_rows=[{"id": "L1-plain", "verdict": "FAIL", "check": "load restore", "case": "L1"}])
        self.assertEqual(sm["verdict"], "FAIL")
        self.assertEqual(sm["fails"][-1]["where"], "leftovers L1-plain")
        sm = self.sm(corpus_rows=[dict(self.corpus[0], verdict="FAIL", check="the deep tree differs")])
        self.assertEqual(sm["verdict"], "FAIL")
        self.assertEqual(sm["fails"][-1]["where"], "corpus")

    def test_an_unanswering_host(self):
        self.assertEqual(self.sm(unread=["cage didn't answer"])["verdict"], "INCOMPLETE")

    def test_one_row_a_case(self):
        rows = self.rows + [row("debian13", 1, "HARNESS", i=10)]   # (the queue's, after: the last wins)
        self.assertEqual(AR.tally(rows)[("debian13", 1)], {"PASS": 1, "HARNESS": 1})

    def test_parse_files(self):
        text = ("@file /tier1.jsonl\n" + json.dumps(row("debian13", 1)) + "\nnot json\n@file /queue.txt\n"
                "1 /bkoscratch/backshot2/runs/R/cases/debian13-0000000000000000.case\n@file -lo/leftovers.jsonl\n")
        f = AR.parse_files(text)
        self.assertEqual(f["/tier1.jsonl"], [row("debian13", 1)])
        self.assertEqual(f["/queue.txt"], [(1, "debian13-0000000000000000")])
        self.assertEqual(f["-lo/leftovers.jsonl"], [])
        self.assertEqual(AR.source_of_case("ubuntu26-uefi-000000000000001f"), "ubuntu26-uefi")
        self.assertIsNone(AR.source_of_case("fail-001-x"))


class Report(unittest.TestCase):
    def test_from_the_hosts(self):
        m = {"run": "bs2all-20261124-1500", "hosts": ["chopin", "cage"], "planned": {"debian13": [1, 1, 0]},
             "skipped": [], "corpus": [], "leftovers": {"steps": 0, "host": None}}
        files = {"chopin": {"-t0/tier0.jsonl": [row("debian13", 0, i=1), row("debian13", 0, i=2)],
                            "/queue.txt": ["1 /x/cases/debian13-0000000000000002.case"]},
                 "cage": {"/tier1.jsonl": [row("debian13", 1, i=2)]}}

        def par(cmds):
            out = {}
            for h, c in cmds.items():
                if "bs2all.json" in c and "@file" not in c:
                    out[h] = (0, json.dumps(m) + "\n", "")
                else:
                    out[h] = (0, "".join(f"@file {f}\n" + "".join((json.dumps(x) if isinstance(x, dict) else x) + "\n"
                                                                  for x in files.get(h, {}).get(f, [])) for f in AR.FILES), "")
            return out
        out = io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", par), contextlib.redirect_stdout(out):
            rc = B.all_report("bs2all-20261124-1500")
            self.assertEqual(list(B.RUN_HOSTS), ["chopin", "cage"], "the manifest's hosts")
        self.assertEqual(rc, 0, out.getvalue())
        self.assertIn("verdict: PASS", out.getvalue())
        self.assertRegex(out.getvalue(), r"(?m)^debian13 +2/2 +1/1 +-$")
        out = io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", par), contextlib.redirect_stdout(out):
            B.all_report("bs2all-20261124-1500", as_json=True)
        self.assertEqual(json.loads(out.getvalue())["verdict"], "PASS")
        self.assertIn('cat /bkoscratch/backshot2/runs/R-t0/tier0.jsonl', B.gather_cmd("R"))

    def test_not_an_all_run(self):
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "par", lambda c: {h: (1, "", "") for h in c}):
            with self.assertRaises(SystemExit) as e:
                B.read_manifest("bs2a-20261124-1500")
        self.assertIn("not a BackShot2All run", str(e.exception))


class Start(unittest.TestCase):
    def test_manifest_and_name(self):
        have = {h: set(B.SOURCES) for h in HOSTS}
        got = {}

        def run_words(sources, n, run, have_=None, manifest=None):
            got.update(sources=sources, n=n, run=run, manifest=manifest)
        out = io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", RUN_HOSTS), mock.patch.object(B, "held", fake_held(have)), \
                mock.patch.object(B, "run_words", run_words), mock.patch.dict(B.LISTED, clear=True), \
                mock.patch.dict(B.CEILINGS, clear=True), mock.patch.dict(B.COUNTS, {"sweep": AR.T0}), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            B.all_start()
        self.assertRegex(got["run"], r"^bs2all-\d{8}-\d{6}$")
        m = got["manifest"]
        self.assertEqual(m["planned"]["alpine324-luks"], [1000, 200, 10])
        self.assertEqual(m["planned"]["kali"], [1000, 20, 5 if S.uefi("kali") else 0])
        self.assertEqual(set(m["planned"]), set(B.SOURCES))
        # (The tie between the leads goes to chopin: hosts.tie_key, img-speed.md F13.)
        self.assertEqual(m["leftovers"], {"set": "leftovers", "steps": 9, "host": "chopin"})
        self.assertEqual(sorted(m["corpus"]), sorted(c[1] for c in B.corpus_cases()))
        self.assertIn("tier 3", [x["name"] for x in m["skipped"]])
        self.assertIn(f"bs2 BackShot2All corpus {got['run']}", out.getvalue())
        self.assertIn(f"bs2 BackShot2All leftovers {got['run']}", out.getvalue())


class Word(unittest.TestCase):
    BINS = {"linux/bko-holt": "sha256:" + "a" * 64, "bs2_plan": "sha256:" + "b" * 64, "linux/rustic-bko": "sha256:" + "c" * 64}

    def rows(self):
        case = {"source": "debian13@gen:x", "edits": [], "target": {}}
        return L.rows("bs2all-20261124-1500", "debian13", "gen:" + "d" * 64, [("debian13-x", case, "PASS", [])], 1, 60, self.BINS)

    def test_the_word_reaches_the_row(self):
        from t2lib import ledger
        with mock.patch.dict(os.environ, {"BS2_WORD": "BackShot2All"}):
            r = self.rows()[0]
            self.assertEqual(r["word"], "BackShot2All")
            self.assertEqual(r["family"], "bs2")
            self.assertEqual(ledger.validate(r), [])
            self.assertIn("BS2_WORD=BackShot2All ", B.reuse_env())
            self.assertIn("BS2_WORD=BackShot2All ", B.light("chopin", "x", "t"))
            with mock.patch.object(B, "ssh", lambda h, c, check=True, capture=False, input=None: got.append(c) or
                                   mock.Mock(returncode=0)):
                got = []
                B.launch("chopin", [("debian13", 1, "/x.case")], [], 20, "bs2all-x")
            self.assertRegex(got[0], r"BS2_WORD=BackShot2All \S+/bs2-host queue bs2all-x")

    def test_a_slimmed_sources_row_validates(self):
        """A slimmed source's generation (img:HEX+slim1, bs2-host generation()) is the guest's
        img:HEX and its recipe beside it: the row validates and names the slimmed source."""
        from t2lib import keys, ledger
        from bs2lib import slim as SL
        case = {"source": "elementary8-luks@img:x", "edits": [], "target": {}}
        img = "img:" + "e" * 64
        r = L.rows("bs2all-x", "elementary8-luks", img + SL.SUFFIX, [("elementary8-luks-x", case, "PASS", [])], 1, 60,
                   self.BINS)[0]
        self.assertEqual(ledger.validate(r), [])
        self.assertEqual(r["inputs"]["guest"], {"elementary8-luks": img, "elementary8-luks#recipe": f"ver:slim{SL.RECIPE}"})
        full = L.rows("bs2all-x", "elementary8-luks", img, [("elementary8-luks-x", case, "PASS", [])], 1, 60, self.BINS)[0]
        self.assertEqual(full["inputs"]["guest"], {"elementary8-luks": img})
        self.assertNotEqual(r["key"], full["key"], "the slimmed source's key isn't the full guest's")
        self.assertFalse(keys.valid_value(img + SL.SUFFIX), "Test2's values are as strict as before")
        # A bad generation still fails validation, slimmed or not.
        bad = L.rows("bs2all-x", "elementary8-luks", "img:xyz+slim1", [("elementary8-luks-x", case, "PASS", [])], 1, 60,
                     self.BINS)[0]
        self.assertTrue(ledger.validate(bad))
        with mock.patch.dict(os.environ, {}):
            os.environ.pop("BS2_WORD", None)
            self.assertEqual(self.rows()[0]["word"], "BackShot2Alpine")
            self.assertNotIn("BS2_WORD", B.reuse_env())


class Fresh(unittest.TestCase):
    def test_the_draws_never_read_the_ledger(self):
        """An All run is fresh: enqueue keeps a case for passing tier 0, whatever the ledger
        says (ledger.done() is never asked)."""
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        a = mock.Mock(source="debian13", n=3, tier=1, start=100000, run="bs2all-x", to=f"{d}/pick.txt")

        def boom(*a, **k):
            raise AssertionError("enqueue read the ledger")
        with mock.patch.object(H, "ROOT", d), mock.patch.object(H, "load_source", lambda s: ("gen:x", S.dump("debian13"))), \
                mock.patch.object(H, "caps_of", lambda: {}), \
                mock.patch.object(H, "tier0_cases", lambda s, g, dp, cs, run: [(n, "PASS", []) for n, _ in cs]), \
                mock.patch.object(H.L, "done", boom), contextlib.redirect_stdout(io.StringIO()):
            H.cmd_enqueue(a)
        with open(f"{d}/pick.txt") as f:
            lines = f.read().splitlines()
        self.assertEqual(len(lines), 3)
        self.assertTrue(all(re.match(r"1 .+/cases/debian13-[0-9a-f]{16}\.case$", x) for x in lines), lines)


class Leftovers(unittest.TestCase):
    M = {"run": "bs2all-20261124-150000", "hosts": ["chopin", "cage"], "planned": {}, "skipped": [], "corpus": [],
         "leftovers": {"set": "leftovers", "steps": 9, "host": "chopin"}}

    def test_a_tier_0_fail_is_the_sets_fail_not_not_run(self):
        t0 = [{"case": "L1-plain-x", "source": "alpine324-uefi", "tier": 0, "verdict": "FAIL",
               "why": ["vda3 ext4: load's mke2fs: blocks_per_group: layout 32768, made 32592"]}]
        sm = AR.summary(self.M, [], [], [], [], leftovers_t0=t0)
        self.assertEqual(sm["verdict"], "FAIL")
        self.assertEqual(sm["fails"][0]["where"], "leftovers tier 0")
        self.assertIn("blocks_per_group", sm["fails"][0]["check"])
        self.assertFalse([x for x in sm["incomplete"] if "not run" in x], sm["incomplete"])
        self.assertIn("-lo-t0/tier0.jsonl", AR.FILES)
        sm = AR.summary(self.M, [], [], [], [], leftovers_t0=[dict(t0[0], verdict="INVALID")])
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertFalse(sm["fails"])

    def test_leftovers_start_passes_the_vars_and_takes_2949(self):
        got = []
        with mock.patch.object(B, "ssh", lambda h, c, check=True, capture=False, input=None: got.append((h, c))), \
                mock.patch.dict(os.environ, {"BS2_WORD": "BackShot2All", "BS2_HOLT": "/x/bko-holt"}), \
                contextlib.redirect_stdout(io.StringIO()):
            B.leftovers_start("chopin", "leftovers", "bs2all-x-lo")
        h, c = got[0]
        self.assertEqual(h, "chopin")
        self.assertRegex(c, r"BS2_HOLT=/x/bko-holt BS2_WORD=BackShot2All PYTHONUNBUFFERED=1 setsid -f \S+/bs2-host "
                            r"leftovers leftovers --run bs2all-x-lo > /bkoscratch/backshot2/logs/bs2all-x-lo.log")

    def test_all_leftovers_on_the_manifests_host_as_run_lo(self):
        got = {}
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", lambda c: {h: (0, json.dumps(self.M), "") for h in c}), \
                mock.patch.object(B, "sync", lambda hs: got.setdefault("sync", hs)), \
                mock.patch.object(B, "leftovers_start", lambda h, name, run: got.update(h=h, name=name, run=run)):
            B.all_leftovers("bs2all-20261124-150000")
        self.assertEqual(got, {"sync": ["chopin"], "h": "chopin", "name": "leftovers", "run": "bs2all-20261124-150000-lo"})
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", lambda c: {h: (0, json.dumps(dict(self.M, leftovers={"steps": 0, "host": None})), "")
                                                        for h in c}):
            with self.assertRaises(SystemExit) as e:
                B.all_leftovers("bs2all-20261124-150000")
        self.assertIn("no host for the leftovers set", str(e.exception))


class Corpus(unittest.TestCase):
    def test_the_name_is_the_rows(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        os.makedirs(f"{d}/cases")
        case = {"source": "alpine324@gen:x", "edits": [], "target": {}}
        for f, c in (("a.case", dict(case, name="fail-009-x")), ("b.case", case)):
            with open(f"{d}/cases/{f}", "w") as fh:
                json.dump(c, fh)
        with mock.patch.object(B, "HERE", d):
            got = B.corpus_cases()
        self.assertEqual(got[0], ("a.case", "fail-009-x", "alpine324"))
        self.assertRegex(got[1][1], r"^alpine324-[0-9a-f]{16}$", "case.name_of(), as bs2-host tier1 names it")
        self.assertEqual(got[1][1], H.C.name_of(case))

    def test_all_corpus_on_the_runs_hosts_as_run_corpus(self):
        cs = B.corpus_cases()
        m = {"run": "bs2all-20261124-150000", "hosts": ["chopin", "cage"], "corpus": [c[1] for c in cs],
             "leftovers": {"host": "chopin"}}
        have = {"chopin": {c[2] for c in cs}, "cage": {"alpine324"}}
        got = {}
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", lambda c: {h: (0, json.dumps(m), "") for h in c}), \
                mock.patch.object(B, "held", lambda ss, hosts=None: {h: have.get(h, set()) & set(ss) for h in B.RUN_HOSTS}), \
                mock.patch.object(B, "corpus", lambda plan, tier, stamp=None, have=None, only=None:
                                  got.update(plan=plan, tier=tier, stamp=stamp, hosts=list(B.RUN_HOSTS), only=only)), \
                contextlib.redirect_stdout(io.StringIO()):
            B.all_corpus("bs2all-20261124-150000")
        self.assertEqual(got, {"plan": False, "tier": 1, "stamp": "bs2all-20261124-150000-corpus",
                               "hosts": ["chopin", "cage"], "only": {c[0] for c in cs}})
        # (and corpus() sends each case to a host of those that holds its source, on a port its tier1 claims: none passed)
        sent = []
        with mock.patch.object(B, "RUN_HOSTS", {"chopin": "m@chopin.local", "cage": "m@cage.local"}), \
                mock.patch.object(B, "sync", lambda hs: None), \
                mock.patch.object(B, "ssh", lambda h, c, check=True, capture=False, input=None: sent.append((h, c))):
            B.corpus(False, 1, stamp="bs2all-x-corpus", have=have, only={cs[0][0]})
        self.assertEqual(len(sent), 1)
        self.assertIn(sent[0][0], [h for h in have if cs[0][2] in have[h]])
        self.assertRegex(sent[0][1], r"tier1 \S+/cases/" + re.escape(cs[0][0]) + r" --tier 1 --run bs2all-x-corpus$")


class Manifest(unittest.TestCase):
    def test_written_to_every_host_then_refused_naming_each(self):
        tried = []

        def ssh(h, c, check=True, capture=False, input=None):
            tried.append(h)
            self.assertFalse(check)
            self.assertEqual(json.loads(input)["run"], "bs2all-x")
            self.assertIn("then echo \"/bkoscratch/backshot2/runs/bs2all-x is there already\"; exit 3", c)
            return mock.Mock(returncode={"cinqcent": 3, "cage": 255}.get(h, 0),
                             stdout="/bkoscratch/backshot2/runs/bs2all-x is there already" if h == "cinqcent" else "",
                             stderr="ssh: connect to host cage port 22: timed out" if h == "cage" else "")
        with mock.patch.object(B, "ssh", ssh):
            with self.assertRaises(SystemExit) as e:
                B.write_manifest({"run": "bs2all-x"}, list(HOSTS), "bs2all-x")
        self.assertEqual(tried, list(HOSTS), "every host tried before failing")
        t = str(e.exception)
        self.assertIn("not written on 2 of 4 hosts", t)
        self.assertIn("cinqcent: exit 3: /bkoscratch/backshot2/runs/bs2all-x is there already", t)
        self.assertIn("cage: exit 255: ssh: connect to host cage port 22: timed out", t)
        tried.clear()
        with mock.patch.object(B, "ssh", lambda h, c, check=True, capture=False, input=None:
                               tried.append(h) or mock.Mock(returncode=0, stdout="", stderr="")):
            B.write_manifest({"run": "bs2all-x"}, list(HOSTS), "bs2all-x")
        self.assertEqual(tried, list(HOSTS))

    def test_run_words_writes_it_to_every_host_in_use_before_any_starts(self):
        ev = []
        parts = {"chopin": [("debian13", 1, 0)], "cage": [("debian13", 1, 1)], "copland": []}
        with mock.patch.object(B, "placement", lambda s, n, have=None: ({"debian13": ["chopin", "cage"]},
                                                                        {"debian13": "chopin"}, parts, {})), \
                mock.patch.object(B, "preflight", lambda hs: ev.append(("preflight", tuple(hs)))), \
                mock.patch.object(B, "sync", lambda hs: ev.append(("sync", tuple(hs)))), \
                mock.patch.object(B, "space_check", lambda sources, n, can, lead, parts, plan=False:
                                  ev.append(("space", tuple(parts), plan))), \
                mock.patch.object(B, "write_manifest", lambda m, hs, run: ev.append(("manifest", tuple(hs), tuple(m["hosts"])))), \
                mock.patch.object(B, "start_hosts", lambda *a: ev.append(("start",)) or {}), \
                contextlib.redirect_stdout(io.StringIO()):
            B.run_words(["debian13"], {"debian13": 20}, "bs2all-x", have={}, manifest={"run": "bs2all-x"})
        self.assertEqual(ev, [("preflight", ("chopin", "cage")), ("sync", ("chopin", "cage")), ("space", ("chopin", "cage"), False),
                              ("manifest", ("chopin", "cage"), ("chopin", "cage")), ("start",)])
        ev.clear()
        with mock.patch.object(B, "placement", lambda s, n, have=None: ({"debian13": ["chopin"]}, {"debian13": "chopin"},
                                                                        {"chopin": [("debian13", 1, 0)]}, {})), \
                mock.patch.object(B, "preflight", lambda hs: None), mock.patch.object(B, "sync", lambda hs: None), \
                mock.patch.object(B, "space_check", lambda *a, **k: {}), \
                mock.patch.object(B, "write_manifest", mock.Mock(side_effect=SystemExit("bs2: not written"))), \
                mock.patch.object(B, "start_hosts", lambda *a: ev.append("start") or {}):
            with self.assertRaises(SystemExit):
                B.run_words(["debian13"], {"debian13": 20}, "bs2all-x", have={}, manifest={"run": "bs2all-x"})
        self.assertEqual(ev, [], "no host started")


class ReportMore(unittest.TestCase):
    def test_a_host_that_doesnt_answer(self):
        m = {"run": "bs2all-x", "hosts": ["chopin", "cage"], "planned": {"debian13": [1, 1, 0]}, "skipped": [],
             "corpus": [], "leftovers": {"steps": 0, "host": None}}
        ok = "".join(f"@file {f}\n" for f in AR.FILES)
        ok = ok.replace("@file -t0/tier0.jsonl\n", "@file -t0/tier0.jsonl\n" + json.dumps(row("debian13", 0, i=1)) + "\n"
                        + json.dumps(row("debian13", 0, i=2)) + "\n")
        ok = ok.replace("@file /tier1.jsonl\n", "@file /tier1.jsonl\n" + json.dumps(row("debian13", 1, i=2)) + "\n")

        def par(cmds):
            if all("@file" not in c for c in cmds.values()):
                return {h: (0, json.dumps(m), "") for h in cmds}
            return {h: (0, ok, "") if h == "chopin" else (255, "", "ssh: connect to host cage port 22: timed out")
                    for h in cmds}
        out = io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", dict(RUN_HOSTS)), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", par), contextlib.redirect_stdout(out):
            rc = B.all_report("bs2all-x")
        self.assertEqual(rc, 1)
        t = out.getvalue()
        self.assertIn("still to run: cage didn't answer (ssh: connect to host cage port 22: timed out): its rows aren't counted", t)
        self.assertIn("verdict: INCOMPLETE", t)

    def test_queue_rows_through_parse_files(self):
        q = {"case": "debian13-000000000000000a", "source": "debian13", "tier": 1, "verdict": "HARNESS",
             "check": "the queue's cmp-run.sh exited 1 with no row from the case", "why": ["exit 1"], "attempt": 0}
        text = ("@file /tier1.jsonl\n@file /tier1-queue.jsonl\n" + json.dumps(q) + "\n@file /tier2-queue.jsonl\n"
                "@file /queue.txt\n1 /r/cases/debian13-000000000000000a.case\n")
        f = AR.parse_files(text)
        self.assertEqual(f["/tier1-queue.jsonl"], [q])
        rows = [r for k in AR.ROW_FILES for r in f.get(k, [])]
        m = {"run": "R", "planned": {"debian13": [0, 1, 0]}, "skipped": [], "corpus": [], "leftovers": {}}
        sm = AR.summary(m, rows, f["/queue.txt"], [], [])
        self.assertEqual(sm["sources"]["debian13"][1]["HARNESS"], 1)
        self.assertEqual(sm["pending"], [], "the queue's row is the case's row: not still to run")
        self.assertEqual(sm["no_verdict"], ["debian13 tier 1: 1 HARNESS"])
        self.assertEqual(sm["verdict"], "INCOMPLETE")


class Distinct(unittest.TestCase):
    """The plan counts cases, each once, as the tally does (review 2026-11-25: seeds often
    draw the same case, debian13's 84, 161, 390 and 982 all debian13-6cf4764145bcbe80, so a
    clean run was INCOMPLETE for good), and only planned cases' rows count."""

    def setUp(self):
        self.m = {"run": "bs2all-x", "hosts": ["chopin"], "planned": {"debian13": [4, 2, 0], "ubuntu26-uefi": [2, 1, 1]},
                  "skipped": [], "corpus": [], "leftovers": {"steps": 0, "host": None}}
        n = lambda s, i: f"{s}-{i:016x}"   # noqa: E731
        # debian13's sweep: 4 seeds, 3 cases (seeds 1 and 2 drew case 1); its tier 1 draw: case 4, and case 1 again
        # (a seed of the draw's that drew a sweep's case).  ubuntu26-uefi: sweep 2 seeds, 2 cases; tier 1 case 7,
        # tier 2 case 8; the tier 2 draw tried 9 and 10 too (they touch the ESP, passed tier 0, weren't queued).
        self.drawn = {"debian13": {"sweep": [n("debian13", 1), n("debian13", 1), n("debian13", 2), n("debian13", 3)],
                                   1: [n("debian13", 4), n("debian13", 1)]},
                      "ubuntu26-uefi": {"sweep": [n("ubuntu26-uefi", 5), n("ubuntu26-uefi", 6)],
                                        1: [n("ubuntu26-uefi", 7)], 2: [n("ubuntu26-uefi", 8)]}}
        self.rows = ([row("debian13", 0, i=i) for i in (1, 1, 2, 3, 4)] + [row("debian13", 1, i=i) for i in (4, 1)] +
                     [row("ubuntu26-uefi", 0, i=i) for i in (5, 6, 7, 8, 9, 10)] +
                     [row("ubuntu26-uefi", 1, i=7), row("ubuntu26-uefi", 2, i=8)])

    def sm(self, rows=None, drawn="x", manifest=None):
        return AR.summary(manifest or self.m, self.rows if rows is None else rows, [], [], [],
                          drawn=self.drawn if drawn == "x" else drawn)

    def test_a_clean_run_with_collisions_passes(self):
        sm = self.sm()
        self.assertEqual(sm["verdict"], "PASS", sm["incomplete"])
        self.assertEqual(sm["sources"]["debian13"][0]["planned"], 4, "cases 1-4: the sweep's 3 and the draw's 4th")
        self.assertEqual(sm["sources"]["debian13"][1]["planned"], 2)
        self.assertEqual(sm["sources"]["ubuntu26-uefi"][0]["planned"], 4)
        self.assertEqual(sm["sources"]["ubuntu26-uefi"][0]["unplanned"], 2, "the tier 2 draw's cases not queued")
        self.assertEqual(self.sm(manifest=dict(self.m, skipped=[dict(AR.TIER3)]))["verdict"], "PARTIAL PASS")
        # Without the leads' lists the manifest's counts stand, as before: the collision leaves it INCOMPLETE.
        self.assertEqual(self.sm(drawn=None)["verdict"], "INCOMPLETE")

    def test_a_real_shortfall_stays_incomplete(self):
        rows = [r for r in self.rows if r != row("debian13", 0, i=3)]
        sm = self.sm(rows=rows)
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertIn("debian13 tier 0: 3 of 4 cases have a row (tier 0: the sweep's and every drawn case's, each once)",
                      sm["pending"])
        rows = [r for r in self.rows if r != row("debian13", 1, i=1)]
        self.assertIn("debian13 tier 1: 1 of 2 cases have a row", self.sm(rows=rows)["pending"])

    def test_the_draws_surplus_hides_no_shortfall(self):
        # ubuntu26-uefi's sweep case 6 has no row; the tier 2 draw's 9 and 10 have: still 3 of 4.
        rows = [r for r in self.rows if r != row("ubuntu26-uefi", 0, i=6)]
        sm = self.sm(rows=rows)
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertIn("ubuntu26-uefi tier 0: 3 of 4 cases have a row (tier 0: the sweep's and every drawn case's, "
                      "each once)", sm["pending"])
        # ... and an unqueued case's no-verdict row still keeps the run from a PASS; its FAIL is a FAIL.
        rows = self.rows + [row("ubuntu26-uefi", 0, "HARNESS", i=10)]
        self.assertIn("ubuntu26-uefi tier 0: 1 HARNESS", self.sm(rows=rows)["no_verdict"])
        rows = self.rows + [row("ubuntu26-uefi", 0, "FAIL", i=10, check="the plan's invariant")]
        self.assertEqual(self.sm(rows=rows)["verdict"], "FAIL")

    def test_a_short_draw_or_sweep_is_no_verdict(self):
        d = dict(self.drawn, debian13={**self.drawn["debian13"], 1: ["debian13-0000000000000004"] * 2})
        sm = self.sm(drawn=d)
        self.assertEqual(sm["verdict"], "INCOMPLETE")
        self.assertIn("debian13 tier 1: its lead drew 1 of 2 cases (each once)", sm["no_verdict"])
        d = dict(self.drawn, debian13=dict(self.drawn["debian13"], sweep=self.drawn["debian13"]["sweep"][:3]))
        self.assertIn("debian13 tier 0: its sweep's plan names 3 of 4 seeds", self.sm(drawn=d)["no_verdict"])

    def test_a_missing_sweep_plan_counts_as_drawn(self):
        d = dict(self.drawn, debian13={1: self.drawn["debian13"][1]})
        sm = self.sm(drawn=d)
        self.assertEqual(sm["sources"]["debian13"][0]["planned"], 6, "the manifest's 4 + 2, no set")
        self.assertEqual(sm["verdict"], "INCOMPLETE")

    def test_drawn_of_and_the_gather(self):
        lines = ["bs2all-x/pick-ubuntu26-uefi-t1.txt:1 /bkoscratch/backshot2/runs/bs2all-x/cases/ubuntu26-uefi-0000000000000007.case",
                 "bs2all-x/pick-ubuntu26-uefi-t2.txt:2 /bkoscratch/backshot2/runs/bs2all-x/cases/ubuntu26-uefi-0000000000000008.case",
                 "bs2all-x-t0/sweep-ubuntu26-uefi.txt:ubuntu26-uefi-0000000000000005", "junk"]
        self.assertEqual(AR.drawn_of(lines), {"ubuntu26-uefi": {1: ["ubuntu26-uefi-0000000000000007"],
                                                                2: ["ubuntu26-uefi-0000000000000008"],
                                                                "sweep": ["ubuntu26-uefi-0000000000000005"]}})
        f = AR.parse_files("@file /queue.txt\n@file /plan\n" + "\n".join(lines) + "\n")
        self.assertEqual(f[AR.PLAN], lines)
        g = B.gather_cmd("bs2all-x")
        self.assertIn('echo "@file /plan"', g)
        self.assertIn("grep -H . bs2all-x/pick-*-t[12].txt bs2all-x-t0/sweep-*.txt", g)

    def test_the_report_reads_the_plan(self):
        m = dict(self.m, planned={"debian13": [4, 2, 0]})
        body = {"-t0/tier0.jsonl": [r for r in self.rows if r["source"] == "debian13" and r["tier"] == 0],
                "/tier1.jsonl": [r for r in self.rows if r["source"] == "debian13" and r["tier"] == 1]}
        plan = ([f"bs2all-x/pick-debian13-t1.txt:1 /r/cases/{c}.case" for c in self.drawn["debian13"][1]] +
                [f"bs2all-x-t0/sweep-debian13.txt:{c}" for c in self.drawn["debian13"]["sweep"]])

        def par(cmds):
            if all("@file" not in c for c in cmds.values()):
                return {h: (0, json.dumps(m), "") for h in cmds}
            text = "".join(f"@file {f}\n" + "".join(json.dumps(x) + "\n" for x in body.get(f, [])) for f in AR.FILES)
            return {h: (0, text + "@file /plan\n" + "\n".join(plan) + "\n", "") for h in cmds}
        out = io.StringIO()
        with mock.patch.object(B, "RUN_HOSTS", {"chopin": "m@chopin.local"}), mock.patch.object(B, "CHOSEN", False), \
                mock.patch.object(B, "par", par), contextlib.redirect_stdout(out):
            rc = B.all_report("bs2all-x")
        self.assertEqual(rc, 0, out.getvalue())
        self.assertRegex(out.getvalue(), r"(?m)^debian13 +4/4 +2/2 +-$")


class EnqueueOnce(unittest.TestCase):
    def test_a_case_drawn_twice_is_queued_once(self):
        """enqueue keeps each case once (the first seed's), and tier 0's it once: one case
        queued twice would run in two slots at once under one name."""
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)
        batches = []

        def t0(s, g, dp, cs, run):
            batches.append([n for n, _ in cs])
            return [(n, "PASS", []) for n, _ in cs]

        def gen(source, g, dump, seed, caps=None, stats=None):   # (seeds draw 3 cases in all, over and over)
            return {"source": f"{source}@{g}", "edits": [], "content": {"seed": seed % 3}}
        for n, want in ((3, 3), (5, 3)):
            batches.clear()
            a = mock.Mock(source="debian13", n=n, tier=1, start=100000, run="bs2all-x", to=f"{d}/pick-{n}.txt")
            with mock.patch.object(H, "ROOT", d), mock.patch.object(H, "load_source", lambda s: ("gen:x", S.dump("debian13"))), \
                    mock.patch.object(H, "caps_of", lambda: {}), mock.patch.object(H, "tier0_cases", t0), \
                    mock.patch.object(H.G, "generate", gen), contextlib.redirect_stdout(io.StringIO()):
                H.cmd_enqueue(a)
            with open(f"{d}/pick-{n}.txt") as f:
                paths = [x.split()[1] for x in f.read().splitlines()]
            self.assertEqual(len(paths), want, "3 distinct cases: never one twice")
            self.assertEqual(len(set(paths)), len(paths))
            tried = [x for b in batches for x in b]
            self.assertEqual(len(tried), len(set(tried)), "no case tier 0'd twice")
            # ... and the report's plan is what was queued: the pick list's cases, each once.
            names = [os.path.basename(p)[:-5] for p in paths]
            self.assertEqual(AR.drawn_of([f"bs2all-x/pick-debian13-t1.txt:1 {p}" for p in paths])["debian13"][1], names)

    def test_the_sweep_writes_its_plan(self):
        d = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, d, ignore_errors=True)

        def gen(source, g, dump, seed, caps=None, stats=None):
            return {"source": f"{source}@{g}", "edits": [], "content": {"seed": seed % 2}}
        a = mock.Mock(source="debian13", n=4, start=0, run="bs2all-x-t0", keep_passes=0)
        seen = []
        with mock.patch.object(H, "ROOT", d), mock.patch.object(H, "load_source", lambda s: ("gen:x", S.dump("debian13"))), \
                mock.patch.object(H, "caps_of", lambda: {}), mock.patch.object(H.G, "generate", gen), \
                mock.patch.object(H, "tier0_cases", lambda *x, **k: seen.append(os.path.exists(
                    f"{d}/runs/bs2all-x-t0/sweep-debian13.txt"))), contextlib.redirect_stdout(io.StringIO()):
            H.cmd_tier0(a)
        self.assertEqual(seen, [True], "written before the sweep runs")
        with open(f"{d}/runs/bs2all-x-t0/sweep-debian13.txt") as f:
            names = f.read().split()
        self.assertEqual(len(names), 4)
        self.assertEqual(len(set(names)), 2)
        self.assertEqual(names[0], names[2])


class Sizes(unittest.TestCase):
    def test_sweep_and_tier2_are_refused(self):
        """Decision 5's sizes are BackShot2All's: --sweep and --tier2 are refused before
        anything reads a host, so no smaller run gives its PASS."""
        for args in (["--sweep", "10"], ["--tier2", "1"], ["--sweep", "10", "--tier2", "1"]):
            for rest in (["plan"], [], ["report", "bs2all-20261124-150000"]):
                with mock.patch.object(sys, "argv", ["bs2", "BackShot2All"] + rest + args), \
                        mock.patch.dict(B.COUNTS, clear=True), mock.patch.dict(os.environ), mock.patch.object(B, "par", None), \
                        mock.patch.object(B, "held_briefly", None):
                    with self.assertRaises(SystemExit) as e:
                        B.main()
                self.assertIn("refused", str(e.exception), (args, rest))
                self.assertIn(" and ".join(a for a in args if a.startswith("--")), str(e.exception))
        # BackShot2 SOURCE... keeps them.
        with mock.patch.object(sys, "argv", ["bs2", "BackShot2", "debian13", "2", "plan", "--sweep", "10"]), \
                mock.patch.dict(B.COUNTS, clear=True), mock.patch.dict(os.environ), mock.patch.object(B, "held", lambda s: {}), \
                mock.patch.object(B, "plan_words", lambda *a: 0), mock.patch.object(B, "space_plan", lambda *a: None):
            B.main()
            self.assertEqual(B.COUNTS["sweep"], 10)


if __name__ == "__main__":
    unittest.main()
