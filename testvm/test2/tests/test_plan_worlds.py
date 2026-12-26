"""The rule for evidence (t2lib/evidence.py; README, "How a plan decides"; script audit issues 36 and 7) over made-up
worlds: random edits (the plumbing's and comments too), rustic-bkos, updated guests and kernels, holds and failed identity
checks (often of a guest that FAILed), FAILs, gate:holt's too, some by hand, from an uncommitted copy or known flakes, cells
that leave no row or one that decides nothing, rows not pulled yet, runs on one host alone, cut off before their derived rows
or resumed, on two hosts that differ or don't; then, with no guest held any more and gate:holt passed, rounds where all that
is due passes.  What must hold:

  1  every input in which a derived row differs from the last PASS has a proof (the edit is known here to change nothing)
     or PASSes that count by the cells that must vouch for it, with that input; and the row says which.  A class mate's is
     at its key of today, and for an input that the cell gained or dropped, by a mate that did so too
  2  no derived row is written over an open FAIL of the cell's own, and no class row is, or stands, over a mate's that had
     the change; a held guest's FAIL is open too, and one at the key of a host that the run leaves out
  3  a platform without a rustic panel is never carried past a new rustic-bko
  4  what is due next is the same with and without the derived rows
  5  when all that is due passes, where the plan has it run, nothing is left due, carried or waiting after 3 rounds
  6  ImgTest2 calls a binary `carried` only when no link of the rows' chain changed it but in its version lines, and lets
     an image by for its bko-rescue only when a run had that one with the image's own bko-holt, but for such lines
  7  where the hosts don't differ, no cell is tied to one
  8  a derived row's plumbing and host versions are ones that the run it stands on had: a cell is current only by a run with
     today's, and canary-verified only when each canary ran with today's plumbing itself
  9  a plan of one host, or with a guest held, writes no row that one of both hosts with none held doesn't, lets no carried
     cell wait and makes none due by a FAIL (of one host: by anything) that isn't there too.  Asked where the hosts have
     the same inputs, and for the waits where the newest results on the host left out had today's

The checks read the rows themselves and never ask evidence.py.  SEEDS are worlds that broke these on f897817a5 or on
703a24048; T2_WORLDS=FIRST:COUNT runs others.  Over the synthetic world of tests/fixtures/p2/world.py; no host."""

import collections
import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import HARD, plan, run, words   # noqa: E402
import world                               # noqa: E402

FAILS = ("FAIL", "FLAKY-FAIL")
B2 = ("stic:freebsd15", "stic:freebsd15-geli", "stic:ghostbsd26-zfs", "stic:hardenedbsd15-zfs")
B3 = ("stic:freebsd15-ufs", "stic:hardenedbsd15", "stic:ghostbsd26")         # (the first is a plumbing canary)
RESCUE = "holt:netbsd11+rescue"
TEXTS = {"holt": "HoltTest2", "stic": "SticTest2 rel4", "b3": "SticTest2 rel4", "guest": "GuestTest2", "img": "ImgTest2"}
CELLS = {"holt": ("holt:omarchy", "holt:nixos2605", "holt:debian12", "holt:mint22", "holt:freebsd15", "holt:freebsd14", "holt:netbsd11",
                  RESCUE), "stic": B2 + ("stic:debian12", "stic:netbsd11"), "b3": B3 + ("stic:debian12", "stic:netbsd11"),
         "guest": ("guest:debian12", "guest:arch"), "img": ("img:netbsd",)}
CLASS = {"stic": B2, "b3": B3}
MENDS = {"holt": ("code", "comment", "version", "hold"), "stic": ("own", "own", "shared", "hold"), "b3": ("own", "own", "shared", "hold")}
EXTRA, COMMON = "testvm/stictest1/freebsd15/extra.sh", "testvm/compare/fsmeta.py"      # a class's shared file, and every check's
SPEC, OWN = "testvm/test2/stic/manifests.json", "testvm/holttest1d/ht1-lib.sh"
GATE = "testvm/test2/gate/layers.json"
LIMITS = "testvm/test2/stic/limits.json"                # (an entry of each guest's own, its input LIMITS#GUEST)
PLUMBING = "testvm/vm-run"
VERSIONS = ("holt/Cargo.toml", "holt/Cargo.lock")
SAME = "the inputs differ between hosts"
SEEDS = (20001, 20031, 20067, 20084, 20097, 20133, 20234, 30026)


def when(r):
    return r["t"], r["id"]


def value(r, k):
    return (r["inputs"].get(k[0]) or {}).get(k[1])


def counted(r):
    return r["valid"] is True and r["committed"] is True


def lasting(r):
    """Whether FAIL R stands at any key: not an uncommitted one, a known flake or one by hand, which stand at their own alone."""
    return counted(r) and r["rule"] != BY_HAND["rule"] and not (r.get("extra") or {}).get("flake")


