"""RT9's tests (docs/design/rescue-tui.md, "The set and the images", "Files that change", "Required
on every image"): bko-rescue as a tool every image carries (the user, 2026-12-14).  stick/img-refresh-rescue.sh's rescue-bin set (a staging set too);
img_round.py's rescue_check (holt-bin's COMMIT must be rescue-bin's or an ancestor of it) and the
round's rescue-bin set; img_round_facts.py's commits; img-one.sh's bko-bin.sha256, bko-rescue.commit
and BKO_PLAN_RESCUE_BIN; img_inputs.py's bins; the swap list; the seven checks.sh and manifest.sh;
t2-host tool img's pin; GateTest2's bincheck.sh --rescue.

No host, no VM, nothing built.  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import fcntl
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
WT = os.path.dirname(os.path.dirname(T2))
STICK = os.path.join(WT, "stick")
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

import test_img_inputs as TI  # noqa: E402
import test_img_round as TR  # noqa: E402
import test_round_dist as RD  # noqa: E402
import test_img_round_run as TRR  # noqa: E402
from t2lib import tool_img  # noqa: E402

R = TR.R
BASH = shutil.which("bash")
LINUX = sys.platform.startswith("linux") and shutil.which("flock")
SEVEN = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")
H40, R40 = "a" * 40, "b" * 40


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def wr(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    if mode is not None:
        os.chmod(path, mode)


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def heredocs(text):
    """{name: body} of the helpers a checks.sh writes with cat >/tmp/NAME <<'EOF' ... EOF."""
    return dict(re.findall(r"(?ms)^cat >/tmp/(\S+) <<'EOF'\n(.*?^)EOF$", text))


def commits(holt=H40, rescue=R40, holt_bin=True, rescue_bin=True):
    return {"holt": holt, "holt_bin": holt_bin, "rescue": rescue, "rescue_bin": rescue_bin}


class RescueCheck(unittest.TestCase):
    """rescue_check: per platform, bko-rescue goes with bko-holt."""

    def check(self, c, plats=("netbsd",), anc=None):
        seen = []

        def ancestor(a, b):
            seen.append((a, b))
            return anc
        bad, warn = R.rescue_check(c, list(plats), ancestor)
        return bad, warn, seen

    def test_the_same_commit_passes_without_git(self):
        bad, warn, seen = self.check({"netbsd": commits(rescue=H40)})
        self.assertEqual((bad, warn, seen), ({}, [], []))

    def test_an_ancestor_passes(self):
        bad, warn, seen = self.check({"netbsd": commits()}, anc=True)
        self.assertEqual((bad, warn), ({}, []))
        self.assertEqual(seen[0], (H40, R40))   # holt's is asked to be an ancestor of rescue's
        # Then the newest floor rescue's has, and holt's has it too.
        self.assertEqual(seen[1:], [("ea96aaaa", R40), ("ea96aaaa", H40)])

    def line(self, order, unknown=()):
        """An ancestor over the commits ORDER, oldest first, each the parent of the next; one in
        UNKNOWN is a commit git doesn't have."""
        def ancestor(a, b):
            if a in unknown or b in unknown:
                return f"fatal: Not a valid commit name {a}"
            return order.index(a) <= order.index(b)
        return ancestor

    def test_holt_without_a_floor_rescue_has_refuses(self):
        """Open question 50: holt-bin an ancestor of rescue-bin, but from before a bko-holt commit
        whose flags or features rescue-bin's bko-rescue passes or asks for: refused, naming the
        newest such floor rescue-bin has."""
        old, new = "1" * 40, "2" * 40
        floors = [f for f, _ in reversed(R.RESCUE_HOLT_FLOORS)]   # oldest first
        cases = [
            # holt before every floor, rescue after them all: the newest named.
            ([old] + floors + [new], "ea96aaaa"),
            # holt with the sftp features, rescue asking for repo_file (bko-backup.md, BB12).
            (floors[:-1] + [old, "ea96aaaa", new], "ea96aaaa"),
            # rescue between --ssh-key and the features: --ssh-key named.
            ([old, "3997e3e5", "e6ad44ee", "b45ce8d2", new, "dd49f613", "ea96aaaa"], "b45ce8d2"),
            # holt with --only-disk and --wipe-secret, rescue with --ssh-key.
            (["3997e3e5", "e6ad44ee", old, "b45ce8d2", new, "dd49f613", "ea96aaaa"], "b45ce8d2"),
            # holt before --only-disk only.
            ([old, "3997e3e5", new, "e6ad44ee", "b45ce8d2", "dd49f613", "ea96aaaa"], "3997e3e5"),
        ]
        for order, named in cases:
            with self.subTest(named=named, order=order):
                bad, warn = R.rescue_check({"netbsd": commits(holt=old, rescue=new)}, ["netbsd"], self.line(order))
                self.assertEqual(warn, [])
                self.assertIn(f"holt-bin's commit 1111111 predates {named} (", bad["netbsd"])
                self.assertIn("which rescue-bin's 2222222 relies on", bad["netbsd"])
                self.assertIn(f"at or after {named} (stick/img-refresh-holt.sh)", bad["netbsd"])

    def test_holt_with_every_floor_rescue_has_passes(self):
        old, new = "1" * 40, "2" * 40
        floors = [f for f, _ in reversed(R.RESCUE_HOLT_FLOORS)]
        for order in (floors + [old, new],                      # both after every floor
                      [old, new] + floors,                      # both before every floor
                      ["3997e3e5", "e6ad44ee", old, new, "b45ce8d2", "dd49f613", "ea96aaaa"]):   # the same floors
            with self.subTest(order=order):
                bad, warn = R.rescue_check({"netbsd": commits(holt=old, rescue=new)}, ["netbsd"], self.line(order))
                self.assertEqual((bad, warn), ({}, []))

    def test_a_floor_git_doesnt_have_is_not_rescues(self):
        """A floor this repository doesn't have (a branch not merged yet) can't be under rescue-bin's
        commit: the older floors are checked."""
        old, new = "1" * 40, "2" * 40
        order = ["3997e3e5", "e6ad44ee", "b45ce8d2", old, new]
        bad, _ = R.rescue_check({"netbsd": commits(holt=old, rescue=new)}, ["netbsd"], self.line(order, unknown=("dd49f613", "ea96aaaa")))
        self.assertEqual(bad, {})
        order = ["3997e3e5", "e6ad44ee", old, "b45ce8d2", new]
        bad, _ = R.rescue_check({"netbsd": commits(holt=old, rescue=new)}, ["netbsd"], self.line(order, unknown=("dd49f613", "ea96aaaa")))
        self.assertIn("predates b45ce8d2", bad["netbsd"])

    def test_a_floor_git_cant_place_under_holt_refuses(self):
        old, new = "1" * 40, "2" * 40

        def ancestor(a, b):
            if (a, b) == ("ea96aaaa", old):
                return "git: timed out"
            return True
        bad, _ = R.rescue_check({"netbsd": commits(holt=old, rescue=new)}, ["netbsd"], ancestor)
        self.assertIn("can't tell whether ea96aaaa is an ancestor of 1111111: git: timed out", bad["netbsd"])

    def test_rescues_older_features_came_after_the_flags(self):
        """Open question 50: bko-rescue (app/mod.rs ONLY_DISK_FEATURES, WIPE_SECRET_FEATURES) takes a
        bko-holt listing an older feature as one with the flag.  Checked here against bko-holt's
        history, not a copy of the table: the commit that first put each such feature in holt/src has
        the flag's commit as an ancestor."""
        src = open(os.path.join(WT, "rescue", "src", "app", "mod.rs")).read()
        flags = {"ONLY_DISK_FEATURES": "3997e3e5", "WIPE_SECRET_FEATURES": "e6ad44ee"}
        for const, flag in flags.items():
            m = re.search(r"pub const %s: &\[&str\] = &\[([^\]]*)\];" % const, src)
            self.assertIsNotNone(m, const)
            names = [x.strip() for x in m.group(1).split(",") if x.strip()]
            consts = {"FIT_FEATURE": "fit_per_disk"}
            names = [consts.get(n, n.strip('"')) for n in names]
            self.assertEqual(names[0], const.split("_FEATURES")[0].lower())
            for name in names[1:]:
                with self.subTest(const=const, feature=name):
                    r = subprocess.run(["git", "-C", WT, "log", "--format=%H", "--reverse", "-S", '"%s"' % name, "--", "holt/src"],
                                       capture_output=True, text=True, timeout=120)
                    first = r.stdout.split()[:1]
                    if r.returncode or not first:
                        self.skipTest(f"no history of {name} here: {r.stderr.strip()[:100]}")
                    a = R.is_ancestor(flag, first[0])
                    if isinstance(a, str):
                        self.skipTest(f"{flag} not in this repository: {a}")
                    self.assertIs(a, True, f"{name} first listed in {first[0][:8]}, which lacks {flag}")

    def test_the_floors_are_in_this_repository_newest_first(self):
        floors = [f for f, _ in R.RESCUE_HOLT_FLOORS]
        for a, b in zip(floors[1:], floors):
            r = R.is_ancestor(a, b)
            if isinstance(r, str):
                self.skipTest(f"{a} or {b} not in this repository: {r}")
            self.assertIs(r, True, f"{a} an ancestor of {b}")

    def test_a_later_holt_refuses(self):
        bad, _, _ = self.check({"netbsd": commits()}, anc=False)
        self.assertIn("neither rescue-bin's bbbbbbb nor an ancestor of it", bad["netbsd"])
        self.assertIn("img-refresh-rescue.sh", bad["netbsd"])

    def test_a_commit_git_doesnt_know_refuses(self):
        bad, _, _ = self.check({"netbsd": commits()}, anc="fatal: Not a valid commit name " + H40)
        self.assertIn("can't tell whether aaaaaaa is an ancestor of bbbbbbb: fatal", bad["netbsd"])

    def test_rescue_without_holt_refuses(self):
        bad, _, _ = self.check({"netbsd": commits(holt=None, holt_bin=False)})
        self.assertEqual(bad, {"netbsd": "rescue-bin has a bko-rescue and holt-bin no bko-holt"})

    def test_rescue_without_its_commit_refuses(self):
        bad, _, _ = self.check({"netbsd": commits(rescue=None)})
        self.assertIn("rescue-bin has no COMMIT", bad["netbsd"])

    def test_holt_without_its_commit_refuses_when_there_is_a_rescue(self):
        bad, _, _ = self.check({"netbsd": commits(holt=None)})
        self.assertIn("holt-bin has no COMMIT", bad["netbsd"])

    def test_holt_without_rescue_refuses(self):
        # (Every image carries bko-rescue since 2026-12-14: no longer a warning.)
        c = {p: commits(rescue=None, rescue_bin=False) for p in ("netbsd", "haiku")}
        bad, warn, _ = self.check(c, plats=("netbsd", "haiku"))
        self.assertEqual(warn, [])
        self.assertEqual(sorted(bad), ["haiku", "netbsd"])
        self.assertEqual(bad["netbsd"], "rescue-bin has no bko-rescue, and every image carries one: build it from "
                                        "aaaaaaaaaaaa (build-holt.sh with HOLT_CRATE=rescue) and fill rescue-bin "
                                        f"(stick/img-refresh-rescue.sh {H40} netbsd)")
        bad, _, _ = self.check({"netbsd": commits(holt=None, rescue=None, rescue_bin=False)})
        self.assertIn("stick/img-refresh-rescue.sh holt-bin's COMMIT netbsd", bad["netbsd"])
        # Neither binary: refused too (a holt-bin without the platform is no image either).
        bad, _, _ = self.check({"netbsd": commits(holt=None, rescue=None, holt_bin=False, rescue_bin=False)})
        self.assertIn("rescue-bin has no bko-rescue", bad["netbsd"])

    def test_only_the_platforms_named_are_checked(self):
        bad, warn, _ = self.check({"netbsd": commits(holt_bin=False), "haiku": commits(rescue=H40)}, plats=("haiku",))
        self.assertEqual((bad, warn), ({}, []))

    def test_facts_without_commits_refuse(self):
        bad, warn, _ = self.check(None, plats=("netbsd", "haiku"))
        self.assertEqual(warn, [])
        self.assertEqual(sorted(bad), ["haiku", "netbsd"])
        self.assertIn("give no bko-holt or bko-rescue commits (an older stick/ there: sync it)", bad["netbsd"])
        self.assertEqual(self.check(None, plats=())[:2], ({}, []))

    def test_rescue_missing(self):
        c = {p: commits() for p in SEVEN}
        self.assertEqual(R.rescue_missing(c, SEVEN), {})
        c["haiku"] = commits(rescue=None, rescue_bin=False)
        del c["illumos"]
        self.assertEqual(sorted(R.rescue_missing(c, SEVEN)), ["haiku", "illumos"])
        self.assertIn("img-refresh-rescue.sh", R.rescue_missing(c, SEVEN)["haiku"])
        self.assertEqual(sorted(R.rescue_missing(None, ("netbsd",))), ["netbsd"])

    def test_is_ancestor_in_this_repository(self):
        head = subprocess.run(["git", "-C", WT, "rev-parse", "HEAD"], capture_output=True, text=True)
        parent = subprocess.run(["git", "-C", WT, "rev-parse", "HEAD~1"], capture_output=True, text=True)
        if head.returncode or parent.returncode:
            self.skipTest("not a git checkout with two commits")
        h, p = head.stdout.strip(), parent.stdout.strip()
        self.assertIs(R.is_ancestor(p, h), True)
        self.assertIs(R.is_ancestor(h, p), False)
        self.assertIsInstance(R.is_ancestor("0" * 40, h), str)


