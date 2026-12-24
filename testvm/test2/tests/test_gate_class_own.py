"""A small host's own failure of a layer one host of its class runs (gate/layers.json's
one_per_class), over test_gate_class.py's world: it stands at any key until a run of that host's
passes (evidence.Evidence.standing), and once the host's rerun has failed too, another host of the class
runs the layer beside it (plan.failed_again).  No host needed."""

import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_gate_class as tgc  # noqa: E402 - its world, its hosts

linux, SMALL = tgc.linux, tgc.SMALL
WAITS, DUE, FAILED = ("class-pending", "changed:host"), ("due", "changed:host"), ("due", "failed")


class OwnFailure(unittest.TestCase):
    """Every small host passed both loops at an older key; the plan is made at today's (now)."""

    setUpClass = classmethod(tgc.Planned.setUpClass.__func__)
    tearDownClass = classmethod(tgc.Planned.tearDownClass.__func__)
    facts = classmethod(tgc.Planned.facts.__func__)
    row, plan, states = tgc.Planned.row, tgc.Planned.plan, tgc.Planned.states

    def at(self, kernel):
        """A plan at a key in between: what failed there."""
        return self.w.plan("GateTest2 rel4 plan", facts=self.facts(kernel), hosts=tgc.HOSTS)

    def ran(self, run, age_h, verdict="FAIL", host="cage", p=None, **kw):
        return dict(self.row(linux(host), age_h, verdict, p=p, **kw), run=run)

    def test_a_failure_at_a_key_in_between_stands_until_the_hosts_own_pass(self):
        """The loops' key changes nearly every day: neither its last PASS's nor today's."""
        mid = self.at("6.15")
        for verdict in ("FAIL", "FLAKY-FAIL"):
            bad = self.ran("t2g-1", 30, verdict, p=mid)
            p = self.plan([bad])
            self.assertEqual(self.states(p), {"cage": FAILED, "copland": WAITS, "czerny": WAITS})   # no run more
            self.assertEqual(p.cell(linux("cage")).reasons,
                             [f"{verdict} after its last PASS, at another key: {bad['id']}; inputs changed since",
                              "for copland, czerny too"])
            # another host's PASS at today's key answers for the third host, never for the one that failed
            other = self.ran("t2g-2", 2, "PASS", "copland")
            self.assertEqual(self.states(self.plan([bad, other])), {"cage": FAILED, "copland": ("current", None),
                                                                    "czerny": ("current", None)})
            own = self.ran("t2g-3", 1, "PASS")
            self.assertEqual(self.states(self.plan([bad, other, own])), {h: ("current", None) for h in SMALL})
        # its own PASS at a key in between answers it too: today's key is any host's again
        late = self.ran("t2g-3", 20, "PASS", p=mid)
        self.assertEqual(self.states(self.plan([bad, late, other])), {h: ("current", None) for h in SMALL})
        # and the other loop's cells keep their own
        self.assertEqual(self.states(self.plan([bad]), "sparse")["cage"][0], "class-pending")

    def test_what_is_no_failure_of_its_own(self):
        mid, other = self.at("6.15"), self.ran("t2g-2", 2, "PASS", "copland")
        for kw in (dict(committed=False, dirty={"testvm/hosts.json": "0" * 64}), dict(valid=False), dict(verdict="HARNESS")):
            kw = dict(dict(verdict="FAIL"), **kw)
            self.assertEqual(self.states(self.plan([self.ran("t2g-1", 30, p=mid, **kw), other]))["cage"], ("current", None), kw)

    def test_a_big_host_looks_at_its_two_keys_only(self):
        """It runs its own share: no other host's PASS ever stands for it."""
        chopin = lambda p, age_h, verdict: self.w.row(p.cell(linux("chopin")), "chopin", verdict, age_h=age_h, plan_=p)  # noqa: E731
        was = chopin(self.was, 72, "PASS")
        pc = self.plan([was, chopin(self.at("6.15"), 30, "FAIL")]).cell(linux("chopin"))
        self.assertEqual((pc.status, pc.rule), DUE)

    def test_a_host_whose_rerun_failed_too_holds_nobody_up(self):
        first, again = self.ran("t2g-1", 9), self.ran("t2g-2", 5)
        self.assertEqual(self.states(self.plan([first])), {"cage": FAILED, "copland": WAITS, "czerny": WAITS})
        # both attempts of one run are one failure
        self.assertEqual(self.states(self.plan([first, dict(again, run="t2g-1")]))["copland"], WAITS)
        p = self.plan([first, again])
        self.assertEqual(self.states(p), {"cage": FAILED, "copland": DUE, "czerny": WAITS})
        self.assertEqual(p.cell(linux("copland")).reasons[-2:], ["beside cage, whose rerun of it failed too", "for czerny too"])
        self.assertEqual(p.cell(linux("czerny")).reasons[0], f"covered if {linux('copland')} passes with no new failure on cage")
        self.assertEqual(p.cell(linux("czerny")).rep, linux("copland"))
        # so the other host's result shows whose failure it is
        ok = self.ran("t2g-3", 2, "PASS", "copland")
        self.assertEqual(self.states(self.plan([first, again, ok])), {"cage": FAILED, "copland": ("current", None), "czerny": ("current", None)})
        third = self.ran("t2g-3", 1)        # (cage failed beside it: that PASS began before, and stands for copland alone)
        self.assertEqual(self.states(self.plan([first, again, ok, third])), {"cage": FAILED, "copland": ("current", None), "czerny": DUE})
        bad = self.ran("t2g-3", 2, host="copland")      # (copland's first failure: the third host waits for its rerun)
        p = self.plan([first, again, bad])
        self.assertEqual(self.states(p), {"cage": FAILED, "copland": FAILED, "czerny": WAITS})
        self.assertEqual(p.cell(linux("czerny")).rep, linux("copland"))

    def test_a_rerun_with_no_result_or_at_another_key_counts(self):
        """What the others wait for is that host's PASS, and the key may change between its runs."""
        beside = {"cage": FAILED, "copland": DUE, "czerny": WAITS}
        self.assertEqual(self.states(self.plan([self.ran("t2g-1", 9), self.ran("t2g-2", 5, "HARNESS")])), beside)
        self.assertEqual(self.states(self.plan([self.ran("t2g-1", 30, p=self.at("6.15")), self.ran("t2g-2", 5)])), beside)
        # no result, then its first failure; or a PASS of its own in between
        waits = dict(beside, copland=WAITS)
        self.assertEqual(self.states(self.plan([self.ran("t2g-1", 9, "HARNESS"), self.ran("t2g-2", 5)])), waits)
        self.assertEqual(self.states(self.plan([self.ran("t2g-1", 30, p=self.at("6.15")), self.ran("t2g-2", 20, "PASS"),
                                                self.ran("t2g-3", 5)])), waits)


if __name__ == "__main__":
    unittest.main()
