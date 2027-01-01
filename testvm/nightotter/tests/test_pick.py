"""The picker (nolib/pick.py), what it is told (data.py) and who moves up (moved.py)."""

import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest
from unittest import mock

import fake
from fake import row

from nolib import DAY, Refused, batches, data, moved, pick

NOW = 1_800_000_000


def guests(n, **kw):
    """N guests, tested one after another, g00 longest ago: 10 to 30 minutes each."""
    return [pick.Guest(f"g{i:02}", {f"stic:g{i:02}": 5 + i % 3 * 5, f"holt:g{i:02}": 5 + i % 2 * 10}, 5, "yes",
                       last={f"stic:g{i:02}": NOW - (n + 7 - i) * DAY, f"holt:g{i:02}": NOW - (n + 7 - i) * DAY}, **kw) for i in range(n)]


def world(gs, **kw):
    return pick.World(gs, **kw)


class Cycle(unittest.TestCase):
    def covered(self, w, n=7):
        ns = pick.nights(w, NOW, n)
        return ns, {c.name for x in ns for c in x.choices}

    def test_every_guest_once_in_seven_nights(self):
        for n in (1, 5, 7, 40, 114):
            gs = guests(n)
            ns, got = self.covered(world(gs))
            self.assertEqual(got, {g.name for g in gs}, n)

    def test_longest_ago_first_and_about_a_seventh(self):
        w = world(guests(70))
        nt = pick.pick(w, NOW)
        self.assertEqual(nt.names(), sorted(nt.names()))
        self.assertEqual(nt.names()[0], "g00")
        self.assertTrue(nt.share <= nt.minutes() <= nt.share + 35)

    def test_moved_up_guests_starve_nobody(self):
        gs = guests(70)
        for g in gs[35:]:
            g.moved = "its own files changed"
        ns, got = self.covered(world(gs))
        self.assertEqual(len(got), 70)
        first = ns[0]
        up = [c for c in first.choices if c.why.startswith("moved up")]
        self.assertTrue(up)
        self.assertLessEqual(sum(c.minutes() for c in up), pick.MOVED_PART * first.share)
        self.assertGreaterEqual(sum(c.minutes() for c in first.choices if c not in up), first.share)

    def test_one_big_guest_moves_up_all_the_same(self):
        gs = guests(70)
        gs[69].cells["holt:g69"], gs[69].moved = 300, "x"
        self.assertIn("g69", pick.pick(world(gs), NOW).names())

    def test_a_guest_that_fails_waits_for_its_turn(self):
        gs = guests(20)
        gs[3].last = {c: NOW - DAY for c in gs[3].cells}                    # it failed last night: that is a test too
        self.assertNotIn("g03", pick.pick(world(gs), NOW).names())

    def test_only_what_is_left_of_last_night(self):
        gs = guests(20)
        gs[3].last["holt:g03"] = NOW - DAY
        c = next(c for c in pick.pick(world(gs), NOW).choices if c.name == "g03")
        self.assertEqual((len(c.cells), c.can_update()), (2, "yes"))        # a run by hand, no night of ours
        gs[3].night = NOW - DAY
        c = next(c for c in pick.pick(world(gs), NOW).choices if c.name == "g03")
        self.assertEqual((c.cells, c.can_update()), (["stic:g03"], "no"))

    def test_the_mix(self):
        gs = guests(40)
        gs[30].bsd, gs[35].enc = True, True
        for nt in pick.nights(world(gs), NOW, 7):
            self.assertTrue(any(c.guest.bsd for c in nt.choices))
            self.assertTrue(any(c.guest.enc for c in nt.choices))

    def test_a_guest_that_cant_run_is_never_taken(self):
        gs = guests(5) + [pick.Guest("held", {})]
        _, got = self.covered(world(gs, out={"held": "held: x"}))
        self.assertNotIn("held", got)

    def test_limit(self):
        nt = pick.pick(world(guests(40), gate={"gate:x": 5}), NOW, 3)
        self.assertEqual((nt.names(), nt.extras), (["g00", "g01", "g02"], {}))


