"""The rule for evidence (t2lib/evidence.py; README, "How a plan decides"; script audit issues 36 and 7) over made-up
worlds: random edits, rustic-bkos, updated guests, holds, FAILs, lost and uncommitted rows, runs cut off before their
derived rows, on two hosts that differ or don't; then rounds where all that is due passes.  What must hold:

  1  every input in which a derived row differs from the last PASS has a proof (the edit is known here to change nothing)
     or PASSes that count by the cells that must vouch for it, with that input; and the row says which.  A class mate's is
     at its key of today, and for an input that the cell gained or dropped, by a mate that did so too
  2  no derived row is written over an open FAIL of the cell's own, and no class row is, or stands, over a mate's that had
     the change
  3  a platform without a rustic panel is never carried past a new rustic-bko
  4  what is due next is the same with and without the derived rows
  5  when all that is due passes, where the plan has it run, nothing is left due, carried or waiting after 3 rounds
  6  ImgTest2 calls a binary `carried` only when no link of the rows' chain changed it but in its version lines
  7  where the hosts don't differ, no cell is tied to one

The checks read the rows themselves and never ask evidence.py.  SEEDS are worlds that broke these on the planner of
2026-12-23, or on a draft of evidence.py; T2_WORLDS=FIRST:COUNT runs others (300 take some 10 minutes).  Over the synthetic world of tests/fixtures/p2/world.py; no host."""

import collections
import json
import os
import random
import shutil
import sys
import tempfile
import time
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
TEXTS = {"holt": "HoltTest2", "stic": "SticTest2 rel4", "guest": "GuestTest2", "img": "ImgTest2"}
CELLS = {"holt": ("holt:omarchy", "holt:nixos2605", "holt:debian12", "holt:mint22", "holt:freebsd15", "holt:freebsd14"),
         "stic": B2 + ("stic:debian12", "stic:netbsd11"), "guest": ("guest:debian12", "guest:arch"), "img": ("img:netbsd",)}
EXTRA, COMMON = "testvm/stictest1/freebsd15/extra.sh", "testvm/compare/fsmeta.py"      # B2's shared file, and every check's
SPEC, OWN = "testvm/test2/stic/manifests.json", "testvm/holttest1d/ht1-lib.sh"
VERSIONS = ("holt/Cargo.toml", "holt/Cargo.lock")
SAME = "the inputs differ between hosts"
SEEDS = (0, 4, 11, 16, 17, 18, 35, 49, 51, 54, 62, 65, 75, 83, 92, 106, 141, 151, 182, 186)


def when(r):
    return r["t"], r["id"]


def value(r, k):
    return (r["inputs"].get(k[0]) or {}).get(k[1])


def counted(r):
    return r["valid"] is True and r["committed"] is True


def changes(a, b):
    """{(group, name): (old, new)} of the hard inputs of rows A and B."""
    names = {(g, n) for r in (a, b) for g in HARD for n in r["inputs"].get(g) or {} if "#" not in n}
    return {k: (value(a, k), value(b, k)) for k in names if value(a, k) != value(b, k)}