class Plan(unittest.TestCase):
    """The planner: the round's rescue-bin set and rescue_check over the platforms it builds."""

    def world(self, **over):
        g, rows, pvs = TR.fresh_world()
        for h in g:
            g[h]["facts"]["commits"] = {p: dict(commits(), **over) for p in TR.PLATS}
            # (a rescue-bin with binaries has its SHA256SUMS; one without has none)
            g[h]["facts"]["sets"]["rescue-bin"] = "r" * 64 if over.get("rescue_bin", True) else None
        return g, rows

    def plan(self, g, rows, anc=True, opts=None):
        return R.plan_round(g, TR.BUILDERS, "chopin", rows, opts or TR.OPTS, TR.TODAY, TR.TABLE,
                            ancestor=lambda a, b: anc)

    def test_nothing_built_nothing_checked(self):
        g, rows = self.world(holt_bin=False)
        p = self.plan(g, rows)
        self.assertIsNone(p["refused"])
        self.assertEqual(p["warnings"], [])

    def test_no_rescue_bin_on_the_reference_refuses_the_plan(self):
        g, rows = self.world(rescue=None, rescue_bin=False)
        p = self.plan(g, rows)
        self.assertEqual(p["refused"], "the reference chopin has no rescue-bin/SHA256SUMS (every image carries "
                                       "bko-rescue: stick/img-refresh-rescue.sh fills rescue-bin)")
        self.assertEqual(R.render(p), ["img-round plan: refused: " + p["refused"]])

    def test_a_platform_missing_from_rescue_bin_refuses_the_plan_even_unbuilt(self):
        # (Nothing to build: a reused or retested image without bko-rescue would fail its checks.)
        g, rows = self.world()
        for h in g:
            g[h]["facts"]["commits"]["haiku"].update(rescue=None, rescue_bin=False)
        p = self.plan(g, rows)
        self.assertTrue(p["refused"].startswith("bko-rescue missing from chopin's rescue-bin (rescue-tui.md, RT9): "
                                                "haiku: rescue-bin has no bko-rescue"), p["refused"])
        self.assertNotIn("netbsd", p["refused"])
        # Facts from an older stick/ (no commits): every platform.
        g, rows = self.world()
        del g["chopin"]["facts"]["commits"]
        p = self.plan(g, rows)
        self.assertIn("linux: the reference's facts give no bko-rescue (an older stick/ there: sync it)", p["refused"])

    def test_a_built_platform_with_a_later_holt_refuses_the_plan(self):
        g, rows = self.world()
        p = self.plan(g, rows, anc=False, opts={"full": {"netbsd"}, "no_refresh": False})
        self.assertIn("bko-rescue doesn't go with bko-holt (rescue-tui.md, RT9): netbsd: holt-bin's commit",
                      p["refused"])
        self.assertEqual(R.render(p)[0][:26], "img-round plan: refused: b")

    def test_a_built_platform_with_an_ancestor_is_planned(self):
        g, rows = self.world()
        p = self.plan(g, rows, anc=True, opts={"full": {"netbsd"}, "no_refresh": False})
        self.assertIsNone(p["refused"])
        self.assertEqual(p["platforms"]["netbsd"]["action"], "full")

    def test_warnings_are_rendered(self):
        g, rows = self.world()
        p = self.plan(g, rows)
        p["warnings"] = ["a warning"]
        self.assertIn("  warning: a warning", "\n".join(R.render(p)))

    def test_a_mismatched_rescue_bin_refuses_the_plan(self):
        g, rows = self.world()
        g["chopin"]["facts"]["sets"]["rescue-bin"] = "r" * 64
        g["cage"]["facts"]["sets"]["rescue-bin"] = "0" * 64
        p = self.plan(g, rows)
        self.assertIn("cage (rescue-bin)", p["refused"])
        # One builder with a rescue-bin and the reference without one: refused too.
        g, rows = self.world(rescue=None, rescue_bin=False)
        g["cage"]["facts"]["sets"]["rescue-bin"] = "0" * 64
        self.assertIn("cage (rescue-bin)", self.plan(g, rows)["refused"])

    def test_a_rescue_bin_cut_short_refuses_the_plan(self):
        """Review of RT9: binaries and no SHA256SUMS is a refresh cut short, not "no set", though
        every builder's None compares equal."""
        g, rows = self.world()
        for h in g:
            g[h]["facts"]["sets"]["rescue-bin"] = None
        p = self.plan(g, rows)
        self.assertEqual(p["refused"], "rescue-bin has binaries and no SHA256SUMS on chopin, cinqcent, copland, cage, "
                                       "czerny (a refresh cut short): rerun stick/img-refresh-rescue.sh")
        # One builder's binaries alone, all without sums: that builder named.
        g, rows = self.world(rescue=None, rescue_bin=False)
        g["cage"]["facts"]["commits"]["netbsd"]["rescue_bin"] = True
        self.assertIn("no SHA256SUMS on cage (a refresh cut short)", self.plan(g, rows)["refused"])
        # No binaries and no sums: no set, which is refused now (every image carries bko-rescue).
        g, rows = self.world(rescue=None, rescue_bin=False)
        self.assertIn("the reference chopin has no rescue-bin/SHA256SUMS", self.plan(g, rows)["refused"])

    def test_the_rescue_bin_set_is_rendered(self):
        g, rows = self.world()
        for h in g:
            g[h]["facts"]["sets"]["rescue-bin"] = "r" * 64
        self.assertIn("holt-bin hhhhhhhhhhhh, rescue-bin rrrrrrrrrrrr; 2026-11-27)", R.render(self.plan(g, rows))[0])

    def test_build_units_pass_the_plans_rescue_bin(self):
        plan = {"sets": {"bko-bin": "b" * 64, "holt-bin": "h" * 64, "rescue-bin": "r" * 64},
                "deal": [{"host": "cage", "lanes": 1, "units": [{"platform": "netbsd", "action": "full", "minutes": 9}]}],
                "platforms": {"netbsd": {}}}
        env = dict(R.build_units(plan, {})["cage"]["env"])
        self.assertEqual(env["BKO_PLAN_RESCUE_BIN"], "r" * 64)
        plan["sets"]["rescue-bin"] = None
        self.assertEqual(dict(R.build_units(plan, {})["cage"]["env"])["BKO_PLAN_RESCUE_BIN"], "none")
        del plan["sets"]["rescue-bin"]   # (facts from a stick/ before RT9)
        self.assertNotIn("BKO_PLAN_RESCUE_BIN", dict(R.build_units(plan, {})["cage"]["env"]))

    def test_rescue_held_only_when_a_copy_would_roll_dests_back(self):
        row = {"bins": "%s  ./bko-holt\n%s  ./bko-rescue\n" % ("o" * 64, "n" * 64)}
        dest = {"rescue_sums": "s" * 64, "platforms": {"netbsd": {"bko-rescue": "x" * 64}}}
        self.assertIn("neither the plan's set", R.rescue_held(dest, "netbsd", row, "p" * 64))
        self.assertIsNone(R.rescue_held(dest, "netbsd", row, "s" * 64))          # the plan's set
        self.assertIsNone(R.rescue_held(dest, "netbsd", {"bins": "%s  ./bko-holt\n" % ("o" * 64)}, "p" * 64))
        dest["platforms"]["netbsd"]["bko-rescue"] = "n" * 64                          # already the image's
        self.assertIsNone(R.rescue_held(dest, "netbsd", row, "p" * 64))
        dest["platforms"]["netbsd"]["bko-rescue"] = None                              # nothing there to roll back
        self.assertIsNone(R.rescue_held(dest, "netbsd", row, "p" * 64))
        self.assertIsNone(R.rescue_held({"error": "x"}, "netbsd", row, "p" * 64))

    def test_dest_env_names_dests_rescue_bin(self):
        e = dict(R.dest_env([("BKO_WORK", "/p/w")]))
        self.assertEqual(e["BKO_DEST_RESCUE_BIN"], "/p/w/rescue-bin")
        e = dict(R.dest_env([("BKO_WORK", "/p/w"), ("BKO_RESCUE_BIN", "/q/rb")]))
        self.assertEqual(e["BKO_DEST_RESCUE_BIN"], "/q/rb")

    def test_a_fanout_dest_without_the_images_bko_rescue_is_not_refused(self):
        row = {"bins": f"{'1' * 64}  ./restic-bko\n{'2' * 64}  ./bko-holt\n{'3' * 64}  ./bko-rescue\n"}
        dest = {"holt_sums": "h" * 64, "platforms": {"netbsd": {"bko-holt": "2" * 64, "bins": {"restic-bko": "1" * 64}}}}
        self.assertIsNone(R.dest_why(dest, "netbsd", row, "h" * 64))
        dest["platforms"]["netbsd"]["bins"]["restic-bko"] = "9" * 64
        self.assertIn("(restic-bko)", R.dest_why(dest, "netbsd", row, "h" * 64))