class Extras(unittest.TestCase):
    def nights(self, last):
        gs = guests(70)
        gs[25].cells["holt:g25"] = 150
        w = world(gs, gate={"gate:holt": 10}, img={"img:linux": 8}, extras_last={"gate": last, "img": last} if last else {})
        ns = pick.nights(w, NOW, 7)
        return ns, [i for i, n in enumerate(ns) if n.extras]

    def test_once_a_cycle_on_a_light_night(self):
        ns, which = self.nights(NOW - DAY)
        self.assertEqual(len(which), 1)
        window = ns[3:7]
        self.assertEqual(min(n.minutes(False) for n in window), ns[which[0]].minutes(False))
        self.assertEqual(sorted(ns[which[0]].extras), ["gate:holt", "img:linux"])

    def test_each_group_has_its_own_week(self):
        w = world(guests(70), gate={"gate:holt": 10}, img={"img:linux": 8}, rescue={"holt:x+rescue": 9},
                  extras_last={"gate": NOW - DAY, "img": NOW - 9 * DAY})
        ns = pick.nights(w, NOW, 7)
        self.assertEqual(sorted(ns[0].extras), ["holt:x+rescue", "img:linux"])     # overdue, and never
        self.assertEqual([i for i, n in enumerate(ns) if "gate:holt" in n.extras][0] >= 3, True)
        self.assertEqual(sum(len(n.extras) for n in ns), 3)

    def test_overdue_or_never_is_tonight(self):
        self.assertEqual(self.nights(None)[1], [0])
        self.assertEqual(self.nights(NOW - 9 * DAY)[1], [0])


class Updates(unittest.TestCase):
    def test_two_at_once(self):
        self.assertEqual(pick.pack([30, 20, 20]), 40)

    def test_what_fits(self):
        cs = [pick.Choice(pick.Guest(n, {}, m, "yes"), "") for n, m in (("a", 30), ("b", 50), ("c", 20), ("d", 20))]
        yes, no = pick.fit_updates(cs, 60)
        self.assertEqual(([c.name for c in yes], [c.name for c in no]), (["a", "b", "c"], ["d"]))


class Files(unittest.TestCase):
    def test_t2_reads_them(self):
        from t2lib import batchfile as bf
        for text, update in ((batches.try_file(["aa"], ["chopin", "cage"]), False),
                             (batches.update_file(["bb", "aa"], ["chopin"]), True),
                             (batches.boot_file(["aa"], ["chopin", "cage"], "chopin"), False),
                             (batches.test_file(["stic:aa", "holt:aa", "holt:aa+oneshot", "guest:bb"], ["gate:x", "img:linux", "holt:cc+rescue"],
                                                ["chopin", "cinqcent"]), False)):
            b = bf.parse(text, "x.batch", None)
            self.assertEqual(any(e.update for e in b.entries), update)
        self.assertEqual([" ".join(e.args) for e in b.entries],
                         ["SticTest2 aa", "HoltTest2 aa aa+oneshot cc+rescue", "GuestTest2 bb", "GateTest2", "ImgTest2"])
        self.assertIsNone(batches.test_file([], [], ["chopin"]))


class Repo:
    """A git repository with the three specs, for moved.py."""

    def __init__(self, case):
        d = tempfile.TemporaryDirectory(prefix="nightotter-git-")
        case.addCleanup(d.cleanup)
        self.d = d.name
        self.sh("init", "-q", "-b", "main")
        for f in moved.SPECS.values():
            self.put(f, json.dumps({"entries": {}}))

    def sh(self, *a):
        r = subprocess.run(["git", "-C", self.d, "-c", "user.name=t", "-c", "user.email=t@example.com", *a],
                           capture_output=True, text=True)
        assert r.returncode == 0, r.stderr
        return r.stdout.strip()

    def put(self, path, text):
        p = os.path.join(self.d, path)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)

    def commit(self, msg):
        self.sh("add", "-A")
        self.sh("commit", "-q", "--allow-empty", "-m", msg)
        return self.sh("rev-parse", "HEAD")