def unkeyed(r):
    """The plumbing and the host versions that row R has."""
    return {(g, n): x for g in ("plumbing", "soft") for n, x in (r["inputs"].get(g) or {}).items() if ":" not in n or g == "plumbing"}


def changes(a, b):
    """{(group, name): (old, new)} of the hard inputs of rows A and B."""
    names = {(g, n) for r in (a, b) for g in HARD for n in r["inputs"].get(g) or {} if not n.endswith("#digest")}
    return {k: (value(a, k), value(b, k)) for k in names if value(a, k) != value(b, k)}


class Sim:
    """One made-up world: its state, its ledger and what it broke."""

    def __init__(self, w, base, seeds, seed, broke):
        self.w, self.rnd, self.seed, self.broke = w, random.Random(seed), seed, broke
        self.fam = self.rnd.choices(("holt", "stic", "b3", "guest", "img"), (10, 7, 4, 1, 1))[0]
        self.rows, self.late, self.log = list(seeds[self.fam]), [], []      # (LATE: rows that the pull after a run didn't get)
        w.reset(base)
        self.tag, self.gens = {h: "bko" for h in world.HOSTS}, {h: {} for h in world.HOSTS}
        self.fps, self.round, self.holds, self.identity_bad, self.ntag = set(), "c0", {}, {}, 2
        self.kind = {"b3": "stic"}.get(self.fam, self.fam)
        self.kernel, self.queue = dict.fromkeys(world.HOSTS, "6.12.115"), dict.fromkeys(world.HOSTS, "p1")
        self.rescue, self.mates = "i1", CLASS.get(self.fam, ())
        self.alike = self.rnd.random() < .5             # (what changes on one host does on the other too)
        self.rescuer = self.had = ("chopin",) if not self.alike and self.rnd.random() < .6 else world.HOSTS     # (what omarchy wants)
        self.lost = self.rnd.choice((.05, .05, .4))
        self.texts = {f: w.read(f) for f in (EXTRA, COMMON)}
        self.version, self.runs = 4, 0
        self.sem, self.code, self.image = {}, 0, {}     # {bko-holt's value: which code}, {guest's value: which image}
        self.text, self.words = {}, 0                   # {bko-holt's value: that, and which comments}
        self.last = self.rnd.choice(world.HOSTS)        # (what the last rounds take where a cell may run on both)
        self.classes = json.loads(w.read("testvm/test2/classes.json"))
        for f, c in (("stic", self.classes["stic"]["canaries"]), ("holt", dict.fromkeys(self.classes["holt"]["canaries"], ""))):
            self.classes[f]["canaries"] = {g: x for g, x in c.items() if f"{f}:{g}" in CELLS[self.fam]}
        if self.fam == "holt" and self.rnd.random() < .2:
            del self.classes["holt"]["rustic_panel"][self.rnd.choice(("linux", "freebsd"))]
        for r in self.rows:
            self.know(r["inputs"], {})

    def flag(self, rule, what):
        self.broke.setdefault(rule, []).append((self.seed, what, list(self.log)))

    def know(self, inputs, gens):
        """What the values of INPUTS stand for on a host whose guests are GENS: the edits made here say it."""
        for n, x in (inputs.get("bin") or {}).items():
            if n.endswith("/bko-holt"):
                self.sem[x], self.text[x] = self.code, (self.code, self.words)
        self.image.update({x: gens.get(n.split(":")[0], 1) for n, x in (inputs.get("guest") or {}).items() if x.startswith(("gen:", "fp:"))})

    # --- the world ---

    def edit(self, rel, text):
        if self.w.read(rel) != text:
            self.w.edit(rel, text, commit=True)

    def some(self, both):
        """The hosts that an event changes."""
        return world.HOSTS if both or self.alike else (self.rnd.choice(world.HOSTS),)

    def failed(self):
        """The cells whose newest result is a FAIL."""
        return [c for c in CELLS[self.fam] if (self.own(c) or [{}])[-1].get("verdict") in FAILS]

    def event(self, mend=None):
        r, w, e = self.rnd, self.w, mend
        stic = ("shared", "shared", "both", "both", "common", "own", "gen", "fp", "spec", "c1", "c2", "hold", "plumb", "plumb", "kernel")
        holt = ("tag", "tag", "tag1", "tag1", "version", "comment", "code", "gen", "fp", "hold", "hold", "plumb", "kernel", "rescue", "uefi")
        e = e or r.choice({"holt": holt, "stic": stic, "b3": stic, "guest": ("gen",), "img": ("gen",)}[self.fam])
        guests = [c.split(":")[1] for c in CELLS[self.fam] if c != RESCUE]
        if e in ("tag", "tag1"):
            self.ntag += 1
            for h in self.some(e == "tag"):
                self.tag[h] = f"bko{self.ntag}"
        elif e == "version":
            self.version += 1
            for f in VERSIONS:
                self.edit(f, w.read(f).replace(f"0.2.{self.version - 1}", f"0.2.{self.version}"))
        elif e == "comment":
            self.words += 1         # (main.rs: a file that rustcode.py can read, so carry:same-code)
            self.edit("holt/src/main.rs", w.read("holt/src/main.rs") + f"// c{self.words}\n")
        elif e == "code":
            self.code += 1
            self.edit("holt/src/load/commands.rs", w.read("holt/src/load/commands.rs") + f"fn c{self.code}() {{}}\n")
            self.edit("holt/tests/corpus/mint22/plan.txt", f"# plan {self.code}\n")
        elif e == "gen":
            g, n = r.choice(guests), r.randrange(2, 9**6)
            for h in self.some(r.random() < .4):
                self.gens[h][g] = n
        elif e == "fp":
            self.fps.add(r.choice(guests))
        elif e == "hold":
            bad = [g for g in guests if f"{self.kind}:{g}" in self.failed()] if mend or r.random() < .7 else []        # (for its FAIL)
            self.holds, self.identity_bad = [({}, {}), ({r.choice(bad or guests): "broken"}, {}), ({}, {r.choice(bad or guests): "broken"})][
                r.choice((1, 1, 2) if mend else (0, 0, 1, 1, 1, 1, 2))]
        elif e == "common":
            self.edit(COMMON, r.choice((self.texts[COMMON], "# f1\n", "# f2\n")))
        elif e in ("shared", "own", "both"):
            if e != "own":
                self.edit(EXTRA, r.choice((self.texts[EXTRA], "# s1\n", "# s2\n")))
            if e == "shared":
                return self.log.append(e)
            g = r.choice(mend and [c for c in self.mates if c in self.failed()] or self.mates)[5:]
            if r.random() < .5:
                self.edit(LIMITS, json.dumps(dict(json.loads(w.read(LIMITS)), **{g: {"fsmeta": f"at most {r.randrange(9**9)}"}})))
            else:
                self.edit(f"testvm/stictest1/{g}/check.sh", w.read(f"testvm/stictest1/{g}/check.sh") + "# e\n")
        elif e == "spec":
            doc = json.loads(w.read(SPEC))
            has = r.sample(self.mates, r.randrange(len(self.mates)))
            for c in self.mates:
                files = [x for x in doc["entries"][c[5:]]["harness"] if x != OWN]
                doc["entries"][c[5:]]["harness"] = files + [OWN] * (c in has)
            self.edit(SPEC, json.dumps(doc))
        elif e == "plumb":
            if r.random() < .7:
                self.edit(PLUMBING, r.choice(("# q1\n", "# q2\n", "# q3\n")))
            else:           # (a host's own copy of it: not every host is synced at once)
                self.queue.update(dict.fromkeys(self.some(False), r.choice(("p1", "p2"))))
        elif e == "kernel":
            self.ntag += 1
            for h in self.some(r.random() < .4):
                self.kernel[h] = f"6.13.{self.ntag}"
        elif e == "uefi":
            self.rescuer = r.choice((self.had, ("chopin",) if not self.alike else self.had))
        elif e == "rescue":
            self.rescue = r.choice(("i1", "i2"))
        else:
            self.round = e
        self.log.append(e)

    def facts(self):
        """Each host's facts, and what each of its guests' identities is."""
        w, out = self.w, {}
        for h in world.HOSTS:
            gens = self.gens[h]
            fps = {g: w.fp(gens.get(g, 1), *[f"{gens.get(g, 1)}"] * 3) for g in self.fps}
            kw = {"images": w.images(f"i{gens.get('netbsd', 1) % 2 + 1}")} if self.fam == "img" else {}
            out[h] = w.facts(rustic_tag=self.tag[h], gens=gens, fps=fps, round_commits=w.forks[self.round], kernel=self.kernel[h],
                             plumb=self.queue[h], rescue=self.rescue, round_tag="r" + self.round, uefi_rescuer=self.rescuer, **kw)[h]
        return out

    def ctx(self, rows, facts, free=False):
        return self.w.ctx(rows, facts=facts, hosts=tuple(facts), universe=CELLS[self.fam], heads=self.w.forks["c0"], drive=DRIVE,
                          classes=json.loads(json.dumps(self.classes)), **{} if free else {"holds": self.holds, "identity_bad": self.identity_bad})

    def plan(self, rows, facts, free=False):
        """(A plan over ROWS and FACTS, its ctx, its word); FREE: with no guest held or of another identity."""
        ctx = self.ctx(rows, facts, free)
        self.w.last_facts = facts
        wd = words.parse(TEXTS[self.fam].split(), KNOWN)
        return plan.make(wd, ctx), ctx, wd

    def gate(self):
        """gate:holt runs at this tree."""
        ctx = self.w.ctx(universe=("gate:holt",), heads=self.w.forks["c0"], drive=DRIVE)
        gp = plan.make(words.parse(["GateTest2"], KNOWN), ctx)
        self.w.last_facts = ctx.facts
        kw = {} if self.rnd.random() < .85 else UNCOMMITTED
        self.rows.append(self.w.row(gp.cell("gate:holt"), self.rnd.choice(world.HOSTS), verdict="PASS" if self.rnd.random() < .7 else "FAIL",
                                    extra={"plan_diff": {}}, plan_=gp, **kw))
        self.rows[-1]["code"] = self.holt()

    def holt(self):
        """What is in holt/ now."""
        return self.code, self.words, self.version

    # --- a run ---

    def go(self, passes=False, hosts=(), only=()):
        """A run over the ledger, on HOSTS (none: by chance on both), by random results or all PASS, ONLY of these cells if
        there are any, and its derived rows, checked."""
        r, farm = self.rnd, self.facts()
        hosts = hosts or (world.HOSTS if r.random() < .75 else (r.choice(world.HOSTS),))
        facts = {h: farm[h] for h in hosts}
        self.rows += self.late
        self.late = []
        p, ctx, wd = self.plan(self.rows, facts)
        part = len(facts) == 1 or self.holds or self.identity_bad
        whole = self.plan(self.rows, farm, free=True)[0] if part else p
        self.now = {c.cell: {h: x.key for h, x in c.res.items()} for c in whole.cells}
        for c in p.cells:
            for h, res in c.res.items():
                self.know(res.inputs, self.gens[h])
        differ = len({json.dumps([self.tag[h], self.gens[h]], sort_keys=True) for h in facts}) > 1
        done, res = [], []
        for c in p.due():
            if not differ and any(SAME in x for x in c.reasons):
                self.flag("7 a cell tied to a host though both have the same inputs", c.cell)
            hs = sorted(c.keys)
            h = c.host if c.host != "any" else r.choice(hs) if not passes else self.last if self.last in hs else hs[0]
            x = r.random()
            v, kw = (None, {}) if only and c.cell not in only else \
                ("PASS", {}) if passes or x < .78 - self.lost else (r.choice((None, "HARNESS", "LOST")), {}) if x < .78 else \
                ("PASS", UNCOMMITTED) if x < .84 else (r.choice(FAILS[:1] * 3 + FAILS[1:]), r.choice(({}, {}, {}, UNCOMMITTED, FLAKE)))
            if v is None:
                res.append({"cell": c.cell, "verdict": None, "rows": [], "outcome": "lost"})
                continue
            ex = {"try_ran": True} if self.fam == "guest" else dict(kw.get("extra", {}))
            if self.fam == "img":
                ex = {"panel": {"needed": True, "guests": ["netbsd11"], "result": "pass" if passes or v in FAILS or r.random() < .4 else "owed"}}
            row = self.w.row(c, h, verdict=v, plan_=p, **dict(kw, extra=ex))
            done.append(row)
            res.append({"cell": c.cell, "verdict": v, "rows": [row["id"]], "attempt": 1})
        before, notes = list(self.rows), []
        # (a host that the pull after the run couldn't reach: one with a FAIL says more)
        unpulled = r.choice([x["host"] for x in done if x["verdict"] in FAILS] or [None]) if not passes and r.random() < .4 else None
        self.late = [x for x in done if x["host"] == unpulled]
        self.rows += [x for x in done if x["host"] != unpulled]
        out = []
        try:
            if r.random() < .25:        # (interrupted and resumed, with the rows it had by then: often all of them)
                known = self.rows if r.random() < .5 else before + [x for x in done[:len(done) // 2] if x not in self.late]
                p = run.adopt_inputs(run.plan_from_json(json.loads(json.dumps(p.to_json())), wd), self.plan(known, facts)[0])
            self.runs += 1
            out = run.derived_rows(p, f"t2x-20261109T0001-{self.runs:04x}", wd, ctx, {"cells": res, "stops": []} if res else None, self.rows,
                                   notes=notes)
        except Exception as e:   # noqa: BLE001 - a run that can't write its rows can't end, nor be resumed
            self.flag("0 the run can't write its derived rows", repr(e))
        self.w.derived(out)
        self.check(p, out)
        due = [{c.cell for c in self.plan(self.rows + x, facts)[0].due() if c.rule != "stale:beside"} for x in ([], out)] if out else [0, 0]
        if due[0] != due[1]:
            self.flag("4 what is due depends on the derived rows", (sorted(due[0] - due[1]), sorted(due[1] - due[0])))
        if passes or r.random() < .7:
            self.rows += out
        self.log.append("run" + (" on " + min(facts) if len(facts) == 1 else ""))
        late, self.late = self.late, []         # (a later plan can't know of these)
        one, all_ = self.beside(facts if part else {h: farm[h] for h in (r.choice(world.HOSTS),)}, farm)
        self.standing(one if part else all_)
        if self.fam == "holt":
            self.rescued(facts)
        self.late = late
        if not passes and r.random() < .2:      # (HoltTest1 or SticTest1, by hand)
            c = r.choice([c for c in p.cells if c.res] or [None])
            if c is not None:
                h = r.choice(sorted(c.res))
                self.rows.append(self.w.row(c, h, verdict=r.choice(("PASS",) + FAILS[:1] * 2), plan_=p, **BY_HAND))
                self.log.append(f"{c.cell} by hand")

    def live(self):
        rnd = self.rnd
        for _ in range(rnd.randint(1, 4)):
            for _ in range(rnd.randint(1, 3)):
                self.event()
            if self.fam == "holt" and rnd.random() < .6:
                self.gate()
            self.go()
            if self.fam in MENDS and rnd.random() < .5:     # (what FAILed is held, or mended and passes on one host, at times by itself)
                e = rnd.choice(MENDS[self.fam])
                self.event(e)
                if self.fam == "holt":
                    self.gate()
                self.go(passes=True, hosts=e != "hold" and (rnd.choice(world.HOSTS),), only=self.failed() if e != "hold" and rnd.random() < .5 else ())
                if rnd.random() < .3:
                    self.go(passes=True)
        self.holds, self.identity_bad, self.rescuer = {}, {}, self.had
        if self.fam == "holt":
            self.gate()
            self.rows[-1].update({"committed": True, "dirty": None, "verdict": "PASS", "class": "pass"})
        # (one host alone first, at times: there rows may wait for the other)
        for hosts, waits in ((world.HOSTS[rnd.randrange(2):][:1], ()), (world.HOSTS, ("carried", "class-pending")))[rnd.random() < .7:]:
            for _ in range(3):
                self.go(passes=True, hosts=hosts)
                left = [c for c in self.plan(self.rows, {h: f for h, f in self.facts().items() if h in hosts})[0].cells
                        if c.status in ("due",) + waits]
                if not left:
                    break
            else:
                self.flag("5 all passes, and a cell is due for ever" if any(c.status == "due" for c in left) else
                          "5 all passes, and rows wait for ever", (hosts, [(c.cell, c.status, c.rule) for c in left]))
        if self.fam == "holt":
            self.chains()

    # --- what must hold ---

    def own(self, cell):
        """CELL's runs that passed or failed, also those of LATE."""
        return sorted((r for r in self.rows + self.late if r["cell"] == cell and r["kind"] == "run"
                       and r["verdict"] in ("PASS",) + FAILS), key=when)

    def images(self, r, guest):
        """Which image of GUEST row R ran, whatever it is known by there."""
        return {self.image[x] for n, x in r["inputs"]["guest"].items() if n.startswith(guest + ":") and x in self.image}

    def fails_of(self, cell):
        """CELL's own FAILs that nothing answered, by its keys now on both hosts, its guest held or not: the newest result at
        one of them; else one that lasts since its last PASS, but for one whose host has the inputs again with which CELL
        passed before, or any at the key of the PASS it has."""
        keys, runs, newest = self.now[cell], self.own(cell), {}
        own = [r for r in runs if counted(r)]
        for r in runs:
            if r["verdict"] in FAILS or counted(r):
                newest[r["key"]] = r
            elif newest.get(r["key"], {}).get("verdict") in FAILS and not counted(newest[r["key"]]):    # (an uncommitted PASS after one)
                del newest[r["key"]]
        here = [newest[k] for k in set(keys.values()) if k in newest and newest[k]["verdict"] in FAILS]
        if here:
            return here
        since = own[max([i for i, r in enumerate(own) if r["verdict"] == "PASS"], default=-1) + 1:]
        since = [r for r in since if lasting(r) and keys.get(r["host"]) not in newest]
        P = max((r for r in self.rows if r["cell"] == cell and r["verdict"] == "PASS" and counted(r)), key=when, default=None)
        if P is not None and not since and not set(keys.values()) & set(newest):
            since = [r for k, r in newest.items() if k == P["key"] and r["verdict"] in FAILS and when(r) > when(P)]
        return since

    def vouches(self, cell, k, new):
        """Why CELL doesn't stand for the value NEW of input K, or None."""
        ok = [r for r in self.own(cell) if r["verdict"] == "PASS" and counted(r) and value(r, k) == new]
        return f"{cell} has FAILed" if self.fails_of(cell) else None if ok else f"{cell} hasn't passed with it"

    def ran(self, r):
        """The run by which row R has its PASS."""
        ids = {x["id"]: x for x in self.rows}
        while r["kind"] != "run":
            r = ids[r["via"]]
        return r

    def check(self, p, out):
        ids = {r["id"]: r for r in self.rows}
        panels = self.classes["holt"]["rustic_panel"]
        for r in out:
            cell, pc = r["cell"], p.cell(r["cell"])
            last = max((when(x) for x in self.own(cell) if x["verdict"] == "PASS" and counted(x)), default=("", ""))
            if any(f["key"] in (*pc.keys.values(), pc.last_pass["key"]) or lasting(f) and when(f) > last for f in self.fails_of(cell)):
                self.flag("2 a derived row over the cell's own FAIL", cell)
            old = ids[pc.last_pass["id"]]
            moved = changes(old, r)
            via = ids[r["via"]]
            if unkeyed(r) != unkeyed(self.ran(via)):
                self.flag("8 a derived row's plumbing or host versions aren't its run's", (cell, r["rule"]))
            for k, (a, b) in moved.items():
                (g, n), why, by = k, None, "a proof"
                if g == "guest":
                    was, now = (self.images(x, n.split(":")[0]) for x in (old, r))
                    why = None if len(was) == 1 and was == now else "another image"
                elif r["kind"] == "class":
                    by = "a mate's PASS"
                    if value(via, k) != b or not counted(via) or via["key"] not in p.cell(via["cell"]).keys.values():
                        why = f"{via['cell']}'s PASS isn't one with it at its key of today"
                    elif (a is None) != (b is None) and not any((value(x, k) is None) == (a is None) for x in self.own(via["cell"])
                                                                if x["verdict"] == "PASS" and counted(x) and when(x) < when(via)):
                        why = f"{via['cell']} never made that change"
                elif n.endswith("/rustic-bko") and self.fam == "holt":
                    panel, by = panels.get(n.split("/")[0]), "the rustic panel's PASS"
                    if not panel:
                        self.flag("3 carried on a platform without a rustic panel", (cell, n))
                    why = next((x for x in (self.vouches(f"holt:{q}", k, b) for q in panel or ()) if x), None)
                elif n.endswith("/bko-holt"):
                    if self.sem[a] != self.sem[b]:
                        by = "gate:holt's PASS"
                        gate = [x for x in self.own("gate:holt") if x["code"] == self.holt() and (counted(x) or x["verdict"] in FAILS)]
                        why = None if gate and gate[-1]["verdict"] == "PASS" and cell != "holt:mint22" else "gate:holt hasn't passed at that code"
                elif g != "bin":
                    why = "nothing carries it"
                if why:
                    self.flag(f"1 a derived row without {by}", (cell, r["rule"], f"{g}:{n}", why))
            said = {x for e in (r.get("extra") or {}).get("evidence") or () for x in e["inputs"] if not x.endswith("#digest")}
            if said != {f"{g}:{n}" for g, n in moved}:
                self.flag("1 a derived row that doesn't say what stood for each input", (cell, sorted(said)))
            if r["kind"] == "class":
                self.no_mate_failed(r, moved)

    def no_mate_failed(self, r, moved, rows="a class row"):
        for m in self.mates:
            for f in self.fails_of(m) if m != r["cell"] else ():
                if all(value(f, k) in (None, a, b) for k, (a, b) in moved.items()) and any(
                        value(f, k) == b and any(value(x, k) != b for x in self.own(m) if x["verdict"] == "PASS" and counted(x) and when(x) < when(f))
                        for k, (a, b) in moved.items()):
                    self.flag(f"2 {rows} though a mate FAILed with the change", (r["cell"], m))

    def standing(self, p):
        """The rows by which cells of plan P are current: 2 holds as long as class rows stand, back to the last PASS of the
        cell's own, and 8 for each."""
        ran = {}        # {canary: the plumbing that a run of its own passed with}
        for r in (r for r in self.rows if r["verdict"] == "PASS" and counted(r) and r["kind"] == "run"):
            ran.setdefault(r["cell"], set()).add(r["groups"]["plumbing"])
        canaries = [c.cell for c in p.cells if c.keys and c.cell.split(":")[1] in self.classes.get(c.family, {}).get("canaries", ())]
        for c in p.cells if self.runs else ():
            mine = sorted((r for r in self.rows if r["cell"] == c.cell and r["verdict"] == "PASS" and counted(r)), key=when)
            top = mine[-1] if mine else None
            if c.status == "canary-verified" and any(x.groups["plumbing"] not in ran.get(d, ()) for d in canaries for x in list(c.res.values())[:1]) \
                    and len({x.groups["plumbing"] for x in c.res.values()}) == 1:
                self.flag("8 canary-verified without each canary", (c.cell, canaries))
            if c.status == "current" and self.fam in ("holt", "stic", "b3"):
                x = unkeyed(self.ran(next(r for r in reversed(mine) if r["key"] in c.keys.values())))
                if all(y != {(g, n): z for g in ("plumbing", "soft") for n, z in i.inputs[g].items() if ":" not in n or g == "plumbing"}
                       for y in (x,) for i in c.res.values()):
                    self.flag("8 current by a run with other plumbing or host versions", c.cell)
            while self.mates and c.status == "current" and mine and mine[-1]["kind"] != "run":
                r = mine[-1]
                mine = [x for x in mine if x["run"] != r["run"]]
                if r["kind"] == "class":        # (an input that changed again since isn't what failed then)
                    self.no_mate_failed(r, {k: (a, value(top, k)) for k, (a, _) in changes(mine[-1], r).items()}, "a class row stands")

    def beside(self, facts, farm):
        """9: what the ledger says to a plan of FACTS, with the holds, beside one of the whole FARM without them.  -> both."""
        (one, ctx, wd), (all_, actx, _) = self.plan(self.rows, facts), self.plan(self.rows, farm, free=True)
        out, every = (run.derived_rows(p, "t2x-20261109T0001-beef", wd, c, None, self.rows) for p, c in ((one, ctx), (all_, actx)))
        self.check(one, out)
        out, every, away = {r["cell"] for r in out}, {r["cell"] for r in every}, [h for h in farm if h not in facts]
        if away and not (self.alike and self.rescuer == world.HOSTS):
            return one, all_

        def own(inputs):        # (what of its inputs a plan without that host can't know)
            return {(g, n): x for g in ("bin", "guest", "xguest", "rescuer", "host") for n, x in (inputs.get(g) or {}).items()
                    if not n.endswith("/bko-holt")}

        def moved(m):           # (a host left out isn't as cell M's newest result there found it)
            last = [next((r for r in reversed(self.own(m)) if r["host"] == h), None) for h in away]
            return any(r is not None and own(r["inputs"]) != own(all_.cell(m).res[r["host"]].inputs) for r in last)
        for c in one.cells:
            was = all_.cell(c.cell)
            asked = {c.cell, *self.mates, *(m for x in (c, was) for vo in x.vouchers for m in vo.cells or () if m != "gate:holt")}
            if c.cell in out - every and not any("wait for it" in x for x in was.reasons):      # (due there for a held cell's sake)
                self.flag("9 a row that the whole farm's plan doesn't write", (c.cell, c.rule, was.status, was.rule))
            if any(moved(m) for m in asked):
                continue
            by_fail = c.rule == "failed" or str(c.rule).startswith("fanout")
            if c.status == "due" != was.status and (by_fail or away and not self.holds and not self.identity_bad):
                self.flag("9 a cell is due that isn't by the whole farm's plan", (c.cell, c.rule, c.reasons, was.status, was.rule))
            if c.cell in every - out and c.status == "carried":
                self.flag("9 a carried cell waits that doesn't by the whole farm's plan", (c.cell, c.rule))
        return one, all_

    def rescued(self, facts):
        """ImgTest2 on an image made now, of rescue-bin's bko-rescue and this tree's bko-holt."""
        ctx = self.ctx(self.rows, facts)
        im = self.w.images(self.rescue)["netbsd"]
        now, hexd = "code:" + plan.keys.holt_code(ctx.src), im["bins"]["bko-rescue"]
        got = plan.Planner(words.parse(["ImgTest2"], KNOWN), ctx).judge_binary("netbsd", "bko-rescue", hexd, im)
        had = {self.text[value(r, ("bin", "netbsd/bko-holt"))] for r in self.own(RESCUE)
               if r["verdict"] == "PASS" and counted(r) and value(r, ("bin", "netbsd/bko-rescue")) == "sha256:" + hexd}
        if got["state"] in ("real", "carried") and not got.get("gap") and self.text.get(now, (self.code, self.words)) not in had:
            self.flag("6 a bko-rescue that never ran with its image's bko-holt is let by", (got["state"], got["why"]))
        im["test"]["name"] = "netbsd-dev.20261220.0.img"        # (from before that was asked for)
        bare = self.ctx([r for r in self.rows if r["kind"] == "run"], facts)
        got, less = (plan.Planner(words.parse(["ImgTest2"], KNOWN), c).judge_binary("netbsd", "bko-rescue", hexd, im)["state"] for c in (ctx, bare))
        if got in ("none", "carried-other") and less not in ("none", "carried-other"):
            self.flag("6 a derived row keeps an older image out", (got, less))

    def chains(self):
        """What ImgTest2 takes the last row of each cell for (6), and without what the rows say of their evidence."""
        ids, order = {r["id"]: r for r in self.rows}, ("none", "carried-other", "carried", "real")
        bare = [dict(r, extra={}) if r["kind"] != "run" else r for r in self.rows]
        judges = []
        for rows in (self.rows, bare):
            ctx = self.ctx(rows, self.facts())
            judges.append(plan.Planner(words.parse(["ImgTest2"], KNOWN), ctx))
        for cell in CELLS["holt"]:
            top = max((r for r in self.rows if r["cell"] == cell), key=when)
            for n in top["inputs"]["bin"]:
                if n.endswith(("/bko-holt", "/rustic-bko")):
                    got, less = (pl.binary_state([("holt", n, value(top, ("bin", n)))], lambda r: r["cell"] == cell)[0] for pl in judges)
                    if order.index(less) > order.index(got):
                        self.flag("6 a row that says less of its evidence is taken for more", (cell, n, got, less))
                    r, moved = top, []
                    while r["kind"] == "carried":
                        P = ids[r["via"]]
                        if value(P, ("bin", n)) != value(r, ("bin", n)):
                            moved.append(r)
                        r = P
                    if got == "carried" and any(n.endswith("/rustic-bko") or self.text[value(x, ("bin", n))] !=
                                                self.text[value(ids[x["via"]], ("bin", n))] for x in moved):
                        self.flag("6 `carried` past a change of the binary", (cell, n))


UNCOMMITTED = {"committed": False, "dirty": {"testvm/vm-lib.sh": "sha256:" + "0" * 64}}
FLAKE, BY_HAND = {"extra": {"flake": True}}, {"rule": "test1"}


def image_rows(w):
    """A PASS of each binary of netbsd's images i1 and i2, for ImgTest2 (test_plan.ImgCase.good)."""
    out = []
    stic, holt = w.plan("SticTest2 rel4 plan", universe=("stic:netbsd11",)), w.plan("HoltTest2 plan", universe=("holt:netbsd11", "holt:netbsd11+rescue"))
    for im in (w.images(t)["netbsd"]["bins"] for t in ("i1", "i2")):
        for p, cell, names in ((stic, "stic:netbsd11", ("restic-bko", "rustic-bko")), (holt, "holt:netbsd11+rescue", ("bko-rescue",))):
            for n in names:
                inp = json.loads(json.dumps(p.cell(cell).res["chopin"].inputs))
                inp["bin"][f"netbsd/{n}"] = "sha256:" + im[n]
                out.append(w.row(p.cell(cell), "chopin", inputs=inp, plan_=p))
    return out + [w.row(holt.cell("holt:netbsd11"), "chopin", plan_=holt)]


class Worlds(unittest.TestCase):
    maxDiff = None

    @classmethod
    def setUpClass(cls):
        global DRIVE, KNOWN
        cls.tmp = tempfile.mkdtemp(prefix="t2-plan-worlds-")
        cls.w = w = world.World(cls.tmp)
        doc = json.loads(w.read(SPEC))
        for c in B3:
            doc["entries"][c[5:]]["harness"].append(EXTRA)
        w.edit(SPEC, json.dumps(doc), commit=True)
        gate = json.loads(w.read(GATE))
        del gate["entries"]["holt"]["pin"]          # (as the real one: either host runs it)
        w.edit(GATE, json.dumps(gate), commit=True)
        cls.base, ctx = w.head(), w.ctx()
        DRIVE, KNOWN = ctx.drive, plan.known_names(ctx)
        cls.enterClassContext(mock.patch.object(subprocess, "run", cls.git(subprocess.run)))
        cls.seeds = {f: w.seed(w.plan(TEXTS[f] + " plan", universe=CELLS[f]), age={CLASS.get(f, B2)[0]: 48}) for f in ("holt", "stic", "b3")}
        cls.seeds.update(guest=[], img=image_rows(w))
        # (what the worlds edit is named by the specs; to look for what isn't takes most of a plan's time)
        cls.enterClassContext(mock.patch.object(plan.Planner, "unmapped_for", lambda self, v, P: []))

    @classmethod
    def git(cls, real):
        """subprocess.run, which asks git only once what it can only answer the same way: nothing here is uncommitted, so a
        world's commit is its state (half of a plan's time is git's)."""
        had = {}

        def f(args, **kw):
            if args[0] != "git" or "env" in kw or args[3] not in ("cat-file", "diff", "log", "ls-files", "ls-tree", "merge-base", "rev-parse"):
                return real(args, **kw)
            k = tuple(args), repr(sorted(kw.items())), cls.w.head()
            if k not in had:
                had[k] = real(args, **kw)
            return had[k]
        return f

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def test_what_must_hold(self):
        first, _, n = os.environ.get("T2_WORLDS", "").partition(":")
        seeds = range(int(first), int(first) + int(n)) if n else SEEDS
        broke, fams = {}, collections.Counter()
        for seed in seeds:
            s = Sim(self.w, self.base, self.seeds, seed, broke)
            fams[s.fam] += 1
            s.live()
        self.assertTrue(n or set(fams) >= {"holt", "stic", "b3"}, fams)
        self.assertEqual({k: f"{len({x[0] for x in v})} of {len(seeds)} worlds {sorted({x[0] for x in v})}, as seed {v[0][0]}: {v[0][1]} after {v[0][2]}"
                          for k, v in sorted(broke.items())}, {})


if __name__ == "__main__":
    unittest.main()