class Facts(TI.EnvCase):
    """img_round_facts.py: the rescue-bin set, each platform's commits and bko-rescue's size."""

    def run_facts(self, w):
        r = subprocess.run([sys.executable, os.path.join(w, "stick", "img_round_facts.py")],
                           env=dict(os.environ, BKO_IMG_DIR=os.path.join(self.t, "images")),
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        return R.parse_facts(r.stdout)["facts"]

    def test_no_rescue_bin(self):
        w = TI.make_world(os.path.join(self.t, "a"), rescue=False)
        self.use(w)
        f = self.run_facts(w)
        self.assertIsNone(f["sets"]["rescue-bin"])
        self.assertEqual(f["commits"]["netbsd"], {"holt": "cd" * 20, "holt_bin": True, "rescue": None,
                                                  "rescue_bin": False})
        self.assertNotIn("bko-rescue", f["bin_sizes"]["netbsd"])

    def test_a_rescue_bin(self):
        w = TI.make_world(os.path.join(self.t, "a"), rescue=False)
        self.use(w)
        wr(os.path.join(w, "rescue-bin", "netbsd", "bko-rescue"), "rescue\n", 0o755)
        wr(os.path.join(w, "rescue-bin", "netbsd", "COMMIT"), R40 + "\n")
        wr(os.path.join(w, "rescue-bin", "SHA256SUMS"), "rescue sums\n")
        wr(os.path.join(w, "rescue-bin", "haiku", "COMMIT"), "not a commit\n")
        f = self.run_facts(w)
        self.assertEqual(f["sets"]["rescue-bin"], sha("rescue sums\n"))
        self.assertEqual(f["commits"]["netbsd"], {"holt": "cd" * 20, "holt_bin": True, "rescue": R40,
                                                  "rescue_bin": True})
        self.assertIsNone(f["commits"]["haiku"]["rescue"])
        self.assertEqual(f["bin_sizes"]["netbsd"]["bko-rescue"], 7)


class Inputs(TI.EnvCase):
    """img_inputs.py: bko-rescue among the bins when rescue-bin has it; the swap list's rows."""

    def test_bins_of_takes_bko_rescue_when_there(self):
        w = TI.make_world(os.path.join(self.t, "a"), rescue=False)
        self.use(w)
        before = TI.II.bins_of("netbsd")
        self.assertNotIn("bko-rescue", before)
        wr(os.path.join(w, "rescue-bin", "netbsd", "bko-rescue"), "rescue\n", 0o755)
        after = TI.II.bins_of("netbsd")
        self.assertEqual(after["bko-rescue"], sha("rescue\n"))
        self.assertEqual({k: v for k, v in after.items() if k != "bko-rescue"}, before)
        self.assertEqual(TI.II.bin_sizes("netbsd")["bko-rescue"], 7)
        os.environ["BKO_RESCUE_BIN"] = os.path.join(self.t, "elsewhere")
        try:
            self.assertNotIn("bko-rescue", TI.II.bins_of("netbsd"))
        finally:
            del os.environ["BKO_RESCUE_BIN"]

    def test_every_platform_swaps_a_required_bko_rescue_beside_bko_holt(self):
        for p in SEVEN:
            rows = [r for r in TI.II.swap_rows(p, WT) if r["kind"] == "bin"]
            holt = [r for r in rows if r["path"].endswith("/bko-holt")]
            rescue = [r for r in rows if r["path"].endswith("/bko-rescue")]
            self.assertEqual(len(holt), 1, p)
            self.assertEqual([(r["tree"], r["path"], r["optional"]) for r in rescue],
                             [(holt[0]["tree"], holt[0]["path"][:-len("bko-holt")] + "bko-rescue", False)], p)

    def test_an_image_without_bko_rescue_keeps_its_os_manifest(self):
        # The rows name no path an image before RT9 has: its manifest is as it was (a refresh of it
        # that adds bko-rescue keeps its parent's), and its listing misses only bko-rescue's row.
        lines = ["root\t/usr/local/bin/bko-holt\tf\t0\t0\t755\t" + "1" * 64, "root\t/etc/rc\tf\t0\t0\t644\t" + "2" * 64]
        swaps = TI.II.swap_rows("netbsd", WT)
        old = [s for s in swaps if not s["path"].endswith("/bko-rescue")]
        self.assertEqual(TI.II.os_manifest(lines, swaps)[0], TI.II.os_manifest(lines, old)[0])
        self.assertEqual(set(TI.II.os_manifest(lines, swaps)[1]) - set(TI.II.os_manifest(lines, old)[1]),
                         {"root:/usr/local/bin/bko-rescue"})


class Scripts(unittest.TestCase):
    """The seven platforms' build.sh, checks.sh and manifest.sh, and the layer's."""

    def test_each_build_sh_swaps_and_installs_bko_rescue(self):
        for p in SEVEN[1:]:
            text = rd(os.path.join(STICK, p, "build.sh"))
            self.assertRegex(text, r'(?m)^BINS="[^"]*\bbko-holt bko-rescue"', p)
            # (always: make-img-bsd.sh refuses a build without one, and in/ has it)
            self.assertNotRegex(text, r'\[ ! -f [^]]*in/bko-rescue|if \[ -f "\$here/in/bko-rescue" \]', p)
            self.assertRegex(text, r'(?m)^\s*(install -m [57]55 .*in/bko-rescue|cp .*"\$here/in/bko-rescue")', p)

    def test_each_platforms_checks_run_bko_rescues_three(self):
        for p in SEVEN:
            text = rd(os.path.join(STICK, p, "checks.sh"))
            docs = heredocs(text)
            for name, what in (("bko-rescue", "--version"), ("rescue-tty", "--check-tty"),
                               ("rescue-profile", "--profile")):
                line = [x for x in text.splitlines() if x.startswith(f"check {name} ")]
                self.assertEqual(len(line), 1, (p, name))
                # (or in the helper it calls: a line short enough for the serial console, review of RT9)
                body = line[0]
                m = re.fullmatch(r"check \S+ '(?:ba)?sh /tmp/(bko-[a-z]+\.sh)( [a-z-]+)?'", line[0])
                if m:
                    body = docs[m[1]]
                    if m[2]:
                        (body,) = re.findall(r"(?ms)^%s\)\n.*?;;$" % re.escape(m[2].strip()), body)
                self.assertIn(what, body, (p, name))
                self.assertIn("no bko-rescue on this image (every image has one)\"; exit 1;", body, (p, name))
                self.assertNotIn("RT13", body, (p, name))
            mf = [x for x in rd(os.path.join(STICK, p, "manifest.sh")).splitlines() if x.startswith("mf bin:bko-rescue ")]
            self.assertEqual(len(mf), 1, p)
            self.assertLess(len(mf[0]), 300, p)

    def run_checks(self, stub, plat="linux"):
        """PLAT's three bko-rescue checks, in sh, with bko-rescue a stub (STUB: its body, or None),
        and the helpers checks.sh writes to /tmp (here in a temporary directory, with
        /usr/local/bin that directory's bin)."""
        t = tempfile.mkdtemp(prefix="t2-rt9-checks-")
        self.addCleanup(shutil.rmtree, t, True)
        if stub is not None:
            wr(os.path.join(t, "bin", "bko-rescue"), "#!/bin/sh\n" + stub, 0o755)
        else:
            os.makedirs(os.path.join(t, "bin"))

        def here(x):
            # one pass: T itself may sit under /tmp/ (Linux; a Mac's is /var/folders/...), and
            # /usr/local/bin's replacement must not be rewritten again by /tmp/'s.
            to = {"/usr/local/bin": os.path.join(t, "bin"), "/tmp/": os.path.join(t, "tmp") + "/"}
            return re.sub(r"/usr/local/bin|/tmp/", lambda m: to[m[0]], x)

        text = rd(os.path.join(STICK, plat, "checks.sh"))
        for name, body in heredocs(text).items():
            wr(os.path.join(t, "tmp", name), here(body))
        lines = [here(x) for x in text.splitlines() if re.match(r"check (bko-rescue|rescue-tty|rescue-profile) ", x)]
        script = ('check() { n=$1; shift; if out=$(sh -c "$*" 2>&1); then r=ok; else r=FAIL; fi\n'
                  '          echo "BKO-CHECK $n $r $(echo "$out" | tr \'\\n\' \' \' | cut -c1-400)"; }\n'
                  + "\n".join(lines) + "\n")
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True,
                           env=dict(os.environ, PATH=os.path.join(t, "bin") + ":/usr/bin:/bin"))
        return dict(re.findall(r"BKO-CHECK (\S+) (ok|FAIL)", r.stdout)), r.stdout

    PROFILE = ('case $1 in --version) echo "bko-rescue 0.1.0" ;; --check-tty) echo "check-tty: ok: raw mode set and put back" ;;\n'
               '--profile) printf "os linux\\ntty ttyS0\\nrule %s\\nlines %s\\n" "$RULE" "$LINES" ;; esac\n')

    def test_a_serial_ascii_profile_passes(self):
        stub = 'RULE="a Linux serial console: ttyS0, ASCII, no colour (D3)" LINES="ascii (the rule)"\n' + self.PROFILE
        for p in SEVEN:
            with self.subTest(platform=p):
                got, out = self.run_checks(stub, p)
                self.assertEqual(got, {"bko-rescue": "ok", "rescue-tty": "ok", "rescue-profile": "ok"}, out)
                self.assertIn("rule a Linux serial console", out)

    def test_a_screen_or_utf8_profile_fails(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                got, out = self.run_checks('RULE="the Linux VT" LINES="utf8 (the rule)"\n' + self.PROFILE, p)
                self.assertEqual(got["rescue-profile"], "FAIL", out)
                got, out = self.run_checks('RULE="a Linux serial console: ttyS0" LINES="utf8 (--lines)"\n' + self.PROFILE, p)
                self.assertEqual(got["rescue-profile"], "FAIL", out)

    def test_a_failing_check_tty_fails(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                got, out = self.run_checks('case $1 in --check-tty) echo "check-tty: FAIL: x"; exit 1 ;; esac\n', p)
                self.assertEqual(got["rescue-tty"], "FAIL", out)

    def test_no_bko_rescue_fails(self):
        for p in SEVEN:
            with self.subTest(platform=p):
                got, out = self.run_checks(None, p)
                self.assertEqual(got, {"bko-rescue": "FAIL", "rescue-tty": "FAIL", "rescue-profile": "FAIL"}, out)
                self.assertEqual(out.count("no bko-rescue on this image (every image has one)"), 3)

    def test_no_check_anywhere_lets_an_image_without_bko_rescue_pass(self):
        for f in [os.path.join(STICK, p, "checks.sh") for p in SEVEN] + [
                os.path.join(STICK, "linux", n) for n in ("replug-checks.sh", "toram-repo-checks.sh")]:
            text = rd(f)
            self.assertNotIn("optional until RT13", text, f)
            self.assertNotRegex(text, r"bko-rescue[^\n]*exit 0; }", f)

    def test_the_layer_requires_bko_rescue_with_the_machine_check(self):
        text = rd(os.path.join(STICK, "build-backotter-layer.sh"))
        self.assertIn('f=$BKO_RESCUE_BIN/$BIN_OS/bko-rescue', text)
        self.assertIn('[[ -f $f ]] || die "no $f: every image carries bko-rescue', text)
        self.assertIn('[[ $(elf_machine "$f") == "$ELF_MACHINE" ]] || die "$f is no $BKO_ARCH binary', text)
        self.assertNotIn('rm -f "$1/usr/local/bin/bko-rescue"', text)
        self.assertNotIn("RESCUE=no", text)
        self.assertIn('install -D -o root -g root -m 755 "$BKO_RESCUE_BIN/$BIN_OS/bko-rescue"', text)
        self.assertIn('rescue_v=$(in_root bko-rescue --version)', text)
        # (Checked before OUT_DIR is touched: check_bin_files runs before the first mkdir -p "$OUT".)
        self.assertLess(text.index("\ncheck_bin_files\n"), text.index('mkdir -p "$OUT"'))

    def test_the_layer_refuses_a_missing_bko_rescue_for_either_architecture(self):
        if not BASH:
            self.skipTest("no bash")
        text = rd(os.path.join(STICK, "build-backotter-layer.sh"))
        body = text[text.index("check_bin_files() {"):text.index("\ncheck_bin_files\n")]
        for arch, bin_os, machine in (("amd64", "linux", "3e00"), ("arm64", "linux-arm64", "b700")):
            with self.subTest(arch=arch):
                t = tempfile.mkdtemp(prefix="t2-rt9-layer-")
                self.addCleanup(shutil.rmtree, t, True)
                for d, n in (("bb", "restic-bko"), ("bb", "rustic-bko"), ("hb", "bko-holt")):
                    wr(os.path.join(t, d, bin_os, n), "x\n", 0o755)
                script = ('die() { echo "build-backotter-layer: $*" >&2; exit 1; }\n'
                          f'elf_machine() {{ echo {machine}; }}\nARCHIVERS=(restic-bko rustic-bko)\n'
                          f'BKO_BIN={t}/bb BKO_HOLT_BIN={t}/hb BKO_RESCUE_BIN={t}/rb BIN_OS={bin_os} '
                          f'ELF_MACHINE={machine} BKO_ARCH={arch}\n' + body + "\ncheck_bin_files\necho checked\n")
                r = subprocess.run([BASH, "-c", script], capture_output=True, text=True)
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn(f"no {t}/rb/{bin_os}/bko-rescue: every image carries bko-rescue", r.stderr)
                self.assertIn(f"img-refresh-rescue.sh COMMIT {bin_os}", r.stderr)
                wr(os.path.join(t, "rb", bin_os, "bko-rescue"), "x\n", 0o755)
                wr(os.path.join(t, "hb", bin_os, "COMMIT"), H40 + "\n")
                TI.mondo_files(os.path.join(t, "hb", bin_os), H40)
                r = subprocess.run([BASH, "-c", script], capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stdout), (0, "checked\n"), r.stderr)

    def test_make_img_bsd_requires_bko_rescue(self):
        text = rd(os.path.join(STICK, "make-img-bsd.sh"))
        self.assertIn("BKO_RESCUE_BIN=${BKO_RESCUE_BIN:-$WORK/rescue-bin}", text)
        self.assertIn('[[ -f $BKO_RESCUE_BIN/$PLATFORM/bko-rescue ]] ||\n'
                      '    die "no $BKO_RESCUE_BIN/$PLATFORM/bko-rescue: every image carries bko-rescue', text)
        self.assertIn('\ncp "$BKO_RESCUE_BIN/$PLATFORM/bko-rescue" "$work/in/"\n', text)
        # (Before the builder is touched: the check comes before the work directory and the VM.)
        self.assertLess(text.index('[[ -f $BKO_RESCUE_BIN/$PLATFORM/bko-rescue ]]'), text.index('cp "$BKO_HOLT_BIN'))
        self.assertNotIn("optional until RT13", text)


class ImgOne(unittest.TestCase):
    """img-one.sh with a rescue-bin: bko-bin.sha256's ./bko-rescue, bko-rescue.commit, the
    provenance's rescue_commit, and BKO_PLAN_RESCUE_BIN (C10)."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-rt9-one-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = os.path.join(self.t, "work")
        self.s = os.path.join(self.t, "stick")
        self.path = os.path.join(self.t, "path")
        wr(os.path.join(self.w, "bko-bin", "netbsd", "rustic-bko"), "rustic\n", 0o755)
        wr(os.path.join(self.w, "bko-bin", "BUILD-INFO"), "bko-bin set\n")
        wr(os.path.join(self.w, "bko-bin", "SHA256SUMS"), "sums of bko-bin\n")
        wr(os.path.join(self.w, "holt-bin", "netbsd", "bko-holt"), "holt\n", 0o755)
        wr(os.path.join(self.w, "holt-bin", "netbsd", "COMMIT"), H40 + "\n")
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "sums of holt-bin\n")
        wr(os.path.join(self.s, "make-img-bsd.sh"), TI.BUILD_STUB, 0o755)
        wr(os.path.join(self.s, "boot-test.py"), "print('  ok   tools  all')\n")
        for f in ("img_inputs.py", "img-inputs.tsv", "img-swap.tsv", "boot-modes.sh"):
            shutil.copy2(os.path.join(STICK, f), os.path.join(self.s, f))
        TI.stub_pair(self.s)
        wr(os.path.join(self.path, "flock"), "#!/bin/sh\nexit 0\n", 0o755)
        self.d = os.path.join(self.w, "images", "netbsd")
        os.makedirs(self.d)

    def rescue(self):
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "bko-rescue"), "rescue\n", 0o755)
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "COMMIT"), R40 + "\n")
        wr(os.path.join(self.w, "rescue-bin", "SHA256SUMS"), "sums of rescue-bin\n")

    def run_one(self, **env):
        e = dict(os.environ, BKO_WORK=self.w, S=self.s, PATH=self.path + ":" + os.environ["PATH"],
                 BKO_IMG_RETAIN="0")
        e.pop("BKO_RESCUE_BIN", None)
        e.update(env)
        return subprocess.run([BASH, os.path.join(STICK, "img-one.sh"), "netbsd"], env=e, capture_output=True, text=True)

    def test_with_a_rescue_bin(self):
        self.rescue()
        r = self.run_one(BKO_PLAN_RESCUE_BIN=sha("sums of rescue-bin\n"))
        self.assertEqual(r.returncode, 0, r.stderr + rd(os.path.join(self.d, "result.txt")))
        sums = rd(os.path.join(self.d, "bko-bin.sha256"))
        self.assertIn(f"{sha('rescue' + chr(10))}  ./bko-rescue\n", sums)
        self.assertEqual(rd(os.path.join(self.d, "bko-rescue.commit")), R40 + "\n")
        self.assertEqual(rd(os.path.join(self.d, "bko-holt.commit")), H40 + "\n")
        self.assertIn("bko-rescue from rescue-bin, commit bbbbbbb", rd(os.path.join(self.d, "result.txt")))
        pv = json.loads(rd(os.path.join(self.d, "provenance.json")))
        self.assertEqual(pv["bins"]["rescue_commit"], R40)
        self.assertEqual(pv["bins"]["bko-rescue"], sha("rescue\n"))

    def test_without_one_refused_before_anything_moves(self):
        wr(os.path.join(self.d, "old.img"), "the set before\n")
        for env in ({"BKO_PLAN_RESCUE_BIN": "none"}, {}):
            r = self.run_one(**env)
            self.assertEqual(r.returncode, 5, r.stderr)
            self.assertIn("rescue-bin/netbsd/bko-rescue: every image carries bko-rescue; fill rescue-bin "
                          "(stick/img-refresh-rescue.sh COMMIT netbsd", r.stderr)
            self.assertEqual(os.listdir(self.d), ["old.img"])

    def test_without_its_commit_refused_before_anything_moves(self):
        self.rescue()
        os.remove(os.path.join(self.w, "rescue-bin", "netbsd", "COMMIT"))
        r = self.run_one(BKO_PLAN_RESCUE_BIN=sha("sums of rescue-bin\n"))
        self.assertEqual(r.returncode, 5, r.stderr)
        self.assertIn("rescue-bin/netbsd/bko-rescue has no COMMIT (a refresh cut short)", r.stderr)
        self.assertEqual(os.listdir(self.d), [])

    def test_a_rescue_bin_that_moved_since_the_plan_refuses(self):
        self.rescue()
        for want in ("0" * 64, "none"):
            r = self.run_one(BKO_PLAN_RESCUE_BIN=want)
            self.assertEqual(r.returncode, 5, r.stderr)
            self.assertIn("rescue-bin/SHA256SUMS is", r.stderr)
            self.assertEqual(os.listdir(self.d), [])

    def test_a_rescue_bin_cut_short_is_no_none(self):
        """Review of RT9: bko-rescue there and no SHA256SUMS (img-refresh-rescue.sh removes it
        before its first copy) is unsealed, not "none": refused, nothing moved."""
        self.rescue()
        os.remove(os.path.join(self.w, "rescue-bin", "SHA256SUMS"))
        r = self.run_one(BKO_PLAN_RESCUE_BIN="none")
        self.assertEqual(r.returncode, 5, r.stderr)
        self.assertIn("rescue-bin/netbsd/bko-rescue is there and", r.stderr)
        self.assertIn("(a refresh cut short): rerun stick/img-refresh-rescue.sh", r.stderr)
        self.assertEqual(os.listdir(self.d), [])

    def test_a_rescue_bin_the_plan_had_and_the_host_lost_refuses(self):
        self.rescue()
        os.remove(os.path.join(self.w, "rescue-bin", "SHA256SUMS"))
        r = self.run_one(BKO_PLAN_RESCUE_BIN=sha("sums of rescue-bin\n"))
        self.assertEqual(r.returncode, 5, r.stderr)
        self.assertIn("rescue-bin/SHA256SUMS is missing", r.stderr)


class Pin(unittest.TestCase):
    """t2-host tool img's pin: bko-rescue pinned when it can be had, never stale."""

    def test_pin_bins(self):
        t = tempfile.mkdtemp(prefix="t2-rt9-pin-")
        self.addCleanup(shutil.rmtree, t, True)
        work, pdir = os.path.join(t, "w"), os.path.join(t, "pin")
        os.makedirs(pdir)
        wr(os.path.join(work, "bko-bin", "netbsd", "restic-bko"), "restic\n")
        wr(os.path.join(work, "holt-bin", "netbsd", "bko-holt"), "holt\n")
        want = {"restic-bko": sha("restic\n"), "bko-holt": sha("holt\n"), "bko-rescue": sha("rescue\n")}
        self.assertEqual(tool_img.pin_bins(pdir, "netbsd", want, work), {})
        self.assertFalse(os.path.exists(os.path.join(pdir, "bko-rescue")))
        wr(os.path.join(work, "rescue-bin", "netbsd", "bko-rescue"), "rescue\n")
        self.assertEqual(tool_img.pin_bins(pdir, "netbsd", want, work), {})
        self.assertEqual(rd(os.path.join(pdir, "bko-rescue")), "rescue\n")
        # Review of RT9: an image whose bko-rescue rescue-bin no longer has doesn't keep an
        # earlier image's in the pin (another sha256); still never stale.
        self.assertEqual(tool_img.pin_bins(pdir, "netbsd", dict(want, **{"bko-rescue": sha("newer\n")}), work), {})
        self.assertFalse(os.path.lexists(os.path.join(pdir, "bko-rescue")))
        self.assertEqual(tool_img.pin_bins(pdir, "netbsd", want, work), {})
        self.assertEqual(rd(os.path.join(pdir, "bko-rescue")), "rescue\n")
        os.remove(os.path.join(work, "holt-bin", "netbsd", "bko-holt"))
        os.remove(os.path.join(pdir, "bko-holt"))
        self.assertEqual(list(tool_img.pin_bins(pdir, "netbsd", want, work)), ["bko-holt"])


@unittest.skipUnless(LINUX, "needs flock, GNU stat and sha256sum")
class Refresh(unittest.TestCase):
    """stick/img-refresh-rescue.sh: the rescue-bin set, real or staged."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-rt9-refresh-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = os.path.join(self.t, "w")
        self.src = os.path.join(self.t, "build")
        for p in ("netbsd", "linux"):
            wr(os.path.join(self.src, p, "bko-rescue"), f"rescue {p}\n", 0o755)
            wr(os.path.join(self.src, p, "bko-rescue.abi.txt"), "abi: ok: 40 facts and 12 symbols agree (X 1)\n")
            self.built(p, tests="ok 486" if p == "linux" else "none")
        os.makedirs(os.path.join(self.w, "images"))

    FLAG = " -C llvm-args=-unroll-runtime=false"   # (Rust issue 164297: docs/rust-fault-164297.md)

    def built(self, p, commit=R40, sum=None, tests="none", rust=f"rust=rustc 1.95.0 (x){FLAG}\n"):
        """P's bko-rescue.built, as build-holt.sh writes it."""
        wr(os.path.join(self.src, p, "bko-rescue.built"),
           f"commit={commit}\nsha256={sum or sha(f'rescue {p}' + chr(10))}\ntests={tests}\n{rust}")

    def run_it(self, *plats, **env):
        e = dict(os.environ, BKO_WORK=self.w, RESCUE_BUILD=self.src)
        e.pop("RESCUE_BIN", None)
        e.pop("BKO_ALLOW_NO_UNROLL_FIX", None)
        e.pop("T2_HOST_ROOT", None)
        e.update(env)
        return subprocess.run([BASH, os.path.join(STICK, "img-refresh-rescue.sh"), R40] + list(plats or ("netbsd",)),
                              env=e, capture_output=True, text=True)

    def test_a_refresh_writes_the_binary_its_commit_and_the_sums(self):
        r = self.run_it("netbsd", "linux")
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.w, "rescue-bin")
        self.assertEqual(rd(os.path.join(d, "netbsd", "bko-rescue")), "rescue netbsd\n")
        self.assertEqual(rd(os.path.join(d, "netbsd", "COMMIT")), R40 + "\n")
        self.assertEqual(oct(os.stat(os.path.join(d, "linux", "bko-rescue")).st_mode & 0o777), "0o755")
        self.assertEqual(rd(os.path.join(d, "SHA256SUMS")),
                         f"{sha('rescue linux' + chr(10))}  linux/bko-rescue\n{sha('rescue netbsd' + chr(10))}  netbsd/bko-rescue\n")
        self.assertEqual(sorted(os.listdir(os.path.join(d, "netbsd"))), ["COMMIT", "bko-rescue"])

    def test_all_eight_by_default(self):
        r = subprocess.run([BASH, os.path.join(STICK, "img-refresh-rescue.sh"), R40],
                           env=dict(os.environ, BKO_WORK=self.w, RESCUE_BUILD=self.src), capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("no " + os.path.join(self.src, "linux-arm64", "bko-rescue"), r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w, "rescue-bin")))

    def test_a_staging_set_takes_no_image_lock(self):
        stage = os.path.join(self.t, "stage")
        with open(os.path.join(self.w, "images", ".lock-netbsd"), "w") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.run_it(RESCUE_BIN=stage)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertIn("(a staging set, " + stage + ")", r.stdout)
            self.assertEqual(rd(os.path.join(stage, "netbsd", "COMMIT")), R40 + "\n")
            self.assertFalse(os.path.exists(os.path.join(self.w, "rescue-bin")))
            # The real set is refused while the build holds its lock.
            r = self.run_it()
            self.assertEqual(r.returncode, 2, r.stderr)
            self.assertIn("a build of netbsd is under way", r.stderr)

    def test_a_round_on_this_host_refuses_the_real_set(self):
        with open(os.path.join(self.w, "images", ".round.lock"), "w") as f:
            f.write("r8 mac 1\n")
            f.flush()
            fcntl.flock(f, fcntl.LOCK_EX)
            r = self.run_it()
        self.assertEqual(r.returncode, 2, r.stderr)
        self.assertIn("holds this host", r.stderr)

    def test_a_failed_header_test_refuses(self):
        wr(os.path.join(self.src, "netbsd", "bko-rescue.abi.txt"), "abi: FAIL: ioctl is ioctl in C but x in ours\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 2)
        self.assertIn("header test didn't pass", r.stderr)
        os.remove(os.path.join(self.src, "netbsd", "bko-rescue.abi.txt"))
        r = self.run_it()
        self.assertEqual(r.returncode, 2)
        self.assertIn("bko-rescue.abi.txt", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w, "rescue-bin")))

    def refused(self, *say, plats=()):
        """The refresh refuses, saying each of SAY, and has written nothing."""
        r = self.run_it(*plats)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        for x in say:
            self.assertIn(x, r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w, "rescue-bin")))

    def test_a_build_of_another_commit_refuses(self):
        """COMMIT is typed by hand: the build's own record decides."""
        way = f"build netbsd again (build-holt.sh HOLT_CRATE=rescue) from: git archive {R40} rescue holt/src/json.rs"
        self.built("netbsd", commit=H40)
        self.refused(f"was built from commit {H40}, not {R40}", way)
        self.built("netbsd", commit="unknown")                    # (a checkout's or its rsync copy's)
        self.refused("was built from an unknown commit", "too old to have rescue/COMMIT", "take a later COMMIT", way)
        self.built("netbsd", commit=R40[:12])
        self.refused("was built from commit bbbbbbbbbbbb, not", way)
        os.remove(os.path.join(self.src, "netbsd", "bko-rescue.built"))
        self.refused("nothing says which commit", way)

    def test_a_build_without_the_flag_of_164297_refuses(self):
        for rust in ("", "rust=rustc 1.98.1 (x)\n"):              # (an older build-holt.sh's record; one of no flag)
            self.built("netbsd", rust=rust)
            self.refused("netbsd/bko-rescue's record names no -unroll-runtime=false", "Rust issue 164297")
        r = self.run_it(BKO_ALLOW_NO_UNROLL_FIX="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("netbsd/bko-rescue is without the flag against Rust issue 164297: taken anyway", r.stderr)

    def test_a_binary_its_build_did_not_record_refuses(self):
        wr(os.path.join(self.src, "netbsd", "bko-rescue"), "an older one\n", 0o755)
        self.refused("isn't the binary its build recorded")
        wr(os.path.join(self.src, "netbsd", "bko-rescue.built"), f"commit={R40}\n")
        self.refused("isn't the binary its build recorded")

    def test_bko_rescues_own_tests_must_have_passed_at_the_commit(self):
        for tests in ("none", ""):
            with self.subTest(tests=tests):
                self.built("linux", tests=tests)
                self.refused(f"bko-rescue's own tests have not passed at {R40}", f'now: linux "{tests}"')
                self.refused("own tests have not passed", plats=("linux", "netbsd"))
        # Passed, but at another commit; and no Linux build at all.
        self.built("linux", commit=H40, tests="ok 486")
        self.refused("own tests have not passed")
        shutil.rmtree(os.path.join(self.src, "linux"))
        self.refused("own tests have not passed")
        # Bigfoot's own build says it as well.
        wr(os.path.join(self.src, "linux-arm64", "bko-rescue.built"), f"commit={R40}\nsha256=x\ntests=ok 486\n")
        self.assertEqual(self.run_it().returncode, 0)

        # But a failure at COMMIT in either Linux build is one, whatever the other says.
        self.built("linux", tests="FAIL")
        shutil.rmtree(os.path.join(self.w, "rescue-bin"))
        self.refused(f"own tests failed at {R40}, in the linux build")
        self.refused("own tests failed", plats=("netbsd",))
        self.built("linux", commit=H40, tests="FAIL")             # (another commit's is no matter)
        self.assertEqual(self.run_it("netbsd").returncode, 0)

    @unittest.skipUnless(shutil.which("flock"), "no flock")
    def test_a_build_that_lands_after_the_checks_is_not_taken(self):
        flock = shutil.which("flock")
        wr(os.path.join(self.w, "bin", "flock"),   # (a wait for the set's lock, and a build lands in it)
           f'#!/bin/sh\n[ "$1" != -w ] || echo other >{self.src}/netbsd/bko-rescue\nexec {flock} "$@"\n', 0o755)
        r = self.run_it("netbsd", PATH=os.path.join(self.w, "bin") + os.pathsep + os.environ["PATH"])
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("netbsd: not refreshed", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w, "rescue-bin", "netbsd", "bko-rescue")))

    def test_the_sources_sums_are_checked(self):
        wr(os.path.join(self.src, "SHA256SUMS"), f"{'0' * 64}  netbsd/bko-rescue\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 2)
        self.assertIn("its SHA256SUMS says 000000000000", r.stderr)

    def test_a_tests_root_never_writes_the_real_set(self):
        r = subprocess.run([BASH, os.path.join(STICK, "img-refresh-rescue.sh"), R40, "netbsd"],
                           env=dict(os.environ, T2_HOST_ROOT=os.path.join(self.t, "hr"), RESCUE_BUILD=self.src,
                                    RESCUE_BIN="/home/m/backotter-work/rescue-bin", BKO_WORK=self.w),
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("is the real set", r.stderr)

    def test_bad_usage(self):
        self.assertEqual(self.run_it("netbsd", RESCUE_BUILD=os.path.join(self.t, "none")).returncode, 2)
        self.assertIn("PLATFORM: one of", self.run_it("plan9").stderr)
        r = subprocess.run([BASH, os.path.join(STICK, "img-refresh-rescue.sh"), "abc"], capture_output=True, text=True)
        self.assertIn("COMMIT: 40 hex", r.stderr)


class RescueCommit(unittest.TestCase):
    """rescue/COMMIT: git archive writes the commit into it, so no one types it."""

    def test_git_archive_fills_it_in(self):
        if subprocess.run(["git", "-C", WT, "rev-parse", "HEAD:rescue/COMMIT"], capture_output=True).returncode:
            self.skipTest("no git checkout with rescue/COMMIT committed")
        head = subprocess.run(["git", "-C", WT, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        tar = subprocess.run(["git", "-C", WT, "archive", head, "rescue/COMMIT", "holt/src/json.rs"],
                             capture_output=True, check=True).stdout
        with tarfile.open(fileobj=io.BytesIO(tar)) as t:
            self.assertEqual(t.extractfile("rescue/COMMIT").read().decode(), head + "\n")

    def test_a_checkout_names_none(self):
        # (A tree unpacked from git archive has its commit there.)
        self.assertRegex(rd(os.path.join(WT, "rescue", "COMMIT")), r"\A(\$Format:%H\$|[0-9a-f]{40})\n\Z")
        self.assertIn("\nrescue/COMMIT export-subst\n", rd(os.path.join(WT, ".gitattributes")))


@unittest.skipUnless(LINUX and os.uname().machine in ("x86_64", "aarch64"), "builds on a Linux host")
class RescueBuild(unittest.TestCase):
    """build-holt.sh HOLT_CRATE=rescue on Linux, with a fake cargo: the record beside the binary."""

    BUILD_HOLT = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")
    PLAT = "linux" if os.uname().machine == "x86_64" else "linux-arm64"

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-rt9-build-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.src, self.out, self.logs = (os.path.join(self.t, x) for x in ("src", "out", "logs"))
        wr(os.path.join(self.src, "rescue", "Cargo.toml"), "[package]\n")
        wr(os.path.join(self.src, "rescue", "COMMIT"), R40 + "\n")
        wr(os.path.join(self.src, "rescue", "abi", "check.sh"), 'echo "abi: ${ABI:-ok}"\n[ -z "$ABI" ]\n')
        wr(os.path.join(self.src, "holt", "src", "json.rs"), "\n")
        wr(os.path.join(self.src, "holt", "src", "bip39-english.txt"), "abandon\n")
        wr(os.path.join(self.src, "testvm", "rescue", "fake-bko-holt"), "\n")
        wr(os.path.join(self.t, "bin", "readelf"), '#!/bin/sh\necho "${READELF:-nothing dynamic}"\n', 0o755)
        # cargo build: a bko-rescue that knows its --version; cargo test: $TEST_RC and two result lines.
        wr(os.path.join(self.t, "bin", "cargo"), """#!/bin/sh
case $1 in
build) [ -z "$BUILD_RC" ] || exit $BUILD_RC
    while [ $# -gt 0 ]; do [ "$1" = --target ] && t=$2; shift; done
    [ ! -f "$CARGO_TARGET_DIR/$t/release/bko-rescue" ] || exit 0   # (as cargo, by the sources' times)
    mkdir -p "$CARGO_TARGET_DIR/$t/release"
    printf '#!/bin/sh\\necho bko-rescue 0.1.0\\n# %s\\n' "$(cat COMMIT)" >"$CARGO_TARGET_DIR/$t/release/bko-rescue"
    chmod 755 "$CARGO_TARGET_DIR/$t/release/bko-rescue" ;;
test) [ -f ../testvm/rescue/fake-bko-holt ] && [ -f ../holt/src/bip39-english.txt ] && [ "$TMPDIR" = /tmp ] || exit 9
    [ -z "$LANDS" ] || echo other >"$LANDS"
    [ -n "$NO_TESTS" ] || printf 'test result: ok. %s passed; 0 failed; 0 ignored\\n' 480 6
    [ -z "$TEST_RC" ] || { echo 'test app::x ... FAILED'; exit $TEST_RC; } ;;
esac
""", 0o755)

    def build(self, **env):
        e = {k: v for k, v in os.environ.items() if k not in ("T2_HOST_ROOT", "HOLT_INFO", "HOLT_ABI_CC")}
        tmp = os.path.join(self.t, "tmp")
        os.makedirs(tmp, exist_ok=True)
        # (HOSTNAME's job slice, on Bigfoot, would clear the fake's settings: they go in the fake itself.)
        fake = os.path.join(self.t, "bin", "cargo")
        text = rd(fake)
        wr(fake, text.replace("#!/bin/sh\n", "#!/bin/sh\n" + "".join(f"{k}={v}\n" for k, v in env.items()), 1), 0o755)
        e.update(HOLT_CRATE="rescue", HOLT_SRC=self.src, HOLT_OUT=self.out, HOLT_LOGS=self.logs, TMPDIR=tmp, CARGO=fake,
                 ABI=env.get("ABI", ""), READELF=env.get("READELF", ""),
                 PATH=os.path.join(self.t, "bin") + os.pathsep + e["PATH"])
        try:
            return subprocess.run([BASH, self.BUILD_HOLT, self.PLAT], env=e, capture_output=True, text=True, timeout=120)
        finally:
            wr(fake, text, 0o755)

    def record(self):
        return dict(x.split("=", 1) for x in rd(os.path.join(self.out, "bko-rescue.built")).splitlines())

    def test_the_record(self):
        # The second build is of another commit in the same TMPDIR: never the first one's binary.
        for commit in (R40, H40):
            wr(os.path.join(self.src, "rescue", "COMMIT"), commit + "\n")
            r = self.build()
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            binary = rd(os.path.join(self.out, "bko-rescue"))
            self.assertIn(f"# {commit}\n", binary)
            self.assertEqual(self.record(), {"commit": commit, "sha256": sha(binary), "tests": "ok 486",
                                             "rust": "unknown -C llvm-args=-unroll-runtime=false"})

    def test_the_sum_is_this_builds_own(self):
        # Another build into the same HOLT_OUT lands during the tests: this record is not its.
        self.assertEqual(self.build(LANDS=os.path.join(self.out, "bko-rescue")).returncode, 0)
        self.assertEqual(rd(os.path.join(self.out, "bko-rescue")), "other\n")
        self.assertNotEqual(self.record()["sha256"], sha("other\n"))

    def test_a_checkout_records_no_commit(self):
        wr(os.path.join(self.src, "rescue", "COMMIT"), "$Format:%H$\n")
        self.assertEqual(self.build().returncode, 0)
        self.assertEqual(self.record()["commit"], "unknown")
        os.remove(os.path.join(self.src, "rescue", "COMMIT"))
        self.assertEqual(self.build().returncode, 0)
        self.assertEqual(self.record()["commit"], "unknown")

    def test_a_tree_without_what_the_tests_read_builds_untested(self):
        shutil.rmtree(os.path.join(self.src, "testvm"))
        self.assertEqual(self.build(TEST_RC=1).returncode, 0)
        self.assertEqual(self.record()["tests"], "none")

    def test_failed_tests_are_recorded_and_exit_3(self):
        r = self.build(TEST_RC=101)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("test app::x ... FAILED", r.stderr)
        self.assertIn("bko-rescue's own tests failed", r.stderr)
        self.assertEqual(self.record()["tests"], "FAIL")
        # A run of no tests is no pass.
        r = self.build(NO_TESTS=1)
        self.assertEqual((r.returncode, self.record()["tests"]), (3, "FAIL"), r.stdout + r.stderr)

    def test_a_failed_build_leaves_nothing_of_the_last_one(self):
        self.assertEqual(self.build().returncode, 0)
        self.assertEqual(sorted(os.listdir(self.out)), ["bko-rescue", "bko-rescue.abi.txt", "bko-rescue.built", "bko-rescue.code"])
        # (A call refused before it builds, no TMPDIR here, leaves the last build as it was.)
        r = subprocess.run([BASH, self.BUILD_HOLT, self.PLAT], capture_output=True, text=True, timeout=60,
                           env={"PATH": os.environ["PATH"], "HOME": self.t, "HOLT_CRATE": "rescue", "HOLT_SRC": self.src,
                                "HOLT_OUT": self.out, "HOLT_LOGS": self.logs})
        self.assertEqual((r.returncode, len(os.listdir(self.out))), (2, 4), r.stdout + r.stderr)
        self.assertEqual(self.build(BUILD_RC=1).returncode, 1)
        self.assertEqual(os.listdir(self.out), [])

    def test_one_that_is_not_static_does_not_land(self):
        r = self.build(READELF="'INTERP 0x01'")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("asks for a program interpreter: not static", r.stderr)
        self.assertEqual(os.listdir(self.out), [])

    def test_a_kept_guests_target_is_not_reused_for_a_commit(self):
        """--keep (no guest here: the lines alone): a recorded commit's build gets no older target/."""
        text = rd(self.BUILD_HOLT)
        i = text.index("clean='rm -rf /tmp/rescue && mkdir /tmp/rescue'")
        lines = text[i:text.index("drop_last\n", i)]
        for commit, kept in ((R40, False), ("$Format:%H$", True)):
            wr(os.path.join(self.src, "rescue", "COMMIT"), commit + "\n")
            for keep in ("yes", "no"):
                r = subprocess.run([BASH, "-euc", lines + 'echo "$clean"'], env={"PATH": os.environ["PATH"], "SRC": self.src, "keep": keep},
                                   capture_output=True, text=True)
                self.assertEqual("rm -rf /tmp/rescue && mkdir" in r.stdout, not (kept and keep == "yes"), r.stdout + r.stderr)


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("readelf"), "needs GNU readelf")
class BinCheck(unittest.TestCase):
    """GateTest2's bincheck.sh --rescue: bko-rescue's static and version checks; missing is a SKIP."""

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="t2-rt9-bincheck-")
        self.addCleanup(shutil.rmtree, self.t, True)
        self.rb = os.path.join(self.t, "rescue-bin")
        for p in ("freebsd", "netbsd"):
            d = os.path.join(self.rb, p)
            os.makedirs(d)
            shutil.copy(shutil.which("true"), os.path.join(d, "bko-rescue"))
            with open(os.path.join(d, "bko-rescue"), "ab") as f:
                f.write(b"\0bko-rescue 0.1.0\0")

    def bincheck(self, *args):
        return subprocess.run([BASH, os.path.join(T2, "gate", "bincheck.sh")] + list(args),
                              capture_output=True, text=True)

    def test_version(self):
        r = self.bincheck("version", "--rescue", self.rb, "--rescue-version", "0.1.0")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("PASS version rescue/freebsd/bko-rescue [0.1.0]: holds bko-rescue 0.1.0", r.stdout)
        self.assertIn("SKIP version rescue/linux/bko-rescue: not built (no such file)", r.stdout)
        r = self.bincheck("version", "--rescue", self.rb, "--rescue-version", "0.2.0")
        self.assertEqual(r.returncode, 1)
        self.assertIn("FAIL version rescue/netbsd/bko-rescue [0.1.0]: holds bko-rescue 0.1.0, not 0.2.0", r.stdout)

    def test_static_skips_a_missing_linux_build(self):
        r = self.bincheck("static", "--rescue", self.rb)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(r.stdout.count("SKIP static rescue/"), 2)


RB_W = "backotter-work"


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class PromoteRescue(unittest.TestCase):
    """testvm/promote-bins.sh carries rescue-bin as it carries holt-bin: checked by a manifest,
    under the image locks, refused while a round holds the host; none on the source FAILS the set
    when --sets names it (every image carries bko-rescue; with no --sets it is said, not failed),
    the other sets still going; an unsealed source (no SHA256SUMS, or a bko-rescue without its
    line) goes nowhere; an arm64 host gets linux-arm64/ alone."""

    def setUp(self):
        self.w = RD.World()
        self.addCleanup(self.w.close)
        self.rb = f"{RB_W}/rescue-bin"
        for p in ("linux", "linux-arm64", "freebsd"):
            self.w.put("chopin", f"{self.rb}/{p}/bko-rescue", f"rescue {p}\n", 0o755)
            self.w.put("chopin", f"{self.rb}/{p}/COMMIT", R40 + "\n")
        self.seal()
        self.w.put("chopin", f"{RB_W}/holt-bin/linux/bko-holt", "holt linux\n", 0o755)
        os.makedirs(os.path.join(self.w.home("chopin"), RB_W, "images"))
        for h in ("cage", "bigfoot"):
            os.makedirs(os.path.join(self.w.home(h), RB_W))

    def seal(self, skip=()):
        # (img-refresh-rescue.sh's SHA256SUMS: "SHA256  PLATFORM/bko-rescue", sorted)
        self.w.put("chopin", f"{self.rb}/SHA256SUMS", "".join(
            "%s  %s/bko-rescue\n" % (sha(f"rescue {p}\n"), p)
            for p in sorted(("linux", "linux-arm64", "freebsd")) if p not in skip))

    def pb(self, *args):
        return self.w.run([RD.PROMOTE] + list(args))

    def test_dry_run_then_promote_then_up_to_date(self):
        r = self.pb("--dry-run", "--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage rescue-bin: would copy 7 of 7 files", r.stdout)
        self.assertEqual(os.listdir(os.path.join(self.w.home("cage"), RB_W)), [])
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage rescue-bin: 7 of 7 files copied from chopin, all 7 checked by sha256", r.stdout)
        self.assertEqual(self.w.files("cage", self.rb), self.w.files("chopin", self.rb))
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertIn("cage rescue-bin: up to date (7 files)", r.stdout)

    def test_under_a_locale_that_sorts_otherwise(self):
        # 2026-12-15 (promote-bins.sh --sets holt-bin,rescue-bin all, on Bigfoot): the lists are
        # sorted in C's order, ./SHA256SUMS before ./freebsd/; comm under en_US.UTF-8 called them
        # unsorted ("comm: file 1 is not in sorted order") and could have miscounted.  A copy of
        # one file, and a file there that the source hasn't (README: C puts it before ./freebsd/).
        loc = next((n for n in subprocess.run(["locale", "-a"], capture_output=True, text=True).stdout.split()
                    if n.lower().replace("-", "") == "en_us.utf8"), None) if shutil.which("locale") else None
        if not loc:
            self.skipTest("no en_US.UTF-8 locale here")
        env = {"LC_ALL": loc, "LANG": loc}
        r = self.w.run([RD.PROMOTE, "--sets", "rescue-bin", "cage"], env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage rescue-bin: 7 of 7 files copied from chopin, all 7 checked by sha256", r.stdout)
        self.assertNotIn("sorted order", r.stderr)
        self.w.put("cage", f"{self.rb}/linux/COMMIT", H40 + "\n")
        self.w.put("cage", f"{self.rb}/README", "a file only cage has\n")
        r = self.w.run([RD.PROMOTE, "--dry-run", "--sets", "rescue-bin", "cage"], env=env)
        self.assertIn("cage rescue-bin: would copy 1 of 7 files (./linux/COMMIT); "
                      "1 there that chopin hasn't (./README), kept", r.stdout)
        self.assertNotIn("sorted order", r.stderr)
        r = self.w.run([RD.PROMOTE, "--sets", "rescue-bin", "cage"], env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage rescue-bin: 1 of 7 files copied from chopin, all 7 checked by sha256; "
                      "1 there that chopin hasn't (./README), kept", r.stdout)
        self.assertNotIn("sorted order", r.stderr)
        self.assertEqual(self.w.read("cage", f"{self.rb}/linux/COMMIT"), R40 + "\n")
        r = self.w.run([RD.PROMOTE, "--sets", "rescue-bin", "cage"], env=env)
        self.assertIn("cage rescue-bin: up to date (7 files; 1 there that chopin hasn't (./README), kept)", r.stdout)
        self.assertNotIn("sorted order", r.stderr)

    def test_a_default_promotion_takes_it(self):
        r = self.pb("--dry-run", "cage")
        self.assertIn("promoting bko-bin, cmp-bin, holt-bin, rescue-bin, backup-bin from chopin", r.stdout)
        self.assertIn("cage rescue-bin: would copy 7 of 7 files", r.stdout)

    def test_none_on_the_source_fails_the_set_and_the_rest_goes(self):
        shutil.rmtree(os.path.join(self.w.home("chopin"), self.rb))
        r = self.pb("--sets", "holt-bin,rescue-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("rescue-bin: FAILED: none on chopin (no PLATFORM/bko-rescue in chopin:backotter-work/rescue-bin), "
                      "and every image carries bko-rescue: fill it there first", r.stdout)
        self.assertIn("FAILED: rescue-bin@chopin", r.stdout)
        self.assertIsNotNone(self.w.read("cage", f"{RB_W}/holt-bin/linux/bko-holt"))
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb)))

    def test_none_on_the_source_without_sets_is_said_not_failed(self):
        # (a routine promotion with no --sets: its exit speaks for the sets that went)
        shutil.rmtree(os.path.join(self.w.home("chopin"), self.rb))
        r = self.pb("cage")
        self.assertIn("rescue-bin: NOT PROMOTED: none on chopin", r.stdout)
        self.assertNotIn("rescue-bin@chopin", r.stdout)
        self.assertNotIn("rescue-bin: FAILED", r.stdout)
        self.assertIsNotNone(self.w.read("cage", f"{RB_W}/holt-bin/linux/bko-holt"))
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb)))

    def test_a_refresh_cut_short_goes_nowhere(self):
        os.unlink(os.path.join(self.w.home("chopin"), self.rb, "SHA256SUMS"))
        r = self.pb("--sets", "rescue-bin,holt-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("rescue-bin: FAILED: chopin:backotter-work/rescue-bin isn't sealed", r.stdout)
        self.assertIn("has 3 bko-rescue and no SHA256SUMS", r.stderr)
        self.assertIn("FAILED: rescue-bin@chopin", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb)))
        self.assertIsNotNone(self.w.read("cage", f"{RB_W}/holt-bin/linux/bko-holt"))   # the others still go

    def test_a_bko_rescue_without_its_line_goes_nowhere(self):
        self.seal(skip=("freebsd",))
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("freebsd/bko-rescue has no line in", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb)))

    def test_a_source_whose_sums_dont_check_goes_nowhere(self):
        self.w.put("chopin", f"{self.rb}/linux/bko-rescue", "changed\n", 0o755)
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("rescue-bin: FAILED: a SHA256SUMS in chopin:backotter-work/rescue-bin doesn't check", r.stdout)

    def test_a_round_holding_the_host_refuses_it(self):
        self.w.put("cage", f"{RB_W}/images/.round.lock", "r9 (img-round.sh from mac, since now, pid 1)\n")
        self.w.flag("round-held")
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("cage rescue-bin: REFUSED: image round r9", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb)))

    def test_a_held_image_lock_refuses_that_host(self):
        os.makedirs(os.path.join(self.w.home("cage"), RB_W, "images"))
        self.w.flag("lock-held")
        r = self.pb("--sets", "rescue-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("is held (an image build of", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.rb, "linux")))

    def test_an_arm64_host_gets_linux_arm64_alone(self):
        r = self.pb("--sets", "rescue-bin", "bigfoot")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(sorted(self.w.files("bigfoot", self.rb)), ["linux-arm64/COMMIT", "linux-arm64/bko-rescue"])
        self.assertIn("bigfoot rescue-bin: 2 of 2 files copied from chopin (its arm64 directories: linux-arm64)", r.stdout)



@unittest.skipUnless(LINUX and shutil.which("rsync"), "needs flock, bash 4 and rsync")
class XcopyRescue(unittest.TestCase):
    """stick/img-xcopy.sh brings DEST's rescue-bin along with an image that has a bko-rescue, as
    it brings holt-bin (test_img.XcopyHolt's stubs: an ssh that runs the remote side in a
    directory here, real rsync through it); never a failed platform for it (the image carries its
    own bko-rescue, and no test runs DEST's rescue-bin)."""
    HOLT, RESC = sha("holt\n"), sha("new rescue\n")
    HC, RC = "b" * 40, "c" * 40

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-rt9-xcopy-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w, self.dest = os.path.join(self.t, "w"), os.path.join(self.t, "dest")
        self.stubs = os.path.join(self.t, "path")
        wr(os.path.join(self.stubs, "stat"), "#!/bin/sh\necho 1:1\n", 0o755)
        wr(os.path.join(self.stubs, "ssh"), f"""#!/bin/bash
n=
while [ $# -gt 0 ]; do case $1 in -n) n=1; shift;; -o|-l|-p|-i) shift 2;; -*) shift;; *) break;; esac; done
shift
case "$*" in *cmp-run.sh*|*img-retain.sh*) exit 0;; esac
cd {self.dest} || exit 255
case "$*" in *"bash -s"*) if [ -e {self.t}/hold ]; then exec 9>>w/images/.lock-netbsd; flock 9; sh -c "$*" 9>&-; exit; fi;; esac
if [ -n "$n" ]; then exec sh -c "$*" </dev/null; fi
exec sh -c "$*"
""", 0o755)
        d = os.path.join(self.w, "images", "netbsd")
        wr(os.path.join(d, "done.exit"), "0\n")
        wr(os.path.join(d, "test", "bko.img"), "image\n")
        wr(os.path.join(d, "bko-bin.sha256"), "%s  ./bko-holt\n%s  ./bko-rescue\n" % (self.HOLT, self.RESC))
        wr(os.path.join(d, "bko-holt.commit"), self.HC + "\n")
        wr(os.path.join(d, "bko-rescue.commit"), self.RC + "\n")
        wr(os.path.join(self.w, "holt-bin", "netbsd", "bko-holt"), "holt\n", 0o755)
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "bko-rescue"), "new rescue\n", 0o755)
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "COMMIT"), self.RC + "\n")
        self.dr = os.path.join(self.dest, "w", "rescue-bin")
        wr(os.path.join(self.dest, "w", "images", "netbsd", "done.exit"), "0\n")
        wr(os.path.join(self.dr, "netbsd", "bko-rescue"), "old rescue\n", 0o755)
        wr(os.path.join(self.dr, "netbsd", "COMMIT"), "a" * 40 + "\n")
        wr(os.path.join(self.dr, "linux-arm64", "bko-rescue"), "arm\n", 0o755)
        wr(os.path.join(self.dr, "SHA256SUMS"), "%s  netbsd/bko-rescue\n" % ("0" * 64))
        self.before = rd(os.path.join(self.dr, "SHA256SUMS"))

    def run_it(self, **env):
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=os.path.join(self.t, "state"),
                 BKO_DEST_IMAGES="w/images", PATH=self.stubs + ":" + os.environ["PATH"])
        e.update(env)
        return subprocess.run([BASH, os.path.join(STICK, "img-xcopy.sh"), "dest", "netbsd"], env=e,
                              capture_output=True, text=True)

    def untouched(self):
        self.assertEqual(rd(os.path.join(self.dr, "netbsd", "bko-rescue")), "old rescue\n")
        self.assertEqual(rd(os.path.join(self.dr, "netbsd", "COMMIT")), "a" * 40 + "\n")
        self.assertEqual(sorted(os.listdir(os.path.join(self.dr, "netbsd"))), ["COMMIT", "bko-rescue"])
        self.assertEqual(rd(os.path.join(self.dr, "SHA256SUMS")), self.before)

    def test_dests_rescue_bin_is_the_images(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("netbsd: DEST's holt-bin/netbsd is bko-holt %s" % self.HOLT[:12], r.stdout)
        self.assertIn("netbsd: DEST's rescue-bin/netbsd is bko-rescue %s, commit ccccccc" % self.RESC[:12], r.stdout)
        self.assertEqual((rd(os.path.join(self.dr, "netbsd", "bko-rescue")), rd(os.path.join(self.dr, "netbsd", "COMMIT"))),
                         ("new rescue\n", self.RC + "\n"))
        self.assertEqual(sorted(os.listdir(os.path.join(self.dr, "netbsd"))), ["COMMIT", "bko-rescue"])
        # (img-refresh-rescue.sh's SHA256SUMS: every PLATFORM/bko-rescue there, linux-arm64 too, sorted)
        self.assertEqual(rd(os.path.join(self.dr, "SHA256SUMS")),
                         "%s  linux-arm64/bko-rescue\n%s  netbsd/bko-rescue\n" % (sha("arm\n"), self.RESC))
        self.assertEqual(sorted(os.listdir(self.dr)), ["SHA256SUMS", "linux-arm64", "netbsd"])
        di = os.path.join(self.dest, "w", "images", "netbsd")
        self.assertEqual(rd(os.path.join(di, "bko-rescue.commit")), self.RC + "\n")
        self.assertEqual(rd(os.path.join(di, "done.exit")), "0\n")

    def test_a_dest_without_a_rescue_bin_gets_one(self):
        shutil.rmtree(self.dr)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(rd(os.path.join(self.dr, "SHA256SUMS")), "%s  netbsd/bko-rescue\n" % self.RESC)

    def test_an_image_without_bko_rescue_leaves_dests(self):
        wr(os.path.join(self.w, "images", "netbsd", "bko-bin.sha256"), "%s  ./bko-holt\n" % self.HOLT)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)   # (an older image: a WARNING, still copied)
        self.assertIn("netbsd: WARNING: DEST's rescue-bin/netbsd NOT brought in line with the image (its pin goes "
                      "without bko-rescue): the image has no bko-rescue (built before every image carried one; "
                      "img-publish won't take it): DEST's rescue-bin/netbsd left as it is", r.stderr)
        self.untouched()

    def test_this_hosts_rescue_bin_moved_is_a_warning(self):
        wr(os.path.join(self.w, "rescue-bin", "netbsd", "bko-rescue"), "newer rescue\n", 0o755)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)   # (DEST's rescue-bin: not a failed platform)
        self.assertIn("netbsd: WARNING: DEST's rescue-bin/netbsd NOT brought in line with the image", r.stderr)
        self.assertIn("stick/img-refresh-rescue.sh %s netbsd there" % self.RC, r.stderr)
        self.untouched()
        self.assertEqual(rd(os.path.join(self.dest, "w", "images", "netbsd", "done.exit")), "0\n")
        self.assertEqual(rd(os.path.join(self.dest, "w", "holt-bin", "netbsd", "bko-holt")), "holt\n")

    def test_no_rescue_named_isnt_carried(self):
        r = self.run_it(BKO_XCOPY_NO_RESCUE="freebsd netbsd")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("not carried (BKO_XCOPY_NO_RESCUE)", r.stderr)
        self.untouched()

    def test_only_the_platforms_named_arent_carried(self):
        r = self.run_it(BKO_XCOPY_NO_RESCUE="freebsd")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(rd(os.path.join(self.dr, "netbsd", "bko-rescue")), "new rescue\n")

    def test_a_held_lock_there_leaves_its_rescue_bin(self):
        wr(os.path.join(self.t, "hold"), "")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)   # (holt-bin's failure; bko-rescue's a WARNING)
        self.assertIn("WARNING: DEST's rescue-bin/netbsd NOT brought in line", r.stderr)
        self.assertIn("a build of netbsd holds", r.stderr)
        self.untouched()

    def test_a_bad_copy_there_is_refused(self):
        real = shutil.which("rsync")
        wr(os.path.join(self.stubs, "rsync"), f"""#!/bin/bash
{real} "$@" || exit
case "$*" in *rescue-bin*) for f in {self.dr}/netbsd/.bko-rescue.xcopy.*; do echo torn >"$f"; done;; esac
""", 0o755)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("its copy there is", r.stderr)
        self.untouched()