class Sim:
    """One made-up world: its state, its ledger and what it broke."""

    def __init__(self, w, base, seeds, seed, broke):
        self.w, self.rnd, self.seed, self.broke = w, random.Random(seed), seed, broke
        self.fam = self.rnd.choices(("holt", "stic", "guest", "img"), (10, 10, 1, 1))[0]
        self.rows, self.log = list(seeds[self.fam]), []
        w.reset(base)
        self.tag, self.gens = {h: "bko" for h in world.HOSTS}, {h: {} for h in world.HOSTS}
        self.fps, self.round, self.holds, self.classes, self.ntag = set(), "c0", {}, None, 2
        self.rescuer = ("chopin",) if self.rnd.random() < .4 else world.HOSTS       # (what omarchy wants)
        self.lost = self.rnd.choice((.05, .05, .4))
        self.texts = {f: w.read(f) for f in (EXTRA, COMMON)}
        self.version, self.runs = 4, 0
        self.sem, self.code, self.image = {}, 0, {}     # {bko-holt's value: which code}, {guest's value: which image}
        self.last = self.rnd.choice(world.HOSTS)        # (what a runner takes where a cell may run on both)
        if self.fam == "holt" and self.rnd.random() < .2:
            self.classes = json.loads(w.read("testvm/test2/classes.json"))
            del self.classes["holt"]["rustic_panel"][self.rnd.choice(("linux", "freebsd"))]
        for r in self.rows:
            self.know(r["inputs"], {})

    def flag(self, rule, what):
        self.broke.setdefault(rule, []).append((self.seed, what, list(self.log)))

    def know(self, inputs, gens):
        """What the values of INPUTS stand for on a host whose guests are GENS: the edits made here say it."""
        self.sem.update({x: self.code for n, x in (inputs.get("bin") or {}).items() if n.endswith("/bko-holt")})
        self.image.update({x: gens.get(n.split(":")[0], 1) for n, x in (inputs.get("guest") or {}).items() if x.startswith(("gen:", "fp:"))})

    # --- the world ---

    def edit(self, rel, text):
        if self.w.read(rel) != text:
            self.w.edit(rel, text, commit=True)

    def event(self):
        r, w = self.rnd, self.w
        e = r.choice({"holt": ("tag", "tag", "tag1", "tag1", "version", "comment", "code", "gen", "fp", "hold"),
                      "stic": ("shared", "shared", "shared", "common", "own", "gen", "fp", "spec", "c1", "c2", "hold"),
                      "guest": ("gen",), "img": ("gen",)}[self.fam])
        guests = [c.split(":")[1] for c in CELLS[self.fam]]
        if e in ("tag", "tag1"):
            self.ntag += 1
            for h in world.HOSTS if e == "tag" else (r.choice(world.HOSTS),):
                self.tag[h] = f"bko{self.ntag}"
        elif e == "version":
            self.version += 1
            for f in VERSIONS:
                self.edit(f, w.read(f).replace(f"0.2.{self.version - 1}", f"0.2.{self.version}"))
        elif e == "comment":
            self.edit("holt/src/load/commands.rs", w.read("holt/src/load/commands.rs") + f"// c{r.randrange(9**9)}\n")
        elif e == "code":
            self.code += 1
            self.edit("holt/src/load/commands.rs", w.read("holt/src/load/commands.rs") + f"fn c{self.code}() {{}}\n")
            self.edit("holt/tests/corpus/mint22/plan.txt", f"# plan {self.code}\n")
        elif e == "gen":
            g, n = r.choice(guests), r.randrange(2, 9**6)
            for h in world.HOSTS if r.random() < .4 else (r.choice(world.HOSTS),):
                self.gens[h][g] = n
        elif e == "fp":
            self.fps.add(r.choice(guests))
        elif e == "hold":
            self.holds = {r.choice(guests): "broken"} if r.random() < .7 else {}
        elif e == "shared":
            self.edit(EXTRA, r.choice((self.texts[EXTRA], "# s1\n", "# s2\n")))
        elif e == "common":
            self.edit(COMMON, r.choice((self.texts[COMMON], "# f1\n", "# f2\n")))
        elif e == "own":
            f = f"testvm/stictest1/{r.choice(B2)[5:]}/check.sh"
            self.edit(f, w.read(f) + "# e\n")
        elif e == "spec":
            doc = json.loads(w.read(SPEC))
            has = r.sample(B2, r.randrange(4))
            for c in B2:
                files = [x for x in doc["entries"][c[5:]]["harness"] if x != OWN]
                doc["entries"][c[5:]]["harness"] = files + [OWN] * (c in has)
            self.edit(SPEC, json.dumps(doc))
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
            out[h] = w.facts(rustic_tag=self.tag[h], gens=gens, fps=fps, round_commits=w.forks[self.round],
                             round_tag="r" + self.round, uefi_rescuer=self.rescuer, **kw)[h]
        return out

    def ctx(self, rows, facts):
        kw = {"classes": json.loads(json.dumps(self.classes))} if self.classes else {}
        return self.w.ctx(rows, facts=facts, universe=CELLS[self.fam], holds=self.holds, heads=self.w.forks["c0"], drive=DRIVE, **kw)

    def plan(self, rows, facts):
        ctx = self.ctx(rows, facts)
        self.w.last_facts = facts
        wd = words.parse(TEXTS[self.fam].split(), KNOWN)
        return plan.make(wd, ctx), ctx, wd

    def gate(self):
        """gate:holt runs at this tree."""
        ctx = self.w.ctx(universe=("gate:holt",), heads=self.w.forks["c0"], drive=DRIVE)
        gp = plan.make(words.parse(["GateTest2"], KNOWN), ctx)
        kw = {} if self.rnd.random() < .85 else UNCOMMITTED
        self.rows.append(dict(self.w.row(gp.cell("gate:holt"), "chopin", extra={"plan_diff": {}}, plan_=gp, **kw), code=self.code))

    # --- a run ---

    def go(self, passes=False):
        """A run over the ledger, by random results or all PASS, and its derived rows, checked."""
        r, facts = self.rnd, self.facts()
        p, ctx, wd = self.plan(self.rows, facts)
        for c in p.cells:
            for h, res in c.res.items():
                self.know(res.inputs, self.gens[h])
        differ = len({json.dumps([self.tag[h], self.gens[h]], sort_keys=True) for h in world.HOSTS}) > 1
        done, res = [], []
        for c in p.due():
            if not differ and any(SAME in x for x in c.reasons):
                self.flag("7 a cell tied to a host though both have the same inputs", c.cell)
            hs = sorted(c.keys)
            h = c.host if c.host != "any" else self.last if self.last in hs else hs[0]
            x = r.random()
            v, kw = ("PASS", {}) if passes or x < .78 - self.lost else (None, {}) if x < .78 else \
                ("PASS", UNCOMMITTED) if x < .85 else (r.choice(FAILS[:1] * 3 + FAILS[1:]), {})
            if v is None:
                res.append({"cell": c.cell, "verdict": None, "rows": [], "outcome": "lost"})
                continue
            ex = {"try_ran": True} if self.fam == "guest" else {}
            if self.fam == "img":
                ex = {"panel": {"needed": True, "guests": ["netbsd11"], "result": "pass" if passes or v in FAILS or r.random() < .4 else "owed"}}
            row = self.w.row(c, h, verdict=v, extra=ex, plan_=p, **kw)
            done.append(row)
            res.append({"cell": c.cell, "verdict": v, "rows": [row["id"]], "attempt": 1})
        before, notes = len(self.rows), []
        self.rows += done
        if r.random() < .15:        # (interrupted and resumed)
            p = run.adopt_inputs(run.plan_from_json(json.loads(json.dumps(p.to_json())), wd), self.plan(self.rows[:before], facts)[0])
        self.runs += 1
        out = run.derived_rows(p, f"t2x-20261109T0001-{self.runs:04x}", wd, ctx, {"cells": res, "stops": []} if res else None, self.rows, notes=notes)
        for n, x in enumerate(out):     # (as the ledger would have them: after the run's own)
            x["t"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(world.T0 + 7 * 86400 + self.w._tick + 1))
            x["id"] = f"mac-20261108T000000Z-{self.w._tick:06x}{n:02x}"
        self.w._tick += 1
        self.check(p, out)
        due = [{c.cell for c in self.plan(self.rows + x, facts)[0].due()} for x in ([], out)] if out else [0, 0]
        if due[0] != due[1]:
            self.flag("4 what is due depends on the derived rows", (sorted(due[0] - due[1]), sorted(due[1] - due[0])))
        if passes or r.random() < .7:
            self.rows += out
        self.log.append("run")
        self.standing(self.plan(self.rows, facts)[0])

    def live(self):
        rnd = self.rnd
        for _ in range(rnd.randint(1, 4)):
            for _ in range(rnd.randint(1, 3)):
                self.event()
            if self.fam == "holt" and rnd.random() < .6:
                self.gate()
            self.go()
        self.holds = {}
        if self.fam == "holt":
            self.gate()
            self.rows[-1].update(committed=True, dirty=None)
        for _ in range(3):
            self.go(passes=True)
            left = [c for c in self.plan(self.rows, self.facts())[0].cells if c.status in ("due", "carried", "class-pending")]
            if not left:
                break
        else:
            self.flag("5 all passes, and a cell is due for ever" if any(c.status == "due" for c in left) else
                      "5 all passes, and rows wait for ever", [(c.cell, c.status, c.rule) for c in left])
        if self.fam == "holt":
            self.chains()

    # --- what must hold ---

    def own(self, cell):
        return sorted((r for r in self.rows if r["cell"] == cell and r["kind"] == "run"), key=when)

    def images(self, r, guest):
        """Which image of GUEST row R ran, whatever it is known by there."""
        return {self.image[x] for n, x in r["inputs"]["guest"].items() if n.startswith(guest + ":") and x in self.image}

    def fail_of(self, cell, keys):
        """CELL's own FAIL that nothing answered: the newest result at a key it has now, or since its last PASS, but for one
        whose host has the inputs again with which CELL passed before."""
        own = [r for r in self.own(cell) if counted(r)]
        newest = {}
        for r in self.own(cell):
            if r["verdict"] in FAILS or counted(r):
                newest[r["key"]] = r
        here = [newest[k] for k in set(keys.values()) if k in newest and newest[k]["verdict"] in FAILS]
        if here:
            return here[0]
        since = own[max([i for i, r in enumerate(own) if r["verdict"] == "PASS"], default=-1) + 1:]
        return next((r for r in since if keys.get(r["host"]) not in newest), None)

    def vouches(self, cell, p, k, new, at_key=False):
        """Why CELL doesn't stand for the value NEW of input K, or None."""
        pc = p.cell(cell)
        bad = self.fail_of(cell, pc.keys if pc is not None else {})
        ok = [r for r in self.own(cell) if r["verdict"] == "PASS" and counted(r) and value(r, k) == new
              and (not at_key or r["key"] == pc.keys.get(r["host"]))]
        return f"{cell} has FAILed" if bad else None if ok else f"{cell} hasn't passed with it"

    def check(self, p, out):
        ids = {r["id"]: r for r in self.rows}
        panels = (self.classes or CLASSES)["holt"]["rustic_panel"]
        for r in out:
            cell, pc = r["cell"], p.cell(r["cell"])
            if self.fail_of(cell, pc.keys) is not None:
                self.flag("2 a derived row over the cell's own FAIL", cell)
            old = ids[pc.last_pass["id"]]
            moved = changes(old, r)
            via = ids[r["via"]]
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
                    why = next((x for x in (self.vouches(f"holt:{q}", p, k, b) for q in panel or ()) if x), None)
                elif n.endswith("/bko-holt"):
                    if self.sem[a] != self.sem[b]:
                        by = "gate:holt's PASS"
                        gate = [x for x in self.own("gate:holt") if x["code"] == self.code]
                        why = None if any(counted(x) for x in gate) and cell != "holt:mint22" else "gate:holt hasn't passed at that code"
                elif g != "bin":
                    why = "nothing carries it"
                if why:
                    self.flag(f"1 a derived row without {by}", (cell, r["rule"], f"{g}:{n}", why))
            said = {x for e in (r.get("extra") or {}).get("evidence") or () for x in e["inputs"] if "#" not in x}
            if said != {f"{g}:{n}" for g, n in moved}:
                self.flag("1 a derived row that doesn't say what stood for each input", (cell, sorted(said)))
            if r["kind"] == "class":
                self.no_mate_failed(p, r, moved)

    def no_mate_failed(self, p, r, moved, rows="a class row"):
        for m in B2:
            f = self.fail_of(m, p.cell(m).keys) if m != r["cell"] else None
            if f is not None and all(value(f, k) in (None, a, b) for k, (a, b) in moved.items()) and any(
                    value(f, k) == b and any(value(x, k) != b for x in self.own(m) if x["verdict"] == "PASS" and when(x) < when(f))
                    for k, (a, b) in moved.items()):
                self.flag(f"2 {rows} though a mate FAILed with the change", (r["cell"], m))

    def standing(self, p):
        """The class rows by which cells of plan P are current, back to the last PASS of their own: 2 holds as long as they stand."""
        for c in p.cells if self.fam == "stic" and self.runs else ():
            mine = sorted((r for r in self.rows if r["cell"] == c.cell and r["verdict"] == "PASS" and counted(r)), key=when)
            top = mine[-1] if mine else None
            while c.status == "current" and mine and mine[-1]["kind"] != "run":
                r = mine[-1]
                mine = [x for x in mine if x["run"] != r["run"]]
                if r["kind"] == "class":        # (an input that changed again since isn't what failed then)
                    self.no_mate_failed(p, r, {k: (a, value(top, k)) for k, (a, _) in changes(mine[-1], r).items()}, "a class row stands")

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
                    if got == "carried" and any(n.endswith("/rustic-bko") or self.sem[value(x, ("bin", n))] !=
                                                self.sem[value(ids[x["via"]], ("bin", n))] for x in moved):
                        self.flag("6 `carried` past a change of the binary", (cell, n))


