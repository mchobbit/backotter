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

from nolib import Refused, data, night, pick   # noqa: E402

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
        self.deaf = False                      # a TERM takes it long

    def poll(self):
        if self.returncode is None and (self.ops.t >= self.end or (self.termed and not self.deaf)):
            self.returncode = 130 if self.termed else self.on_end()
        return self.returncode

    def terminate(self):
        self.termed += 1


class FakeOps:
    """One farm.  Its batches end as VERDICTS says ({(phase, cell): verdict}), PASS by default.  Its claim, store
    and holds answer as the real ones do:
      standing   the farm's claim, with an owner, a purpose, a start and an end; steal() gives it to another session
      versions   the store: {guest: [version]}.  publish_rc is only what vm-store's exit says; `lands` is whether the
                 version is there afterwards; the latest moves only from a version that vm-update made ("g...")
      held, held_main   the holds of the hosts' commit, and of origin/main
      bad_hosts, refuse what makes t2 refuse an entry: {host: why}, and {(phase, entry id): [why, each time]}
      bad_whole  {host: why}: what makes t2 batch refuse a whole file that has the host, before there is a batch
      outliving  a Proc: a t2 batch that runs on although its night died
      stuck      batches that no collect ends; waits: the unfinished runs t2 would wait for"""
    checkout = "/nowhere/wt"

    def __init__(self, root, t):
        self.root, self.t = root, t
        self.guests = [pick.Guest("aa", {"guest:aa": 5, "stic:aa": 5, "holt:aa": 10}, 20, "yes", last={}),
                       pick.Guest("bsd1", {"guest:bsd1": 5, "holt:bsd1": 10}, 20, "yes", bsd=True, enc=True)]
        self.stamp = {h: COMMIT[:7] for h in ("chopin", "cinqcent")}
        self.head, self.calls, self.sent, self.rows = COMMIT, [], [], []
        self.claim_free = lambda: True
        self.standing, self.answers = None, True
        self.blocks, self.waits, self.stuck = [], [], set()
        self.can = {"aa", "bsd1"}
        self.held, self.held_main, self.holds_ok = set(), set(), True
        self.versions = {g: [self.version("g0")] for g in ("aa", "bsd1")}
        self.store_ok, self.lands, self.publish_s = True, {}, 60
        self.bad_hosts, self.refuse, self.refusals = {}, {}, {}
        self.bad_whole, self.outliving, self.unit, self.units = {}, None, True, []
        self.publish_rc, self.states, self.sums, self.verdicts = {}, {}, {}, {}
        self.minutes = {"try": 20, "update": 30, "boot": 10, "test": 60}
        self.batch_rc, self.hook, self.cut = {}, {}, {}
        self.in_main, self.has_nightotter, self.down = True, True, False
        self.free = {"chopin": 400.0, "cinqcent": 400.0}
        self.procs, self.asked, self.now_at = [], {}, {}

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
    @property
    def claimed(self):
        """True while NightOtter has the farm's claim."""
        c = self.standing
        return bool(c) and c["until"] > self.t and (c["owner"], c["purpose"]) == ("linux-og", "NightOtter")

    def steal(self, purpose="OtterGrind1", owner="linux-og"):
        """The claim as another session has it: one of this machine, unless OWNER says otherwise."""
        self.standing = {"owner": owner, "purpose": purpose, "started": iso(self.t), "until": self.t + 8 * 3600}

    def claim(self, verb, started=None):
        self.calls.append(("claim", verb, time.strftime("%H:%M", time.localtime(self.t))))
        if not self.answers:
            return 3, "no answer", None
        c = self.standing
        live = bool(c) and c["until"] > self.t
        mine = bool(c) and c["owner"] == "linux-og"
        if verb == "take":
            if not self.claim_free():
                return 2, "held by mac-main (OtterGrind1)", None
            if live and (not mine or c["purpose"] != "NightOtter"):
                return 2, f"held for {c['purpose']}", None
            if not live:
                c = self.standing = {"owner": "linux-og", "purpose": "NightOtter", "started": iso(self.t)}
            c["until"] = self.t + 3 * 3600
            return 0, "taken", dict(c)
        if verb == "show":
            return 0, "", dict(c) if live and mine else None
        if not mine or c["purpose"] != "NightOtter" or c["started"] != started or (verb == "refresh" and not live):
            return 2, "not the claim you took", None
        if verb == "refresh":
            c["until"] = self.t + 3 * 3600
            return 0, "refreshed", dict(c)
        self.standing = None
        return 0, "released", None

    def hosts(self):
        return ["chopin", "cinqcent"]

    def stamps(self, hosts):
        return {h: self.stamp.get(h) for h in hosts}

    def obstacles(self, mine=()):
        return list(self.blocks)

    def living(self, mine):
        p = self.outliving
        return p if p is not None and p.bid in mine and p.poll() is None else None

    def in_unit(self):
        return self.unit

    def start_unit(self, unit, args, name, log):
        self.units.append((unit, args, name, log))
        return 0, ""

    def unfinished(self, but=()):
        return [r for r in self.waits if r not in but]

    def world(self, hosts, say):
        held = self.holds()
        for g in self.guests:
            no = data.no_publish(self.store_list(), g.name)
            if g.can_update != "no" and no:
                g.can_update, g.update_why = "no", no
        return pick.World([g for g in self.guests if g.name not in held], out=held, hosts=[h for h in self.hosts() if self.stamp[h]])

    def updatable(self, hosts):
        return set(self.can)

    def holds(self):
        if not self.holds_ok:
            raise Refused("testvm/test2/holds.json of origin/main can't be read")
        return {g: "waits" for g in self.held | self.held_main}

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
        if not resume and self.bad_whole:
            with open(args[0]) as f:
                hosts = re.search(r"^set hosts (.*)$", f.read(), re.M).group(1).split(",")
            bad = [h for h in hosts if h in self.bad_whole]
            if bad:
                with open(log, "a") as f:
                    f.write("".join(f"t2 batch: preflight refuses: {h}: {self.bad_whole[h]}\n" for h in bad)
                            + "t2 batch: preflight refuses: sync first: testvm/sync-hosts.sh x y\n" * 3)
                self.procs.append(Proc(self, bid, self.t + 30, lambda: 2))
                return self.procs[-1]
        self.states[bid] = "open"
        if bid in self.stuck:
            self.procs.append(Proc(self, bid, self.t + 1800, lambda: 130))
            return self.procs[-1]
        text = ""
        if not resume:
            with open(args[0]) as f:
                text = f.read()
        cells = []
        hosts = re.findall(r"^set hosts (.*)$", text, re.M)
        for m in re.finditer(r"^t2 (\w+) (update )?(.*?)((?: \w+=\S+)*)$", text, re.M):
            opts = dict(o.split("=", 1) for o in m.group(4).split())
            bad = [f"{h}: {w}" for h, w in self.bad_hosts.items() if h in (opts.get("hosts") or hosts[0]).split(",")]
            why = ["preflight refuses: " + "; ".join(bad)] if bad else self.refuse.get((phase.rstrip("2"), opts["id"]))
            if why:
                self.refusals.setdefault(bid, {})[opts["id"]] = why.pop(0)
                continue
            fam = {"SticTest2": "stic", "HoltTest2": "holt", "GuestTest2": "guest"}.get(m.group(1))
            cells += [f"{fam}:{g}" for g in m.group(3).split()] if fam else []
        cells = self.asked.setdefault(bid, cells)          # (a resume goes on with the batch's own)
        phase = phase.rstrip("2")

        def end():
            self.states[bid] = "done"
            for i, why in self.refusals.get(bid, {}).items():
                self.sums.setdefault(bid, []).append({"#entry": i, "cell": "-", "verdict": "REFUSED", "reason": why})
            for c in cells:
                v = self.verdicts.get((phase, c), "PASS")
                extra = {"mode": "update" if phase == "update" else "try"}
                if phase == "update":
                    n = sum(1 for r in self.rows if r["cell"] == c and r["extra"].get("merged"))
                    self.now_at[c[6:]] = "g-" + c[6:] + (f"-{n}" if n else "")
                    extra.update(merged=v == "PASS", generation_after=self.now_at[c[6:]])
                elif c.startswith("guest:"):
                    extra["generation_before"] = self.now_at.get(c[6:], "g-" + c[6:])
                shown = "FAIL" if v == "TO-CLASS" else v
                if v not in ("NOT-RUN",):
                    r = row(c, self.t, shown, f"run-{bid}", extra=extra)
                    if v == "TO-CLASS":
                        r["extra"]["to_class_only"] = True
                        r["needs"] = {"logs": "unmet"}
                    self.rows.append(r)
                self.sums.setdefault(bid, []).append({"cell": c, "verdict": v, "reason": "" if v == "PASS" else "it broke"})
            return 1 if bid in self.refusals else 0
        self.procs.append(Proc(self, bid, self.t + 60 * self.minutes[phase], end))
        if phase in self.cut and not resume:            # t2 batch's own stop time came first
            self.procs[-1].end, self.procs[-1].on_end = self.cut[phase], lambda: 130
        if phase in self.hook:
            self.hook.pop(phase)()
        return self.procs[-1]

    def refused(self, bid):
        return dict(self.refusals.get(bid, {}))

    def summary(self, bid):
        return self.sums.get(bid, [])

    def ledger(self):
        return list(self.rows)

    # the store
    def version(self, name, latest=True):
        return {"version": name, "latest": latest, "published": iso(self.t - 30 * 86400)}

    def store_list(self):
        return {g: [dict(v) for v in vs] for g, vs in self.versions.items()} if self.store_ok else None

    def store(self, args, timeout, tick=lambda: None):
        self.calls.append(("store", args, time.strftime("%H:%M", time.localtime(self.t))))
        w = args.split()
        publish = w[0] == "publish"
        rc = self.publish_rc.get(w[1] if publish else w[0], 0)
        took = self.publish_s if publish else 60
        if took > timeout:
            took, rc = timeout, 124
        self.t += took
        if publish and self.lands.get(w[1], rc == 0):
            vs = self.versions.setdefault(w[1], [])
            move = not vs or any(v["latest"] and v["version"].startswith("g") for v in vs)
            if move:
                for v in vs:
                    v["latest"] = False
            vs.append(dict(self.version(data.version_of(w[w.index("--expect-generation") + 1]), move), published=iso(self.t)))
        tick()
        return rc, "said"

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

    def batch_args(self, phase):
        return [c[2] for c in self.ops.calls if c[:2] == ("batch", phase)]

    def batch_text(self, phase, k=-1):
        with open(self.batch_args(phase)[k][0]) as f:
            return f.read()

    def report(self, name="20270105"):
        with open(os.path.join(self.root, "nights", name, "report.txt")) as f:
            return f.read()