# img-xcopy.sh's stand-in for FanoutRescue: as test_img_round_run's, and what BKO_XCOPY_NO_RESCUE was.
FAKE_XCOPY_RESCUE = r"""#!/usr/bin/env bash
D=$1; shift
n=${D#*@}; n=${n%%.*}
echo "$HOST $n $* |${BKO_XCOPY_NO_RESCUE:-}|${BKO_DEST_RESCUE_BIN:-}" >>"$FARM/xcopy.calls"
for p; do
    mkdir -p "$FARM/$n/work/images"; rm -rf "$FARM/$n/work/images/$p"
    cp -R "$BKO_WORK/images/$p" "$FARM/$n/work/images/$p"
done
"""


class FanoutRescue(unittest.TestCase):
    """img_round.py's fan-out with images that carry a bko-rescue: every DEST is copied to; one
    whose rescue-bin/P is neither the plan's set nor the image's gets BKO_XCOPY_NO_RESCUE for P
    (img-xcopy.sh then leaves it), said in the round's output, never a refusal."""
    setUp_farm = TRR.Farm.setUp
    restore, p, host, facts, ctx = (TRR.Farm.restore, TRR.Farm.p, TRR.Farm.host, TRR.Farm.facts, TRR.Farm.ctx)

    def setUp(self):
        self.setUp_farm()
        for h in TRR.DESTS:
            self.rescue(h)
        self.sets["rescue-bin"] = sha(rd(self.p("chopin", "work/rescue-bin/SHA256SUMS")))
        lanes = rd(os.path.join(self.t, "stick", "img-lanes.sh")).replace(
            "&& sha256sum ./bko-holt)",
            "&& sha256sum ./bko-holt; [[ ! -f $BKO_WORK/rescue-bin/$p/bko-rescue ]] || "
            "(cd \"$BKO_WORK/rescue-bin/$p\" && sha256sum ./bko-rescue))")
        self.assertIn("rescue-bin", lanes)
        wr(os.path.join(self.t, "stick", "img-lanes.sh"), lanes, 0o755)
        wr(os.path.join(self.t, "stick", "img-xcopy.sh"), FAKE_XCOPY_RESCUE, 0o755)

    def rescue(self, h, text="rescue"):
        rb, sums = self.p(h, "work/rescue-bin"), ""
        for q in TRR.PLATS:
            wr(os.path.join(rb, q, "bko-rescue"), f"{text} {q}\n", 0o755)
            sums += f"{sha(f'{text} {q}' + chr(10))}  {q}/bko-rescue\n"
        wr(os.path.join(rb, "SHA256SUMS"), sums)

    def xcalls(self):
        return [x.split(" ", 2) for x in rd(os.path.join(self.t, "xcopy.calls")).splitlines()]

    def test_every_dest_takes_the_images_bko_rescue(self):
        self.assertEqual(R.do_run(self.ctx()), 0, "\n".join(self.said))
        rnd = TRR.jl(os.path.join(self.t, "mac", "r8", "round.json"))
        for q in TRR.PLATS:
            self.assertEqual(rnd["fanout"][q], {h: "ok" for h in TRR.DESTS}, q)
        calls = self.xcalls()
        self.assertTrue(calls)
        for _, d, rest in calls:
            self.assertEqual(rest.split("|")[1:], ["", ""], (d, rest))   # (no remote_env: no BKO_WORK to name it)
        self.assertFalse(any("kept, the image goes without it" in x for x in self.said), self.said)
        for h in TRR.DESTS:   # (the images carry it: the fake lanes' bko-bin.sha256)
            self.assertIn("./bko-rescue", rd(self.p(h, "work/images/netbsd/bko-bin.sha256")), h)

    def test_a_dest_whose_rescue_bin_moved_keeps_it_and_still_takes_the_image(self):
        self.rescue("choubox", text="newer rescue")
        self.assertEqual(R.do_run(self.ctx()), 0, "\n".join(self.said))
        rnd = TRR.jl(os.path.join(self.t, "mac", "r8", "round.json"))
        for q in TRR.PLATS:
            self.assertEqual(rnd["fanout"][q]["choubox"], "ok", q)
            self.assertTrue(any(f"choubox's rescue-bin/{q} kept, the image goes without it" in x for x in self.said), q)
        for _, d, rest in self.xcalls():
            plats, held = rest.split("|")[0].split(), rest.split("|")[1].split()
            self.assertEqual(held, plats if d == "choubox" else [], (d, rest))



