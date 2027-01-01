"""The farm, the clock and git as the night's tests need them: nothing here runs or reaches anything."""

import os
import re
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TEST2 = os.path.join(os.path.dirname(os.path.dirname(HERE)), "test2")
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(TEST2, "tests", "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))

from nolib import night, pick   # noqa: E402

COMMIT = "c" * 40
OLD = "b" * 40


def iso(t):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(t))


def row(cell, t, verdict="PASS", run="old", minutes=6, commit=COMMIT, **kw):
    """A ledger row, as t2 writes it, as far as the night reads it."""
    r = {"cell": cell, "kind": "run", "verdict": verdict, "run": run, "start": iso(t), "t": iso(t + 60 * minutes),
         "wall_s": 60 * minutes, "waits_s": 0, "gm": minutes, "commit": commit, "fails": [], "reasons": [], "rule": None,
         "extra": {}, "word": "x", "needs": {}}
    r.update(kw)
    if verdict != "PASS" and not r["fails"]:
        r["fails"] = ["it broke"]
    return r


class Paris(unittest.TestCase):
    def setUp(self):
        self._tz = os.environ.get("TZ")
        os.environ["TZ"] = "CET-1CEST,M3.5.0,M10.5.0/3"
        time.tzset()

    def tearDown(self):
        if self._tz is None:
            del os.environ["TZ"]
        else:
            os.environ["TZ"] = self._tz
        time.tzset()


class Proc:
    """A `t2 batch` that runs for some of the fake clock's time."""

    def __init__(self, ops, bid, end, on_end):
        self.ops, self.bid, self.end, self.on_end, self.returncode, self.termed = ops, bid, end, on_end, None, 0

    def poll(self):
        if self.returncode is None and (self.ops.t >= self.end or self.termed):
            self.returncode = 130 if self.termed else self.on_end()
        return self.returncode

    def terminate(self):
        self.termed += 1