class Moved(unittest.TestCase):
    def setUp(self):
        self.r = Repo(self)
        every = ["testvm/vm-run", "testvm/update/in-guest.sh#Linux.pacman"]
        self.spec = {"entries": {g: {"plat": "linux", "harness": every + [f"testvm/{g}/**", f"testvm/stictest1/{g}/**"],
                                     "judge": [f"entry:testvm/test2/stic/limits.json#{g}"]}
                                 for g in ["arch", "arch-luks"] + [f"o{i}" for i in range(10)]}}
        self.r.put(moved.SPECS["guest"], json.dumps(self.spec))
        self.limits = {g: {"lines": []} for g in self.spec["entries"]}
        self.r.put("testvm/test2/stic/limits.json", json.dumps(self.limits))
        self.r.put("holt/src/main.rs", "1")
        self.r.put("testvm/vm-run", "1")
        self.r.put("testvm/update/in-guest.sh", "1")
        self.base = self.r.commit("base")

    def why(self, guest="arch", failed=()):
        g = moved.Git(self.r.d)
        return moved.why(g, guest, moved.items(g).get(guest, ()), self.base, failed)

    def test_nothing_changed(self):
        self.assertIsNone(self.why(failed=[("holt:arch", self.base)]))

    def test_its_own_file(self):
        self.r.put("testvm/arch/install.sh", "2")
        self.r.commit("x")
        self.assertEqual(self.why(), "testvm/arch/install.sh changed")
        self.assertIsNone(self.why("arch-luks"))

    def test_shared_files_and_bko_holt_move_nobody(self):
        for p in ("holt/src/main.rs", "testvm/vm-run", "testvm/update/in-guest.sh"):
            self.r.put(p, "2")
        self.r.commit("bko-holt: faster")
        self.assertIsNone(self.why(failed=[("holt:arch", self.base)]))

    def test_its_own_entry_only(self):
        self.limits["arch"]["lines"] = ["x"]
        self.r.put("testvm/test2/stic/limits.json", json.dumps(self.limits))
        self.spec["entries"]["o1"]["notes"] = "x"
        self.r.put(moved.SPECS["guest"], json.dumps(self.spec))
        self.r.commit("x")
        self.assertIn("limits.json's entry arch changed", self.why())
        self.assertIn("its entry in guest/spec.json changed", self.why("o1"))
        self.assertIsNone(self.why("arch-luks"))

    def test_a_fix_that_names_it(self):
        self.r.commit("bko-holt: keep arch-luks's label")
        self.assertIsNone(self.why(failed=[("holt:arch", self.base)]))
        self.assertIsNone(self.why("arch-luks"))                            # it didn't fail
        self.assertIn("names it since", self.why("arch-luks", failed=[("holt:arch-luks", self.base)]))
        self.assertIsNone(self.why("arch-luks", failed=[("holt:arch-luks", self.r.sh("rev-parse", "HEAD"))]))

    def test_a_commit_that_isnt_here(self):
        g = moved.Git(self.r.d)
        self.assertIsNone(moved.why(g, "arch", set(), "f" * 40, [("holt:arch", "e" * 40)]))


def plan(cells, hosts=("chopin", "cinqcent"), **bad):
    return {"cells": [{"cell": c, "status": s, "reasons": [r] if r else [], "est": {"gm": m, "wall_s": 0}} for c, s, r, m in cells],
            "header": {"pulled": {h: {"ok": h not in bad, "stale": False, "error": bad.get(h)} for h in hosts}}}