# --- GateTest2's bin layers on rescue-bin (RT9's "GateTest2 doesn't pass --rescue yet") ------------

import test_gate as TG  # noqa: E402
from t2lib import facts_host, gate, gate_judge  # noqa: E402

RSUMS = {"linux": "1" * 64, "linux-arm64": "2" * 64, "freebsd": "3" * 64}
RCOMMITS = {"linux": R40, "linux-arm64": R40, "freebsd": H40}


def rfacts(host="chopin", sums=RSUMS, commits=RCOMMITS):
    f = TG.facts(host)
    f["rescue_bin"] = {"path": "/home/m/backotter-work/rescue-bin", "sums": dict(sums), "commits": dict(commits),
                       "sha256sums": "9" * 64}
    return f


class GateFacts(unittest.TestCase):
    """facts_host.py's rescue_bin part: WORK/rescue-bin's binaries by sha256 and their COMMITs."""

    def test_rescue_bin(self):
        t = tempfile.mkdtemp(prefix="t2-rt9-facts-")
        self.addCleanup(shutil.rmtree, t, True)
        self.assertEqual(facts_host.rescue_bin(t), {"path": os.path.join(t, "rescue-bin"), "sums": {}, "commits": {},
                                                    "sha256sums": None})
        wr(os.path.join(t, "rescue-bin", "netbsd", "bko-rescue"), "nb\n", 0o755)
        wr(os.path.join(t, "rescue-bin", "netbsd", "COMMIT"), R40 + "\n")
        wr(os.path.join(t, "rescue-bin", "linux-arm64", "bko-rescue"), "arm\n", 0o755)   # (no COMMIT: a cut-short refresh)
        wr(os.path.join(t, "rescue-bin", "SHA256SUMS"), "x\n")
        f = facts_host.rescue_bin(t)
        self.assertEqual(f["sums"], {"netbsd": sha("nb\n"), "linux-arm64": sha("arm\n")})
        self.assertEqual(f["commits"], {"netbsd": R40, "linux-arm64": None})
        self.assertEqual(f["sha256sums"], sha("x\n"))

    def test_the_probe_has_the_part(self):
        t = tempfile.mkdtemp(prefix="t2-rt9-facts-")
        self.addCleanup(shutil.rmtree, t, True)
        wr(os.path.join(t, "w", "rescue-bin", "freebsd", "bko-rescue"), "fb\n", 0o755)
        f = facts_host.collect(work=os.path.join(t, "w"), host_root=os.path.join(t, "hr"), home=t)
        self.assertNotIn("rescue_bin", " ".join(f["errors"]))
        self.assertEqual(f["rescue_bin"]["sums"], {"freebsd": sha("fb\n")})