UNCOMMITTED = {"committed": False, "dirty": {"testvm/vm-run": "sha256:" + "0" * 64}}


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
        global DRIVE, KNOWN, CLASSES
        cls.tmp = tempfile.mkdtemp(prefix="t2-plan-worlds-")
        cls.w = w = world.World(cls.tmp)
        cls.base, ctx = w.head(), w.ctx()
        DRIVE, KNOWN, CLASSES = ctx.drive, plan.known_names(ctx), ctx.classes
        cls.seeds = {f: w.seed(w.plan(TEXTS[f] + " plan", universe=CELLS[f]), age={B2[0]: 48}) for f in ("holt", "stic")}
        cls.seeds.update(guest=[], img=image_rows(w))
        # (what the worlds edit is named by the specs; to look for what isn't takes most of a plan's time)
        cls.enterClassContext(mock.patch.object(plan.Planner, "unmapped_for", lambda self, v, P: []))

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
        self.assertTrue(set(fams) >= {"holt", "stic"}, fams)
        self.assertEqual({k: f"{len({x[0] for x in v})} of {len(seeds)} worlds {sorted({x[0] for x in v})}, as seed {v[0][0]}: {v[0][1]} after {v[0][2]}"
                          for k, v in sorted(broke.items())}, {})


if __name__ == "__main__":
    unittest.main()