class FakeOps:
    """One farm.  Its batches end as VERDICTS says ({(phase, cell): verdict}), PASS by default."""
    checkout = "/nowhere/wt"

    def __init__(self, root, t):
        self.root, self.t = root, t
        self.guests = [pick.Guest("aa", {"guest:aa": 5, "stic:aa": 5, "holt:aa": 10}, 20, "yes", last={}),
                       pick.Guest("bsd1", {"guest:bsd1": 5, "holt:bsd1": 10}, 20, "yes", bsd=True, enc=True)]
        self.stamp = {h: COMMIT[:7] for h in ("chopin", "cinqcent")}
        self.head, self.calls, self.sent, self.rows = COMMIT, [], [], []
        self.claim_free = lambda: True
        self.claimed = False
        self.refresh_rc = 0
        self.blocks = []
        self.can = {"aa", "bsd1"}
        self.held, self.known = set(), {"aa", "bsd1"}
        self.publish_rc, self.states, self.sums, self.verdicts = {}, {}, {}, {}
        self.minutes = {"try": 20, "update": 30, "boot": 10, "test": 60}
        self.batch_rc, self.hook, self.cut = {}, {}, {}
        self.in_main, self.has_nightotter, self.down = True, True, False
        self.free = {"chopin": 400.0, "cinqcent": 400.0}
        self.procs = []

    # the clock
    def now(self):
        return self.t

    def sleep(self, s):
        self.t += max(s, 1)

    # git
    def git(self, *a, repo=None):
        if a[:1] == ("rev-parse",) and "--verify" in a:
            return (0, COMMIT) if a[-1].startswith(COMMIT[:7]) else (1, "")
        if a[:2] == ("rev-parse", "--abbrev-ref"):
            return 0, "HEAD"
        if a[:1] == ("rev-parse",):
            return 0, self.head
        if a[:1] == ("merge-base",):
            return (0 if self.in_main else 1), ""
        if a[:1] == ("cat-file",):
            return (0 if self.has_nightotter else 1), ""
        if a[:1] == ("rev-list",):
            return 0, "3"
        return 0, ""

    def reexec(self, argv):
        raise AssertionError("re-exec")

    # the farm
    def claim(self, verb):
        self.calls.append(("claim", verb, time.strftime("%H:%M", time.localtime(self.t))))
        if verb == "take":
            if self.claim_free():
                self.claimed = True
                return 0, "taken"
            return 2, "held by mac-main (OtterGrind1)"
        if verb == "refresh":
            return self.refresh_rc, "x"
        if verb == "release":
            self.claimed = False
        return 0, "{}"

    def hosts(self):
        return ["chopin", "cinqcent"]

    def stamps(self, hosts):
        return {h: self.stamp.get(h) for h in hosts}

    def obstacles(self, mine=()):
        return list(self.blocks)

    def world(self, hosts, say):
        return pick.World(self.guests, hosts=[h for h in self.hosts() if self.stamp[h]])

    def updatable(self, hosts):
        return set(self.can)

    def holds(self):
        return set(self.held)

    # t2 batch
    def batch_dir(self, bid):
        return os.path.join(self.root, "batches", bid)

    def batch_state(self, bid):
        return self.states.get(bid)

    def batch_runs(self, bid):
        return [f"run-{bid}"] if bid in self.states else []

    def batch(self, args, log):
        args = list(args)
        resume = args[0] == "resume"
        bid = args[1] if resume else args[args.index("--id") + 1]
        phase = bid.rsplit("-", 1)[1]
        self.calls.append(("batch", phase, args, time.strftime("%H:%M", time.localtime(self.t))))
        if not resume and self.batch_rc.get(phase) == 2:
            self.procs.append(Proc(self, bid, self.t + 30, lambda: 2))
            return self.procs[-1]
        self.states[bid] = "open"
        text = ""
        if not resume:
            with open(args[0]) as f:
                text = f.read()
        cells = []
        for m in re.finditer(r"^t2 (\w+) (update )?(.*?)(?= \w+=|$)", text, re.M):
            fam = {"SticTest2": "stic", "HoltTest2": "holt", "GuestTest2": "guest"}.get(m.group(1))
            cells += [f"{fam}:{g}" for g in m.group(3).split()] if fam else []

        def end():
            self.states[bid] = "done"
            for c in cells:
                v = self.verdicts.get((phase, c), "PASS")
                extra = {"mode": "update" if phase == "update" else "try"}
                if phase == "update":
                    extra.update(merged=v == "PASS", generation_after="g-" + c[6:])
                elif c.startswith("guest:"):
                    extra["generation_before"] = "g-" + c[6:]
                shown = "FAIL" if v == "TO-CLASS" else v
                if v not in ("NOT-RUN",):
                    r = row(c, self.t, shown, f"run-{bid}", extra=extra)
                    if v == "TO-CLASS":
                        r["extra"]["to_class_only"] = True
                        r["needs"] = {"logs": "unmet"}
                    self.rows.append(r)
                self.sums.setdefault(bid, []).append({"cell": c, "verdict": v, "reason": "" if v == "PASS" else "it broke"})
            return 0
        self.procs.append(Proc(self, bid, self.t + 60 * self.minutes[phase], end))
        if phase in self.cut and not resume:            # t2 batch's own stop time came first
            self.procs[-1].end, self.procs[-1].on_end = self.cut[phase], lambda: 130
        if phase in self.hook:
            self.hook.pop(phase)()
        return self.procs[-1]

    def summary(self, bid):
        return self.sums.get(bid, [])

    def ledger(self):
        return list(self.rows)

    # the store
    def store(self, args, timeout, tick=lambda: None):
        self.calls.append(("store", args, time.strftime("%H:%M", time.localtime(self.t))))
        self.t += 60
        tick()
        if args.startswith("list"):
            import json
            return 0, json.dumps({g: [{"version": "v1", "latest": True}] for g in self.known})
        w = args.split()
        return self.publish_rc.get(w[1] if w[0] == "publish" else w[0], 0), "said"

    def facts(self, hosts):
        return {}

    def promoted_holt(self):
        return None

    def free_gb(self, hosts):
        return {h: self.free.get(h) for h in hosts}

    def notify(self, text):
        self.sent.append(text)
        return True, None

    def shutting_down(self):
        return self.down

    # what the tests ask
    def phases(self):
        return [c[1] for c in self.calls if c[0] == "batch"]

    def published(self):
        return [c[1].split()[1] for c in self.calls if c[0] == "store" and c[1].startswith("publish")]


class Base(Paris):
    def setUp(self):
        super().setUp()
        d = tempfile.TemporaryDirectory(prefix="nightotter-")
        self.addCleanup(d.cleanup)
        self.root = d.name
        self.ops = FakeOps(d.name, self.at("2027-01-05 22:00"))

    def at(self, text):
        return time.mktime(time.strptime(text, "%Y-%m-%d %H:%M"))

    def run_night(self, *argv):
        import contextlib
        import io
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = night.cmd_run(list(argv), self.ops)
        self.out = out.getvalue()
        return rc

    def doc(self, name="20270105"):
        return night.read_json(os.path.join(self.root, "nights", name, "night.json"))

    def report(self, name="20270105"):
        with open(os.path.join(self.root, "nights", name, "report.txt")) as f:
            return f.read()