class GateEnv(unittest.TestCase):
    """test_gate's module environment (T2_MAC_ROOT and the rest), for a class here."""

    @classmethod
    def setUpClass(cls):
        TG.setUpModule()

    @classmethod
    def tearDownClass(cls):
        TG.tearDownModule()


class GateKeys(GateEnv):
    """The bin layers key each PLAT/bko-rescue by the host's rescue-bin: its sha256, absent when the
    set hasn't it (optional until RT13), missing when the facts part failed."""
    res = TG.LayerInputs.res

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        TG.LayerInputs.setUpClass.__func__(cls)

    def test_version_abi_and_static_take_the_rescue_bin(self):
        v = self.res("gate:bin:version", rfacts()).inputs["bin"]
        self.assertEqual(v["linux/bko-rescue"], "sha256:" + "1" * 64)
        self.assertEqual(v["linux-arm64/bko-rescue"], "sha256:" + "2" * 64)
        for q in ("netbsd", "openbsd", "dragonfly", "illumos", "haiku"):
            self.assertEqual(v[f"{q}/bko-rescue"], "absent")
        self.assertEqual(self.res("gate:bin:abi", rfacts()).inputs["bin"]["freebsd/bko-rescue"], "sha256:" + "3" * 64)
        st = self.res("gate:bin:static", rfacts()).inputs["bin"]
        self.assertEqual((st["linux/bko-rescue"], st["linux-arm64/bko-rescue"]), ("sha256:" + "1" * 64, "sha256:" + "2" * 64))

    def test_a_refreshed_rescue_bin_makes_them_due(self):
        for cell in ("gate:bin:abi", "gate:bin:static", "gate:bin:version"):
            none = self.res(cell, TG.facts())
            some = self.res(cell, rfacts())
            moved = self.res(cell, rfacts(sums={**RSUMS, "freebsd": "4" * 64, "linux": "5" * 64}))
            self.assertNotEqual(none.key, some.key, cell)
            self.assertNotEqual(some.key, moved.key, cell)
            self.assertEqual(some.key, self.res(cell, rfacts()).key, cell)
            self.assertEqual(none.unknown, [], cell)

    def test_a_failed_part_is_missing(self):
        f = TG.facts()
        f["rescue_bin"] = None
        f["errors"] = ["rescue_bin: OSError: x"]
        r = self.res("gate:bin:version", f)
        self.assertEqual(r.inputs["bin"]["linux/bko-rescue"], "missing")
        self.assertIn("bin/linux/bko-rescue", r.unknown)