class Told(unittest.TestCase):
    """data.world() and data.read(), with t2's plans as given."""

    def setUp(self):
        r = Repo(self)
        r.put(moved.SPECS["guest"], json.dumps({"entries": {"aa": {"plat": "linux"}, "ob": {"plat": "openbsd"}, "om": {"plat": "illumos"}}}))
        r.put(moved.SPECS["holt"], json.dumps({"entries": {"fb": {"kind": "bsd", "plat": "freebsd"}}}))
        self.head = r.commit("x")
        self.git = moved.Git(r.d)
        held = "held: waits"
        self.plans = {"guest": plan([("guest:aa", "due", None, 9), ("guest:ob", "due", None, 0), ("guest:hh", "not-runnable", held, 1)]),
                      "stic": plan([("stic:aa", "due", None, 3), ("stic:hh", "not-runnable", held, 1)]),
                      "holt": plan([("holt:aa", "due", None, 4), ("holt:aa+oneshot", "due", None, 4), ("holt:fb", "due", None, 4),
                                    ("holt:aa+rescue", "not-runnable", "refresh rescue-bin first", 4)]),
                      "update": plan([("guest:aa", "not-runnable", "no --try PASS within 7 days: run", 20), ("guest:ob", "due", None, 20)]),
                      "gate": plan([("gate:holt", "due", None, 0), ("gate:x", "current", None, 0)]), "img": plan([])}
        self.store = {g: [{"version": "g1", "latest": True}] for g in ("aa", "fb", "ob")}
        self.facts = {"chopin": {"guests": {"ob": {"files": {"console-passphrase": "sha", "luks-passphrase": "absent"}}}}, "cage": None}

    def world(self, rows=(), batches=(), held=None):
        return data.world(self.plans, list(rows), self.git, self.facts, NOW, ["chopin"], [], batches, held, self.store)

    def test_only_what_can_be_published_is_updated(self):
        self.store["ob"][0]["version"] = "i1"
        del self.store["aa"]
        w = self.world()
        self.assertEqual([w.guests[g].can_update for g in ("aa", "ob")], ["no", "no"])
        self.assertEqual(w.guests["aa"].update_why, "the store never had it")
        self.assertIn("keep its old version as the latest", w.guests["ob"].update_why)
        self.assertEqual((w.guests["ob"].update, sorted(w.guests["ob"].cells)), (None, ["guest:ob"]))     # still tested
        self.store = None
        w = self.world()
        self.assertEqual({g.can_update for g in w.guests.values()}, {"no"})
        self.assertTrue(any("the store's list can't be read" in n for n in w.notes))

    def test_a_hold_that_the_plan_doesnt_know(self):
        w = self.world(held={"aa": "waits for X"})
        self.assertEqual((sorted(w.guests), w.out["aa"]), (["fb", "ob"], "held: waits for X"))

    def test_only_nightotters_own_runs_start_a_group_anew(self):
        rows = [row("gate:holt", NOW - DAY, word="GateTest2"), row("img:linux", NOW - DAY, word="ImgTest2")]
        self.assertEqual(self.world(rows).extras_last, {})                 # another session's
        own = [(NOW - 3 * DAY, {"gate:holt": {"PASS"}, "img:linux": {"NOT-RUN"}}), (NOW - 2 * DAY, {"holt:aa+rescue": {"FAIL"}})]
        self.assertEqual(self.world(rows, own).extras_last, {"gate": NOW - 3 * DAY, "rescue": NOW - 2 * DAY})

    def test_extras_that_give_nothing_have_their_turn_after_two_nights(self):
        for what, v in (("gate:*", "REFUSED"), ("gate:holt", "LOST"), ("gate:holt", "NOT-RUN")):
            one, two = [(NOW - k * DAY, {what: {v}, "img:linux": {"PASS"}}) for k in (2, 1)]
            self.assertNotIn("gate", data.own_extras([one]))
            self.assertEqual(data.own_extras([one, two])["gate"], NOW - DAY)
            self.assertNotIn("gate", data.own_extras([one, (NOW - DAY, {"stic:aa": {"PASS"}}), (NOW, {what: {v}})]))    # not in a row
        self.assertEqual(data.own_extras([(1, {"holt:a+rescue": {"LOST"}}), (2, {"holt:b+rescue": {"REFUSED"}})]), {"rescue": 2})
        self.assertEqual(batches.cells_of(["GateTest2"]) + batches.cells_of(["ImgTest2"]), ["gate:*", "img:*"])

    def test_refused_tests_dont_come_first_for_ever(self):
        two = [(NOW - 2 * DAY, {"stic:aa": {"REFUSED"}}), (NOW - DAY, {"stic:aa": {"REFUSED"}})]
        self.assertEqual(self.world(batches=two[:1]).guests["aa"].last["stic:aa"], 0)
        self.assertEqual(self.world(batches=two).guests["aa"].last["stic:aa"], NOW - DAY)

    def test_own_batches(self):
        d = tempfile.mkdtemp(prefix="nightotter-own-")
        self.addCleanup(shutil.rmtree, d)

        def put(bid, entries, rows):
            b = os.path.join(d, "batches", bid)
            os.makedirs(b)
            with open(os.path.join(b, "batch.json"), "w") as f:
                json.dump({"batch": {"entries": [{"id": i, "args": a} for i, a in entries.items()]}}, f)
            with open(os.path.join(b, "summary.tsv"), "w") as f:
                f.write("#entry\tcell\tverdict\n" + "".join("\t".join(r) + "\n" for r in rows))
        two = {"stic": ["SticTest2", "aa"], "holt": ["HoltTest2", "aa+oneshot", "fb"]}
        put("NightOtter-20270101-test", two, [("stic", "stic:aa", "PASS"), ("holt", "-", "REFUSED")])
        put("NightOtter-20270102-test", two, [("stic", "stic:aa", "PASS"), ("holt", "-", "REFUSED")])
        put("NightOtter-20270102-test2", {"holt": two["holt"]}, [("holt", "holt:aa+oneshot", "PASS"), ("holt", "holt:fb", "INVALID")])
        put("NightOtter-20270102-update", {"update": ["GuestTest2", "update", "aa"]}, [("update", "guest:aa", "PASS")])
        put("SomeoneElse-test", two, [("stic", "stic:aa", "PASS")])
        n = os.path.join(d, "nights", "20270103")                            # t2 batch refused it whole
        os.makedirs(n)
        with open(os.path.join(n, "test.batch"), "w") as f:
            f.write(batches.test_file(["holt:fb", "stic:aa"], [], ["chopin"]))
        got = [c for _, c in data.own_batches(d, 0, os.path.join(d, "nights"))]
        self.assertEqual(got, [{"stic:aa": {"PASS"}, "holt:aa+oneshot": {"REFUSED"}, "holt:fb": {"REFUSED"}},
                               {"stic:aa": {"PASS"}, "holt:aa+oneshot": {"PASS"}, "holt:fb": {"INVALID"}},
                               {"stic:aa": {"REFUSED"}, "holt:fb": {"REFUSED"}}])

    def test_holds_of_both(self):
        r = Repo(self)
        r.put(data.HOLDS, json.dumps({"guests": {"aa": "old"}}))
        r.commit("the hosts'")
        g = moved.Git(r.d)
        with self.assertRaisesRegex(Refused, "of origin/main can't be read"):
            data.holds(g)
        r.sh("branch", "here")
        r.put(data.HOLDS, json.dumps({"guests": {"bb": "new"}}))
        new = r.commit("main's")
        r.sh("update-ref", "refs/remotes/origin/main", new)
        r.sh("checkout", "-q", "here")
        self.assertEqual(data.holds(moved.Git(r.d)), {"aa": "old", "bb": "new"})
        r.put(data.HOLDS, "{")
        r.commit("broken")
        with self.assertRaisesRegex(Refused, "of the hosts' version can't be read"):
            data.holds(moved.Git(r.d))

    def test_merged_and_not_published(self):
        gen = {g: g[0] * 64 for g in ("aa", "bb", "cc", "dd")}
        up = [row(f"guest:{g}", NOW - 5 * DAY, extra={"mode": "update", "merged": True, "generation_after": x}) for g, x in gen.items()]
        up.append(row("guest:aa", NOW - 9 * DAY, extra={"mode": "update", "merged": True, "generation_after": "f" * 64}))
        old, later = {"published": "2020-01-01T00:00:00Z"}, {"published": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(NOW))}
        store = {"aa": [{"version": "g" + "a" * 16, "latest": True, **old}],                     # published
                 "bb": [{"version": "i1", "latest": True, **old}, {"version": "g" + "b" * 16, "latest": False, **later}],
                 "cc": [{"version": "g9", "latest": True, **later}]}                            # something newer
        got = data.unpublished(up, store)
        self.assertEqual({g: x[2] for g, x in got.items()}, {"bb": "there", "dd": "absent"})

    def test_an_empty_ledger(self):
        w = self.world()
        self.assertEqual(sorted(w.guests), ["aa", "fb", "ob"])
        self.assertEqual(w.out, {"hh": "held: waits"})
        self.assertEqual([w.guests[g].bsd for g in ("aa", "fb", "ob")], [False, True, True])
        self.assertEqual([w.guests[g].enc for g in ("aa", "fb", "ob")], [False, False, True])
        self.assertEqual([w.guests[g].can_update for g in ("aa", "fb", "ob")], ["try", "no", "yes"])
        self.assertEqual(w.guests["ob"].cells["guest:ob"], data.DEFAULT_MIN["guest"])
        self.assertEqual(w.guests["aa"].oldest(), 0)
        self.assertEqual(list(w.gate), ["gate:holt"])
        self.assertTrue(any("no results" in n for n in w.notes))
        self.assertTrue(any("never measured" in n for n in w.notes))
        self.assertTrue(any("+rescue tests can't run" in n for n in w.notes))
        self.assertTrue(pick.pick(w, NOW).choices)
        self.assertEqual(w.rescue, {})
        self.plans["holt"]["cells"][-1]["status"] = "due"
        w = self.world()
        self.assertEqual((list(w.rescue), "holt:aa+rescue" in w.guests["aa"].cells), (["holt:aa+rescue"], False))
        self.assertIn("holt:aa+rescue", pick.pick(w, NOW).extras)

    def test_minutes_are_the_median_without_the_wait(self):
        rows = [row("guest:aa", NOW - i * DAY, minutes=m + 30, waits_s=1800, commit=self.head) for i, m in enumerate((5, 7, 90, 6, 8, 500))]
        rows += [row("guest:aa", NOW, "HARNESS", minutes=999), row("guest:aa", NOW, minutes=25, extra={"mode": "update"})]
        g = self.world(rows).guests["aa"]
        self.assertEqual((g.cells["guest:aa"], g.update), (7, 25))

    def test_an_update_is_no_test(self):
        g = self.world([row("guest:aa", NOW - DAY, extra={"mode": "update"})]).guests["aa"]
        self.assertEqual(g.last["guest:aa"], 0)

    def test_a_failure_counts_as_tested(self):
        g = self.world([row("stic:aa", NOW - DAY, "FAIL")]).guests["aa"]
        self.assertEqual(g.last["stic:aa"], NOW - DAY)

    def test_what_never_gives_a_result_waits_too(self):
        two = [(NOW - 2 * DAY, {"stic:aa": {"NOT-RUN"}, "holt:aa": {"LOST"}}), (NOW - DAY, {"stic:aa": {"NOT-RUN"}})]
        g = self.world(batches=two[:1]).guests["aa"]
        self.assertEqual((g.last["stic:aa"], g.last["holt:aa"]), (0, NOW - 2 * DAY))
        self.assertEqual(self.world(batches=two).guests["aa"].last["stic:aa"], NOW - DAY)

    def read(self, st, rows=(), **kw):
        seen = []

        def p(words, hosts):
            seen.append(hosts)
            k = {"GuestTest2All": "guest", "SticTest2All": "stic", "HoltTest2All": "holt", "GateTest2": "gate",
                 "ImgTest2": "img"}.get(words[0], "update")
            return kw.get(k) or self.plans[k]
        with mock.patch.object(data, "stamps", return_value=st), mock.patch.object(data, "read_ledger", return_value=list(rows)), \
                mock.patch.object(data, "read_facts", return_value=self.facts), mock.patch.object(data, "own_batches", return_value=[]), \
                mock.patch.object(data, "read_store", return_value=self.store), mock.patch.object(data, "holds", return_value={}):
            return data.read(list(st), NOW, plan=p)[0], seen

    def test_a_host_that_doesnt_answer(self):
        w, seen = self.read({"chopin": "x", "cinqcent": None})
        self.assertEqual((w.down, seen[0]), (["cinqcent"], ["chopin"]))
        with self.assertRaisesRegex(Refused, "chopin doesn't answer"):
            self.read({"chopin": None, "cinqcent": "x"})

    def test_a_ledger_that_didnt_come_over(self):
        with self.assertRaisesRegex(Refused, "cinqcent's ledger can't be read now: rc 255"):
            self.read({"chopin": "x", "cinqcent": "x"}, stic=plan([], cinqcent="rc 255"))

    def test_lines_that_cant_be_read(self):
        from t2lib import ledger
        v = mock.Mock(rows=[], bad={"chopin.jsonl": 2, "cage.jsonl": 0})
        with mock.patch.object(ledger, "view", return_value=v), self.assertRaisesRegex(Refused, r"chopin.jsonl \(2\)"):
            data.read_ledger()

    def test_a_plan_that_fails(self):
        with self.assertRaisesRegex(Refused, "plan failed"):
            data.t2_plan(["HoltTest2All"], ["chopin"], t2="/bin/false")


class Real(unittest.TestCase):
    """The repository's own specs: every night can have its BSD guest."""

    def test_platforms(self):
        from nolib import CHECKOUT
        g = moved.Git(CHECKOUT)
        if g.run("rev-parse", "HEAD") is None:
            self.skipTest("no git checkout here")
        p = data.platform(g)
        self.assertEqual({p[x] for x in ("arch", "freebsd15-geli", "openbsd8", "omnios60")}, {"linux", "freebsd", "openbsd", "illumos"})
        own = moved.items(g)
        self.assertIn("testvm/arch/**", own["arch"])
        self.assertFalse([x for x in own["arch"] if x.startswith("holt/")])


if __name__ == "__main__":
    unittest.main()
