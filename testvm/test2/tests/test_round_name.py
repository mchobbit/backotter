"""A ROUND names one build on every host (script audit issue 11): stick/build-round.sh refuses a
name that one of the round's hosts already holds from other commits, naming the host and the
commits, unless --replace says to delete that build; the same commits go on as the same round;
and a round ends by naming every enabled host that still holds another build of its name.
(rel17 was on cage, copland and czerny from one set of commits, on chopin and cinqcent from
another, and one SticTest2 tested both.)

The fake hosts are test_round_dist's, the arm64 host's part test_arm64_builds'."""

import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)

import test_arm64_builds as AB  # noqa: E402
import test_round_dist as RD  # noqa: E402
from t2lib import facts_host  # noqa: E402

BUILD_ROUND = RD.BUILD_ROUND
W = "backotter-work"
OLD = {"restic": "1" * 40, "rustic": "2" * 40, "rustic_core": "3" * 40}   # another build's commits
OLD_TEXT = "restic 111111111111, rustic 222222222222, rustic_core 333333333333"


def hold(w, host, rnd, commits, dirs=("linux",), text="old"):
    """HOST holds a round RND of COMMITS, a restic-bko and a rustic-bko in each of DIRS."""
    b = f"{W}/round{rnd}/bin"
    for d in dirs:
        for n in ("restic-bko", "rustic-bko"):
            w.put(host, f"{b}/{d}/{n}", f"{text} {n} {d}\n", 0o755)
        w.put(host, f"{b}/{d}/restic-commit", f"{commits['restic']} (from src/restic)\n")
        w.put(host, f"{b}/{d}/rustic-commit", f"{commits['rustic']} (local, unpushed, from src/rustic)\n"
              f"rustic_core {commits['rustic_core']} (local, unpushed, from src/rustic_core)\n")
        if d.endswith("-arm64"):
            w.put(host, f"{b}/{d}/SHA256SUMS", w.sums(host, f"{b}/{d}"))
    if not all(d.endswith("-arm64") for d in dirs):
        w.put(host, f"{b}/SHA256SUMS", w.sums(host, b))
    return b


def cut_tar(w, host, on=True):
    """HOST's tar sends 400 KB and stops, as when the ssh drops or the Mac sleeps; ON=False: as ever."""
    if on:
        w.put(host, "bin/tar", f'#!/bin/sh\n{RD.shutil.which("tar")} "$@" | head -c 400000; exit 1\n', 0o755)
    else:
        os.unlink(os.path.join(w.home(host), "bin", "tar"))


def heads(env):
    """{fork: HEAD} of the world's checkouts."""
    return {r: subprocess.run(["git", "-C", os.path.join(env["BKO_GIT"], r), "rev-parse", "HEAD"], check=True,
                              capture_output=True, text=True).stdout.strip() for r in ("restic", "rustic", "rustic_core")}


def text(commits):
    return ", ".join(f"{k} {v[:12]}" for k, v in commits.items())