class GateRun(GateEnv):
    """gate.run_bin passes --rescue (the host's rescue-bin, when it is a directory there) to every
    bin layer, and to version each platform's expected version, rescue/Cargo.toml at its COMMIT."""

    def io(self, out, versions=None):
        versions = versions if versions is not None else {R40: "0.1.0", H40: "0.1.0"}

        class IO(TG.FakeIO):
            inputs = []

            def sh(self, host, cmd, timeout=60, input=None):
                if input is not None:
                    self.inputs.append(input.decode())
                return super().sh(host, cmd, timeout, input)

            def fetch(self, host, d, names):
                return {"bincheck.out": out, ".exit": "0\n"}

            def local(self, argv, cwd=None, env=None, timeout=None):
                if argv[:2] == ["git", "-C"] and argv[3] == "show":
                    rev, path = argv[4].split(":", 1)
                    if path == "rescue/Cargo.toml":
                        return (0, '[package]\nname = "bko-rescue"\nversion = "%s"\n' % versions[rev]) \
                            if rev in versions else (128, "fatal: bad object")
                    if path.endswith("global.go"):
                        return 0, 'const Version = "0.19.1+backotter.5"\n'
                    if path == "Cargo.toml":
                        return 0, '[package]\nversion = "%s"\n' % ("0.11.4+backotter.7" if rev.startswith("6ccec58")
                                                                   else "0.11.4+backotter.6")
                    return 0, '[package]\nversion = "%s"\n' % ("0.13.0+backotter.6" if rev.startswith("96596bb")
                                                               else "0.13.0+backotter.5")
                return 1, ""
        return IO()

    def ctx(self, f):
        ctx = TG.Ctx()
        ctx.facts["chopin"] = f
        sf = f["sets"]["bko-bin"]
        sf["commits"] = TG.bko_bin_commits()
        sf["sums"]["haiku/rustic-bko"] = "12181a04a6f5143c5265c9ec38ca7af9f6d3ab560882326cf278aebb21386e65"
        return ctx

    def lines(self, **verdicts):
        base = TG.fx("bincheck", "version-bko-bin.out")
        extra = ""
        for q in ("linux", "linux-arm64", "freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku"):
            v = verdicts.get(q.replace("-", "_"), "PASS" if q in RSUMS else "SKIP")
            n = f"rescue/{q}/bko-rescue"
            extra += {"PASS": f"PASS version {n} [0.1.0]: holds bko-rescue 0.1.0\n",
                      "SKIP": f"SKIP version {n}: not built (no such file)\n",
                      "UNEXP": f"SKIP version {n} [0.1.0]: holds bko-rescue 0.1.0; no expected version\n",
                      "FAIL": f"FAIL version {n} [0.0.9]: holds bko-rescue 0.0.9, not 0.1.0\n"}[v]
        return base + extra

    def run_version(self, f, out, versions=None):
        io = self.io(out, versions)
        env, _ = TG.env_with(io, ["gate:bin:version"], self.ctx(f))
        return gate.run_bin(env, "version", "chopin", 1), io

    def test_version_passes_rescue_and_each_platforms_expected_version(self):
        o, io = self.run_version(rfacts(), self.lines())
        self.assertEqual(o.verdict, "PASS", o.fails)
        cmd = [c for c in io.calls if c[0] == "sh" and "bincheck.sh version" in c[2]][0][2]
        self.assertIn("r=/home/m/backotter-work/rescue-bin; [ -d \"$r\" ] || r=;", cmd)
        self.assertIn('${r:+--rescue "$r"}', cmd)
        tsv = [c for c in io.calls if c[0] == "sh" and c[2].startswith("cat >") and "expect.tsv" in c[2]]
        self.assertTrue(tsv)
        self.assertEqual(o.meta["bin"]["rescue"]["commits"], RCOMMITS)

    def test_expect_tsv_has_the_rescue_lines(self):
        _, io = self.run_version(rfacts(), self.lines())
        text = "".join(io.inputs)
        self.assertIn("linux/restic-bko\t0.19.1+backotter.5\t\n", text)
        for q in RSUMS:
            self.assertIn(f"rescue/{q}/bko-rescue\t0.1.0\t\n", text)
        self.assertNotIn("rescue/netbsd/", text)

    def test_no_rescue_bin_is_skips_and_a_pass(self):
        o, _ = self.run_version(TG.facts(), self.lines(linux="SKIP", linux_arm64="SKIP", freebsd="SKIP"))
        self.assertEqual(o.verdict, "PASS", o.fails)
        self.assertEqual(o.needs["rescue/linux/bko-rescue"], "SKIP")

    def test_a_bko_rescue_at_the_wrong_version_fails(self):
        o, _ = self.run_version(rfacts(), self.lines(freebsd="FAIL"))
        self.assertEqual(o.verdict, "FAIL")
        self.assertEqual(o.needs["rescue/freebsd/bko-rescue"], "FAIL")

    def test_a_bko_rescue_whose_commit_isnt_known_is_a_skip_with_a_note(self):
        # (A second controller's checkout before main is pushed: optional until RT13.)
        o, _ = self.run_version(rfacts(), self.lines(freebsd="UNEXP"), versions={R40: "0.1.0"})
        self.assertEqual(o.verdict, "PASS", o.fails)
        self.assertEqual(o.needs["rescue/freebsd/bko-rescue"], "SKIP")
        self.assertIn("rescue/freebsd/bko-rescue: not checked: its COMMIT aaaaaaaaaaaa isn't in the run's checkout", o.note)
        # No COMMIT at all is still unchecked, and fails.
        o, _ = self.run_version(rfacts(commits={**RCOMMITS, "freebsd": None}), self.lines(freebsd="UNEXP"))
        self.assertEqual(o.verdict, "FAIL")
        self.assertIn("rescue/freebsd/bko-rescue: no expected version: rescue-bin/freebsd has no COMMIT", o.fails)

    def test_a_present_bko_rescue_without_a_line_fails(self):
        o, _ = self.run_version(rfacts(), self.lines(linux="SKIP"))   # (bincheck.sh saw none where the facts saw one)
        self.assertEqual(o.needs["rescue/linux/bko-rescue"], "FAIL")
        self.assertIn("rescue/linux/bko-rescue: bincheck.sh gave it no checked result line", o.fails)

    def test_abi_and_static_pass_rescue_too(self):
        for check in ("abi", "static"):
            out = f"PASS {check} rescue/freebsd/bko-rescue: ok\nSKIP {check} rescue/linux/bko-rescue: not built (no such file)\n"
            io = self.io(out)
            env, _ = TG.env_with(io, [f"gate:bin:{check}"], self.ctx(rfacts()))
            o = gate.run_bin(env, check, "chopin", 1)
            self.assertEqual(o.verdict, "PASS", (check, o.fails))
            cmd = [c for c in io.calls if c[0] == "sh" and f"bincheck.sh {check}" in c[2]][0][2]
            self.assertIn('${r:+--rescue "$r"}', cmd)

    def test_a_host_without_the_part_uses_the_default_set(self):
        io = self.io("SKIP abi rescue/freebsd/bko-rescue: not built (no such file)\n")
        env, _ = TG.env_with(io, ["gate:bin:abi"], self.ctx(TG.facts()))
        gate.run_bin(env, "abi", "chopin", 1)
        cmd = [c for c in io.calls if c[0] == "sh" and "bincheck.sh abi" in c[2]][0][2]
        self.assertIn('r="$HOME"/backotter-work/rescue-bin;', cmd)


@unittest.skipUnless(sys.platform.startswith("linux") and shutil.which("readelf"), "needs GNU readelf")
class BinCheckExpect(unittest.TestCase):
    """bincheck.sh version --expect: a rescue/PLAT/bko-rescue line comes before --rescue-version."""
    setUp, bincheck = BinCheck.setUp, BinCheck.bincheck

    def test_version(self):
        e = os.path.join(self.t, "expect.tsv")
        wr(e, "rescue/freebsd/bko-rescue\t0.1.0\t\nrescue/netbsd/bko-rescue\t0.2.0\t\n")
        r = self.bincheck("version", "--rescue", self.rb, "--rescue-version", "0.9.9", "--expect", e)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("PASS version rescue/freebsd/bko-rescue [0.1.0]", r.stdout)
        self.assertIn("FAIL version rescue/netbsd/bko-rescue [0.1.0]: holds bko-rescue 0.1.0, not 0.2.0", r.stdout)
        self.assertIn("SKIP version rescue/linux/bko-rescue: not built (no such file)", r.stdout)


if __name__ == "__main__":
    unittest.main()