class Base(unittest.TestCase):
    def setUp(self):
        self.w = RD.World()
        self.addCleanup(self.w.close)

    def refused(self, r, *hosts):
        """R was refused (exit 2) for HOSTS' other build, before any host's part, sync or copy."""
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(" is the name of another build already, on\n", r.stderr)
        self.assertEqual([x.split(":")[0].strip() for x in r.stderr.splitlines() if x.startswith("  ")], list(hosts))
        self.assertIn("--replace to delete the other build there", r.stderr)
        self.assertEqual([x for x in self.w.log() if "--host " in x or x.startswith("rsync") or "mkdir" in x
                          or "rm -rf" in x], [])


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class ABuild(Base):
    """The Mac part of a build over chopin and cinqcent, copied to cage when a test says so."""

    def setUp(self):
        super().setUp()
        self.env = RD.BuildRoundDist.git_trees(self)   # (it uses self.w alone)
        self.head = heads(self.env)
        self.b = f"{W}/roundr2/bin"

    def br(self, *args, env=None):
        return self.w.run([BUILD_ROUND, "--hosts", "chopin,cinqcent"] + list(args), dict(self.env, **(env or {})))

    def ok(self, r):
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return r

    def not_summed(self):
        """The collector wasn't asked for the round's SHA256SUMS, and cage got no copy."""
        self.assertEqual([x for x in self.w.log() if "--sums " in x], [])
        self.assertEqual(self.w.files("cage", self.b), {})

    def test_a_build_host_and_a_dist_host_with_another_build_refuse_it(self):
        hold(self.w, "cinqcent", "r2", OLD)
        hold(self.w, "cage", "r2", dict(self.head, rustic="4" * 40))   # rustic alone moved
        was = {h: self.w.files(h, ".") for h in ("chopin", "cinqcent", "cage")}
        r = self.br("--dist-hosts", "cage", "r2")
        self.refused(r, "cinqcent", "cage")
        self.assertIn(f"  cinqcent: {OLD_TEXT}\n  cage: rustic 444444444444\nand this one is {text(self.head)}.\n",
                      r.stderr)
        for h, f in was.items():
            self.assertEqual(self.w.files(h, "."), f, h)

    def test_a_binary_of_no_known_commit_refuses_it_too(self):
        self.w.put("chopin", f"{self.b}/linux/restic-bko", "whose?\n", 0o755)
        r = self.br("r2")
        self.refused(r, "chopin")
        self.assertIn("  chopin: linux/restic-bko of no known commit\n", r.stderr)
        # ... and so does one beside another build's commits, though this round's are there too
        hold(self.w, "chopin", "r2", self.head, dirs=("netbsd",))
        hold(self.w, "chopin", "r2", OLD, dirs=("openbsd",))
        r = self.br("r2")
        self.refused(r, "chopin")
        self.assertIn("  chopin: restic 111111111111, linux/restic-bko of no known commit, rustic 222222222222, "
                      "rustic_core 333333333333\n", r.stderr)

    def test_a_copy_cut_short_is_resumed(self):
        """A binary without its commit file (or an empty one) beside this round's commits: copied over."""
        for h in ("cinqcent", "cage"):
            hold(self.w, h, "r2", self.head)
            self.w.put(h, f"{self.b}/linux/restic-bko", "restic-b", 0o755)
            self.w.put(h, f"{self.b}/linux/restic-commit", "")
        os.unlink(os.path.join(self.w.home("cage"), self.b, "linux/restic-commit"))
        r = self.ok(self.br("--dist-hosts", "cage", "r2"))
        for h in ("cinqcent", "cage"):
            self.assertEqual(self.w.files(h, self.b), self.w.files("chopin", self.b), h)
        self.assertNotIn("deleted", r.stdout)
        self.assertIn("No other host asked holds another build of roundr2.", r.stdout)

    def test_a_gather_cut_in_a_binary_is_resumed(self):
        """The hosts can't reach each other, and cinqcent's stream to the collector stops in a binary."""
        big = RD.FAKE_PART.replace('echo "$n $d" > "$b/$d/$n"', '{ echo "$n $d"; head -c 600000 /dev/zero; } > "$b/$d/$n"')
        self.assertNotEqual(big, RD.FAKE_PART)
        for h in ("chopin", "cinqcent"):
            self.w.put(h, "w/stick/build-round.sh", big, 0o755)
        self.w.flag("noh2h")
        cut_tar(self.w, "cinqcent")
        r = self.br("r2")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED to bring cinqcent's build-cinqcent.files to chopin", r.stdout)
        cut_tar(self.w, "cinqcent", on=False)
        self.ok(self.br("r2"))
        self.assertEqual(self.w.files("cinqcent", self.b), self.w.files("chopin", self.b))
        self.assertNotIn("bin.part", os.listdir(os.path.join(self.w.home("chopin"), W, "roundr2")))

    def test_a_copy_cut_short_that_isnt_made_again_fails_the_round(self):
        """--only without the cut binary's unit: the round isn't summed or copied with a part of a binary in it."""
        hold(self.w, "chopin", "r2", self.head)
        self.w.put("chopin", f"{self.b}/haiku/rustic-bko", "rustic-b", 0o755)
        r = self.br("--only", "restic", "--dist-hosts", "cage", "r2")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(f"FAILED: chopin:{self.b} still has a copy cut short (haiku/rustic-bko of no known commit): "
                      "run it again without --only, and if it is still there then, with --replace too, "
                      "which deletes roundr2 there first\n", r.stdout)
        self.not_summed()
        self.ok(self.br("--dist-hosts", "cage", "r2"))
        self.assertEqual(self.w.read("cage", f"{self.b}/haiku/rustic-bko"), "rustic-bko haiku\n")

    def test_a_copy_cut_short_that_no_unit_makes_goes_with_replace(self):
        """Every unit was built and it is still there: only --replace clears it, and that is what is said."""
        hold(self.w, "chopin", "r2", self.head)
        self.w.put("chopin", f"{self.b}/plan9/rustic-bko", "rustic-b", 0o755)
        for _ in range(2):
            r = self.br("--dist-hosts", "cage", "r2")
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertIn(f"FAILED: chopin:{self.b} still has a copy cut short (plan9/rustic-bko of no known commit): "
                          "run it again with --replace, which deletes roundr2 there first\n", r.stdout)
            self.not_summed()
        r = self.ok(self.br("--replace", "--dist-hosts", "cage", "r2"))
        self.assertIn("chopin: the other build there under roundr2 deleted (plan9/rustic-bko of no known commit)", r.stdout)
        self.assertNotIn("plan9/rustic-bko", self.w.files("chopin", self.b))
        for h in ("cinqcent", "cage"):
            self.assertEqual(self.w.files(h, self.b), self.w.files("chopin", self.b), h)

    def test_replace_with_only_clears_a_copy_cut_short(self):
        hold(self.w, "chopin", "r2", self.head)
        self.w.put("chopin", f"{self.b}/haiku/rustic-bko", "rustic-b", 0o755)
        self.ok(self.br("--only", "restic", "--replace", "r2"))
        self.assertEqual([f for f in self.w.files("chopin", self.b) if f.endswith("-bko")], ["linux/restic-bko"])

    def test_a_collector_that_doesnt_answer_after_the_gather_fails_the_round(self):
        """No answer isn't "nothing is cut": no SHA256SUMS is made and nothing copied, cut binary there or not."""
        hold(self.w, "chopin", "r2", self.head)
        # chopin's first bash -s after its part (holds, before the sums) ends as an ssh that timed out
        self.w.put("chopin", "bin/bash", '#!/bin/sh\n[ "$*" = -s ] && [ -e built ] && rm built && exit 255\n'
                   f'exec {RD.shutil.which("bash")} "$@"\n', 0o755)
        self.w.put("chopin", "w/stick/build-round.sh",
                   RD.FAKE_PART.replace("[[ $dry == yes ]]", "touch built\n[[ $dry == yes ]]", 1), 0o755)
        for cut in ("rustic-b", None):
            if cut:
                self.w.put("chopin", f"{self.b}/haiku/rustic-bko", cut, 0o755)
            else:
                os.unlink(os.path.join(self.w.home("chopin"), self.b, "haiku/rustic-bko"))
            r = self.br("--only", "restic", "--dist-hosts", "cage", "r2")
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertFalse(os.path.exists(os.path.join(self.w.home("chopin"), "built")))
            self.assertIn("FAILED: can't ask chopin what it holds as roundr2 (ssh m@chopin.local): "
                          "the round isn't summed or copied\n", r.stdout)
            self.not_summed()

    def test_replace_deletes_the_other_build_first(self):
        for h in ("cinqcent", "cage"):
            hold(self.w, h, "r2", OLD, dirs=("linux", "omnios"))   # (omnios: no unit of FAKE_PART's writes it)
        self.w.put("cinqcent", f"{W}/roundr2/check/linux-arm64/restic-bko", "old check\n")
        self.w.put("cinqcent", f"{W}/roundr2/logs/build-round-cinqcent.log", "old log\n")
        r = self.ok(self.br("--replace", "--dist-hosts", "cage", "r2"))
        for h in ("cinqcent", "cage"):
            self.assertIn(f"{h}: the other build there under roundr2 deleted ({OLD_TEXT})", r.stdout)
            self.assertEqual(self.w.files(h, self.b), self.w.files("chopin", self.b), h)
        self.assertNotIn("omnios/rustic-bko", self.w.files("cinqcent", self.b))
        self.assertEqual(self.w.files("cinqcent", f"{W}/roundr2/check"), {})
        self.assertEqual(self.w.read("cinqcent", f"{W}/roundr2/logs/build-round-cinqcent.log"), "old log\n")
        self.assertNotIn("chopin: the other build", r.stdout)
        self.assertIn("No other host asked holds another build of roundr2.", r.stdout)

    def test_the_same_commits_are_the_same_round(self):
        """A round completed in parts: --only one unit, then the rest, then a host more, and once again."""
        self.ok(self.br("--only", "restic", "r2"))
        first = self.w.read("chopin", f"{self.b}/linux/restic-bko")
        self.assertTrue(first)
        self.ok(self.br("--only", "linux,haiku", "r2"))
        self.assertEqual(self.w.read("chopin", f"{self.b}/linux/restic-bko"), first)   # nothing was deleted
        self.ok(self.br("--only", "haiku", "--dist-hosts", "cage", "r2"))
        r = self.ok(self.w.run([BUILD_ROUND, "--dist-only", "--dist-hosts", "cage,copland", "r2"]))
        for h in ("cage", "copland"):
            self.assertEqual(sorted(f for f in self.w.files(h, self.b) if f.endswith("-bko")),
                             ["haiku/rustic-bko", "linux/restic-bko", "linux/rustic-bko"])
        self.assertNotIn("deleted", r.stdout)

    def test_a_dist_host_that_was_down_is_asked_before_its_copy(self):
        """cage doesn't answer when the round starts and does at its copy: its other build isn't copied over."""
        b = hold(self.w, "cage", "r2", OLD)
        was = self.w.files("cage", b)
        self.w.flag("down-cage")
        for h in ("chopin", "cinqcent"):
            self.w.put(h, "w/stick/build-round.sh", RD.FAKE_PART.replace(
                'mkdir -p "$b"\n', 'mkdir -p "$b"\nrm -f "$FAKE_ROOT/down-cage"\n', 1), 0o755)
        r = self.br("--dist-hosts", "cage", "r2")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("cage: can't ask it what it holds as roundr2: it is asked again before its copy", r.stdout)
        self.assertIn(f"cage: FAILED: another build is there under roundr2 ({OLD_TEXT}): not copied over it", r.stdout)
        self.assertEqual(self.w.files("cage", b), was)
        self.assertIn(f"Another build of roundr2 than chopin's is still on:\n  cage: {OLD_TEXT}\n", r.stdout)

    def test_a_build_host_that_cant_be_asked_refuses_it(self):
        self.w.flag("down-cinqcent")
        r = self.br("r2")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("cinqcent: can't ask it what it holds as roundr2", r.stderr)
        self.assertEqual([x for x in self.w.log() if "--host " in x], [])

    def test_the_end_names_every_host_left_with_another_build(self):
        hold(self.w, "copland", "r2", OLD)
        hold(self.w, "czerny", "r2", self.head)                              # the same commits, not these binaries
        hold(self.w, "bigfoot", "r2", OLD, dirs=("linux-arm64",))
        self.w.flag("down-cage")
        r = self.ok(self.br("r2"))
        self.assertIn("Another build of roundr2 than chopin's is still on:\n"
                      f"  copland: {OLD_TEXT}\n"
                      "  czerny: the same commits, other binaries\n"
                      f"  bigfoot: {OLD_TEXT} (chopin's has no arm64 directory to put there)\n"
                      "  (this one there instead: build-round.sh --dist-only --replace --hosts chopin --dist-hosts "
                      "copland,czerny r2)\n"
                      "Couldn't ask what is there under roundr2: cage\n", r.stdout)
        self.assertTrue(r.stdout.splitlines()[-1].startswith("EXPECT_RESTIC_COMMIT="), r.stdout[-300:])
        self.assertEqual(self.w.read("copland", f"{self.b}/linux/restic-bko"), "old restic-bko linux\n")

    def test_a_dry_run_asks_too_and_deletes_nothing(self):
        env = dict(self.env)
        del env["BKO_CAPS"]   # (which stands in for the hosts): each host's bash answers the probe instead
        for h in ("chopin", "cinqcent"):
            self.w.put(h, "bin/bash", '#!/bin/sh\n[ "$*" = -s ] && [ -n "$TC" ] || '
                       f'exec {RD.shutil.which("bash")} "$@"\ncat >/dev/null; echo {RD.ALL_CAPS.replace(",", " ")}\n', 0o755)
        b = hold(self.w, "cinqcent", "r2", OLD)
        was = self.w.files("cinqcent", b)
        args = [BUILD_ROUND, "--dry-run", "--hosts", "chopin,cinqcent"]
        r = self.w.run(args + ["r2"], env)
        self.refused(r, "cinqcent")
        r = self.ok(self.w.run(args + ["--replace", "r2"], env))
        self.assertIn(f"cinqcent: would delete the other build there under roundr2 ({OLD_TEXT})", r.stdout)
        self.assertEqual(self.w.files("cinqcent", b), was)
        self.assertNotIn("is still on:", r.stdout)


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class DistOnly(Base):
    """--dist-only: the round's commits are what its source holds."""

    def br(self, *args):
        return self.w.run([BUILD_ROUND, "--dist-only"] + list(args))

    def test_another_build_there_is_refused_or_replaced(self):
        b = RD.round_bin(self.w)
        hold(self.w, "cage", "r1", OLD, dirs=("linux", "omnios"))
        was = self.w.files("cage", b)
        r = self.br("--dist-hosts", "copland,cage", "r1")
        self.refused(r, "cage")
        self.assertIn("and this one is restic aaaaaaaaaaaa, rustic bbbbbbbbbbbb, rustic_core cccccccccccc.", r.stderr)
        self.assertEqual(self.w.files("cage", b), was)
        self.assertTrue(self.w.untouched("copland"))   # none is copied to
        r = self.br("--dry-run", "--replace", "--dist-hosts", "copland,cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"cage: would delete the other build there under roundr1 ({OLD_TEXT})", r.stdout)
        self.assertEqual(self.w.files("cage", b), was)
        r = self.br("--replace", "--dist-hosts", "copland,cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for h in ("copland", "cage"):
            self.assertEqual(self.w.files(h, b), self.w.files("chopin", b), h)
        # once more: nothing to replace, and nothing left
        r = self.br("--replace", "--dist-hosts", "copland,cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("the other build there under", r.stdout)
        self.assertIn("No other host asked holds another build of roundr1.", r.stdout)

    def test_an_arm64_hosts_other_build_is_refused_or_replaced(self):
        """The arm64 host gets only linux-arm64/, and gives up only another build's directories."""
        b = RD.round_bin(self.w)
        for n in ("restic", "rustic"):
            self.w.put("chopin", f"{b}/linux-arm64/{n}-bko", f"{n} arm64\n", 0o755)
            self.w.put("chopin", f"{b}/linux-arm64/{n}-commit", self.w.read("chopin", f"{b}/linux/{n}-commit"))
        self.w.put("chopin", f"{b}/linux-arm64/SHA256SUMS", self.w.sums("chopin", f"{b}/linux-arm64"))
        self.w.put("chopin", f"{b}/SHA256SUMS", self.w.sums("chopin", b))
        hold(self.w, "bigfoot", "r1", OLD, dirs=("linux-arm64", "linux"))
        self.w.put("bigfoot", f"{W}/roundr1/holt-bin/bko-holt", "not build-round.sh's\n")
        r = self.br("--dist-hosts", "bigfoot", "r1")
        self.refused(r, "bigfoot")
        r = self.br("--replace", "--dist-hosts", "bigfoot", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.files("bigfoot", f"{W}/roundr1"),
                         {"holt-bin/bko-holt": "not build-round.sh's\n",
                          **{f"bin/linux-arm64/{f}": t for f, t in self.w.files("chopin", f"{b}/linux-arm64").items()}})
        self.assertIn("No other host asked holds another build of roundr1.", r.stdout)

    def test_a_source_that_doesnt_check_replaces_nothing(self):
        b = RD.round_bin(self.w)
        self.w.put("chopin", f"{b}/linux/rustic-bko", "changed after SHA256SUMS\n")
        hold(self.w, "cage", "r1", OLD)
        was = self.w.files("cage", b)
        r = self.br("--replace", "--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("has no SHA256SUMS that checks: copied to no host", r.stdout)
        self.assertEqual(self.w.files("cage", b), was)

    def test_no_arm64_directory_that_doesnt_check_replaces_an_arm64_hosts(self):
        """The same for the arm64 host: a directory that doesn't check, the last too, costs it nothing."""
        b = hold(self.w, "chopin", "r1", {"restic": "a" * 40, "rustic": "b" * 40, "rustic_core": "c" * 40},
                 dirs=("linux-arm64", "netbsd-arm64"), text="new")
        good = self.w.read("chopin", f"{b}/netbsd-arm64/rustic-bko")
        self.w.put("chopin", f"{b}/netbsd-arm64/rustic-bko", "changed after SHA256SUMS\n")
        hold(self.w, "bigfoot", "r1", OLD, dirs=("linux-arm64",))
        was = self.w.files("bigfoot", b)
        r = self.br("--replace", "--dist-hosts", "bigfoot", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(f"bigfoot: FAILED: chopin:{b}/netbsd-arm64 has no SHA256SUMS that checks", r.stdout)
        self.assertEqual(self.w.files("bigfoot", b), was)
        self.w.put("chopin", f"{b}/netbsd-arm64/rustic-bko", good, 0o755)
        r = self.br("--replace", "--dist-hosts", "bigfoot", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("(its arm64 binaries only), 8 sums checked there", r.stdout)
        self.assertEqual(self.w.files("bigfoot", b), self.w.files("chopin", b))

    def test_it_ends_by_naming_the_others(self):
        RD.round_bin(self.w)
        hold(self.w, "cinqcent", "r1", OLD)
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"Another build of roundr1 than chopin's is still on:\n  cinqcent: {OLD_TEXT}\n", r.stdout)

    def test_it_ends_by_naming_a_copy_cut_short(self):
        b = RD.round_bin(self.w)
        self.w.put("cinqcent", f"{b}/linux/restic-bko", "restic-b", 0o755)
        self.w.put("cinqcent", f"{b}/freebsd/rustic-commit", self.w.read("chopin", f"{b}/freebsd/rustic-commit"))
        self.w.put("cinqcent", f"{b}/freebsd/rustic-bko", self.w.read("chopin", f"{b}/freebsd/rustic-bko"), 0o755)
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("Another build of roundr1 than chopin's is still on:\n"
                      "  cinqcent: a copy cut short (linux/restic-bko of no known commit)\n", r.stdout)

    def test_a_copy_cut_short_that_the_source_lacks_goes_with_the_command_it_names(self):
        """The copy goes on without --replace, but the cut binary stays: the command at the end clears it."""
        b = RD.round_bin(self.w)
        RD.round_bin(self.w, "cage")
        self.w.put("cage", f"{b}/haiku/rustic-bko", "rustic-b", 0o755)
        left = "  cage: a copy cut short (haiku/rustic-bko of no known commit)\n"
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("deleted", r.stdout)
        self.assertIn(left, r.stdout)
        cmd = "--replace --hosts chopin --dist-hosts cage r1"
        self.assertIn(f"  (this one there instead: build-round.sh --dist-only {cmd})\n", r.stdout)
        r = self.br("--replace", "--dist-hosts", "copland", "r1")   # (said the same way under --replace)
        self.assertIn(left, r.stdout)
        r = self.br(*cmd.split())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage: the other build there under roundr1 deleted (haiku/rustic-bko of no known commit)", r.stdout)
        self.assertEqual(self.w.files("cage", b), self.w.files("chopin", b))
        self.assertIn("No other host asked holds another build of roundr1.", r.stdout)

    def test_a_source_with_a_copy_cut_short_is_copied_nowhere(self):
        """The copy would spread the cut binary, and --replace delete a good build for it."""
        b = RD.round_bin(self.w)   # (whose SHA256SUMS doesn't list the cut one)
        self.w.put("chopin", f"{b}/haiku/rustic-bko", "rustic-b", 0o755)
        hold(self.w, "cage", "r1", OLD)
        was = self.w.files("cage", b)
        for args in ((), ("--replace",), ("--dry-run", "--replace")):
            r = self.br(*args, "--dist-hosts", "copland,cage", "r1")
            self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
            self.assertIn(f"chopin:{b} has a copy cut short (haiku/rustic-bko of no known commit): nothing is copied "
                          "from it. Copy from another host that holds the round (--hosts), or build it again there\n",
                          r.stderr)
            self.assertNotIn("this one there instead", r.stdout)
            self.assertEqual(self.w.files("cage", b), was)
            self.assertTrue(self.w.untouched("copland"))
        # another host's whole copy clears it there
        RD.round_bin(self.w, "cinqcent")
        r = self.br("--replace", "--hosts", "cinqcent", "--dist-hosts", "chopin", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.files("chopin", b), self.w.files("cinqcent", b))
        r = self.br("--dist-hosts", "copland", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_no_command_for_an_arm64_host_without_an_arm64_directory(self):
        """--dist-only --replace to bigfoot works only when the source has what an arm64 host gets."""
        b = RD.round_bin(self.w)
        hold(self.w, "bigfoot", "r1", OLD, dirs=("linux-arm64",))
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("Another build of roundr1 than chopin's is still on:\n"
                      f"  bigfoot: {OLD_TEXT} (chopin's has no arm64 directory to put there)\n", r.stdout)
        self.assertNotIn("this one there instead", r.stdout)
        # with one, the command is given, and does it
        for n in ("restic", "rustic"):
            self.w.put("chopin", f"{b}/linux-arm64/{n}-bko", f"{n} arm64\n", 0o755)
            self.w.put("chopin", f"{b}/linux-arm64/{n}-commit", self.w.read("chopin", f"{b}/linux/{n}-commit"))
        self.w.put("chopin", f"{b}/linux-arm64/SHA256SUMS", self.w.sums("chopin", f"{b}/linux-arm64"))
        self.w.put("chopin", f"{b}/SHA256SUMS", self.w.sums("chopin", b))
        r = self.br("--dist-hosts", "cage", "r1")
        cmd = "--replace --hosts chopin --dist-hosts bigfoot r1"
        self.assertIn(f"  bigfoot: {OLD_TEXT}\n  (this one there instead: build-round.sh --dist-only {cmd})\n", r.stdout)
        r = self.br(*cmd.split())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("No other host asked holds another build of roundr1.", r.stdout)

    def test_an_arm64_hosts_first_copy_cut_in_a_binary_is_resumed(self):
        """It goes by tar through the Mac: nothing of a stream that stops in a binary is left in bin."""
        b = hold(self.w, "chopin", "r1", {"restic": "a" * 40, "rustic": "b" * 40, "rustic_core": "c" * 40},
                 dirs=("linux-arm64",), text="new" * 100000)
        cut_tar(self.w, "chopin")
        r = self.br("--dist-hosts", "bigfoot", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(f"bigfoot: FAILED to copy {b}/linux-arm64 from chopin", r.stdout)
        self.assertEqual(self.w.files("bigfoot", f"{W}/roundr1"), {})
        cut_tar(self.w, "chopin", on=False)
        r = self.br("--dist-hosts", "bigfoot", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.files("bigfoot", f"{W}/roundr1"),
                         {f"bin/{f}": t for f, t in self.w.files("chopin", b).items()})
        self.assertTrue(os.access(os.path.join(self.w.home("bigfoot"), b, "linux-arm64", "restic-bko"), os.X_OK))

    def test_a_copy_with_fewer_or_more_binaries_is_no_other_build(self):
        """mx25holes1: arm64 was added to it on two hosts, whose SHA256SUMS (and restic-commit, written
        again by every build) then weren't the others', though each binary the others have is theirs."""
        same = self.w.read("chopin", f"{RD.round_bin(self.w)}/linux/rustic-commit")
        b = RD.round_bin(self.w, extra={"linux-arm64/rustic-bko": "arm64\n", "linux-arm64/rustic-commit": same})
        RD.round_bin(self.w, "cinqcent", extra={"restic-commit": "abc, the build before\n",
                                                "haiku/rustic-bko": "haiku\n", "haiku/rustic-commit": same})
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotEqual(self.w.read("cinqcent", f"{b}/SHA256SUMS"), self.w.read("chopin", f"{b}/SHA256SUMS"))
        self.assertIn("No other host asked holds another build of roundr1.", r.stdout)

    def test_a_source_without_the_round_names_nobody(self):
        hold(self.w, "cinqcent", "r1", OLD)
        r = self.br("--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("has no SHA256SUMS that checks: copied to no host", r.stdout)
        self.assertNotIn("still on", r.stdout)


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class Arm64(Base):
    """The arm64 host holds a round's arm64 directories alone, under the same rule."""

    setUp, br, parts = AB.BuildRoundArm64.setUp, AB.BuildRoundArm64.br, AB.BuildRoundArm64.parts

    def test_the_arm64_host_with_another_build_refuses_it(self):
        b = hold(self.w, "bigfoot", "r2", OLD, dirs=("linux-arm64",))
        was = self.w.files("bigfoot", b)
        r = self.br("--arch", "arm64", "r2")
        self.refused(r, "bigfoot")
        self.assertIn(f"  bigfoot: {OLD_TEXT}\n", r.stderr)
        self.assertEqual((self.parts(), self.w.files("bigfoot", b)), ([], was))
        r = self.br("--replace", "--arch", "arm64", "r2")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.read("bigfoot", f"{b}/linux-arm64/SHA256SUMS"),
                         self.w.read("chopin", f"{b}/linux-arm64/SHA256SUMS"))
        self.assertIn("No other host asked holds another build of roundr2.", r.stdout)

    def test_arm64_added_to_a_round_of_the_same_commits(self):
        self.assertEqual(self.br("r2").returncode, 0)
        r = self.br("--arch", "arm64", "r2")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.read("chopin", f"{self.b}/linux/restic-bko"), "restic-bko amd64\n")   # kept
        self.assertIn("./linux-arm64/rustic-bko", self.w.read("cinqcent", f"{self.b}/SHA256SUMS"))
        self.assertIn("No other host asked holds another build of roundr2.", r.stdout)

    def test_a_copy_cut_short_of_the_other_arch(self):
        """A round without --arch makes no linux-arm64 again, nor one of arm64 alone linux."""
        self.assertEqual(self.br("r2").returncode, 0)
        for arch, d, n in (("amd64", "linux-arm64", "rustic"), ("arm64", "linux", "restic")):
            for fix in (["--arch", "all"], ["--arch", arch, "--replace"]):
                self.w.put("chopin", f"{self.b}/{d}/{n}-bko", "cut", 0o755)
                self.w.put("chopin", f"{self.b}/{d}/{n}-commit", "")
                r = self.br("--arch", arch, "r2")
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn(f"still has a copy cut short ({d}/{n}-bko of no known commit): run it again with --arch all, "
                              "and if it is still there then, with --replace too, which deletes roundr2 there first\n",
                              r.stdout)
                r = self.br(*fix, "r2")
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertNotEqual(self.w.read("chopin", f"{self.b}/{d}/{n}-bko"), "cut")


class AHostsPart(unittest.TestCase):
    """--host by hand: the host's own part keeps to the rule too."""

    def setUp(self):
        self.home = tempfile.mkdtemp(prefix="t2-round-")
        self.addCleanup(RD.shutil.rmtree, self.home, True)
        self.r = os.path.join(self.home, W, "roundr2")
        for d in ("restic", "rustic", "rustic_core"):
            os.makedirs(os.path.join(self.r, "src", d))
        for f, t in (("restic-bko", "old\n"), ("restic-commit", OLD["restic"] + " (from src/restic)\n")):
            os.makedirs(os.path.join(self.r, "bin", "linux"), exist_ok=True)
            with open(os.path.join(self.r, "bin", "linux", f), "w", encoding="utf-8") as h:
                h.write(t)

    def part(self, *args, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("BKO_", "RESTIC_", "RUSTIC_")) and k != "SRC"}
        e.update(HOME=self.home, BKO_HOSTS_JSON=RD.FARM_HOSTS, **env)
        return subprocess.run(["bash", BUILD_ROUND, "--host", "chopin", "--units", "restic"] + list(args) + ["r2"],
                              env=e, capture_output=True, text=True, timeout=120)

    def bin(self):
        return sorted(os.listdir(os.path.join(self.r, "bin", "linux"))) if os.path.isdir(
            os.path.join(self.r, "bin", "linux")) else []

    def test_by_hand(self):
        new = {"RESTIC_COMMIT": "5" * 40, "RUSTIC_COMMIT": "6" * 40, "RUSTIC_CORE_COMMIT": "7" * 40}
        r = self.part(**new)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("roundr2/bin holds another build (restic 111111111111), and this one is restic 555555555555, "
                      "rustic 666666666666, rustic_core 777777777777", r.stderr)
        self.assertEqual((self.bin(), os.path.exists(os.path.join(self.r, "logs"))),
                         (["restic-bko", "restic-commit"], False))
        # the same commit is no other build, nor is a copy cut short beside it: the part goes on,
        # to the digests it wasn't given
        with open(os.path.join(self.r, "bin", "linux", "rustic-bko"), "w", encoding="utf-8") as h:
            h.write("rustic-b")
        r = self.part(**dict(new, RESTIC_COMMIT=OLD["restic"]))
        self.assertIn("RESTIC_DIGEST, RESTIC_TREE_DIGEST, RUSTIC_DIGEST and RUSTIC_CORE_DIGEST are needed", r.stdout + r.stderr)
        self.assertEqual(self.bin(), ["restic-bko", "restic-commit", "rustic-bko"])
        r = self.part("--replace", **new)
        self.assertIn("roundr2/bin deleted (restic 111111111111, linux/rustic-bko of no known commit)", r.stdout)
        self.assertEqual(self.bin(), [])

    def test_replace_by_hand_clears_a_copy_cut_short(self):
        with open(os.path.join(self.r, "bin", "linux", "rustic-bko"), "w", encoding="utf-8") as h:
            h.write("rustic-b")
        r = self.part("--replace", RESTIC_COMMIT=OLD["restic"], RUSTIC_COMMIT="6" * 40, RUSTIC_CORE_COMMIT="7" * 40)
        self.assertIn("roundr2/bin deleted (linux/rustic-bko of no known commit)", r.stdout)
        self.assertEqual(self.bin(), [])


class Sums(unittest.TestCase):
    """The SHA256SUMS a host's own part ends with: a binary they list is a whole one to t2
    (facts_host.round_complete), so a copy cut short is in none.  The real part, of a unit that
    FAILs for want of a Go: it sums what the round's bin holds all the same."""

    def setUp(self):
        self.w = RD.World()
        self.addCleanup(self.w.close)
        self.b = f"{W}/roundr2/bin"
        self.d = os.path.join(self.w.home("chopin"), self.b)
        for d in ("restic", "rustic", "rustic_core"):
            os.makedirs(os.path.join(self.w.home("chopin"), W, "roundr2", "src", d))
        for arch in ("amd64", "arm64"):
            for d, bins in facts_host.ROUND_PLATS[arch]:
                for n in bins:
                    self.put(f"{d}/{n}", f"{n} {d}\n")
                    self.put(f"{d}/{n[:-4]}-commit", OLD[n[:-4]] + " (from src)\n")
        self.put("build-hosts", "chopin\n")   # the round's one builder, and so its collector

    def put(self, rel, text):
        self.w.put("chopin", f"{self.b}/{rel}", text)

    def part(self):
        """The part's output, and {the directory of a SHA256SUMS: the files it lists}, each as it is there."""
        r = self.w.run([BUILD_ROUND, "--host", "chopin", "--units", "restic", "r2"],
                       {"HOME": self.w.home("chopin"), "BKO_GO": "/nonexistent/go", "BKO_UNVERIFIED": "1",
                        **{k.upper() + "_COMMIT": v for k, v in OLD.items()}})
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("no go\n", r.stdout)
        return r.stdout, self.listed()

    def listed(self):
        out = {}
        for d in ("", "linux-arm64/"):
            got = dict(reversed(l.split("  ./")) for l in self.w.read("chopin", f"{self.b}/{d}SHA256SUMS").splitlines())
            self.assertEqual(got, {f: RD.sha(self.w.read("chopin", f"{self.b}/{d}{f}")) for f in got})
            out[d] = set(got)
        return out

    def test_a_whole_round(self):
        out, sums = self.part()
        self.assertNotIn("left out", out)
        self.assertEqual(sums["linux-arm64/"], {"restic-bko", "restic-commit", "rustic-bko", "rustic-commit"})
        self.assertEqual(sums[""] - {"restic-commit"},   # (that one the part makes, of linux's)
                         {f for f in self.w.files("chopin", self.b) if f.endswith(("-bko", "-commit")) and "/" in f})
        self.assertEqual((facts_host.round_missing(self.d), facts_host.round_complete(self.d)), ([], True))

    def test_a_copy_cut_short_is_no_part_of_the_round(self):
        whole = self.part()[1]
        self.put("haiku/rustic-bko", "rustic-b")
        os.unlink(os.path.join(self.d, "haiku/rustic-commit"))
        self.put("linux-arm64/rustic-bko", "rust")
        self.put("linux-arm64/rustic-commit", "")
        out, sums = self.part()
        self.assertIn("left out of SHA256SUMS: a copy cut short (haiku/rustic-bko of no known commit, "
                      "linux-arm64/rustic-bko of no known commit)\n", out)
        self.assertEqual(whole[""] - sums[""], {"haiku/rustic-bko", "haiku/rustic-commit", "linux-arm64/rustic-bko"})
        self.assertEqual(whole["linux-arm64/"] - sums["linux-arm64/"], {"rustic-bko"})
        self.assertEqual(facts_host.round_missing(self.d),
                         ["haiku: rustic-bko not in SHA256SUMS", "linux-arm64: rustic-bko not in SHA256SUMS"])
        self.assertFalse(facts_host.round_complete(self.d))
        # nor does --sums, by hand, put it back: it lists the same files, and says why
        r = self.w.run([BUILD_ROUND, "--sums", "r2"], {"HOME": self.w.home("chopin")})
        self.assertEqual((r.returncode, self.listed(), facts_host.round_complete(self.d)), (0, sums, False), r.stdout + r.stderr)
        self.assertIn("left out of SHA256SUMS: a copy cut short (haiku/rustic-bko of no known commit, ", r.stdout)

    def test_nothing_but_a_copy_cut_short(self):
        """The arm64 directory's list is then an empty one, and made all the same."""
        for f in os.listdir(os.path.join(self.d, "linux-arm64")):
            os.unlink(os.path.join(self.d, "linux-arm64", f))
        self.put("linux-arm64/rustic-bko", "r")
        self.assertEqual(self.part()[1]["linux-arm64/"], set())


if __name__ == "__main__":
    unittest.main()
