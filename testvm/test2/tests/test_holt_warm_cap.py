"""testvm/holt-warm-host.sh prune --cap GIB: the warm cargo dirs of a host kept within a size, the
builds idle longest first, and never one in use or about to be (test_holt_warm.py has the prune by
age and testvm/holt-warm, which starts this one with each test).
"""

import fcntl
import os
import signal
import subprocess
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_holt_warm import DAY, SIG, HostPrune, age, rd, tag, wr  # noqa: E402


def du_kib(*paths):
    """What PATHS hold on disk, in KiB, as the prune counts it."""
    r = subprocess.run(["du", "-sk", *paths], capture_output=True, text=True, check=True)
    return sum(int(x.split()[0]) for x in r.stdout.splitlines())


def gib(kib):
    """KIB in GiB, for --cap: exact (a KiB is 2^-20 GiB, 20 decimals)."""
    return f"{kib / (1 << 20):.20f}"


def tree(top):
    """Every path under TOP with its mtime."""
    return sorted((os.path.join(d, n), os.lstat(os.path.join(d, n)).st_mtime_ns)
                  for d, dirs, files in os.walk(top) for n in dirs + files)


class Cap(HostPrune):
    """holt-warm-host.sh prune ROOT DAYS|- --cap GIB: over GIB the tags idle longest lose their
    cargo target dirs, one by one, but no tag in use, about to be, or used in the last 2 hours.

    The processes are those of a /proc of the test's own (BKO_HOLT_WARM_PROC), but in the tests
    that say so."""

    H = 1 / 24     # tag()'s DAYS, in hours
    TINY = gib(1)  # a cap of a KiB: whatever may go goes

    def setUp(self):
        super().setUp()
        self.proc = os.path.join(self.t, "proc")
        os.makedirs(os.path.join(self.proc, "self", "fd"))
        self.process(1, "init", cwd="/")
        self.env["BKO_HOLT_WARM_PROC"] = self.proc

    def process(self, pid, *args, **links):
        """A process PID with the command line ARGS, and links cwd, root, exe or fd to the paths given."""
        d = os.path.join(self.proc, str(pid))
        os.makedirs(os.path.join(d, "fd"))
        wr(os.path.join(d, "cmdline"), "".join(a + "\0" for a in args))
        for k, v in links.items():
            os.symlink(v, os.path.join(d, "fd", "3") if k == "fd" else os.path.join(d, k))

    def cap(self, gib_, *args, days="-", **kw):
        return self.prune("--cap", gib_, *args, days=days, **kw)

    def target(self, name):
        return os.path.join(self.root, name, "target")

    def test_idle_longest_first_until_within_the_cap(self):
        # Made in another order than their age's; idle goes by the newest change anywhere in a
        # tag, so "src" (its target is the oldest of all, its src changed 3 days ago) comes third.
        tag(self.root, "c-day", days=1, kib=64)
        tag(self.root, "src", days=30, kib=64)
        t = time.time() - 3 * DAY
        os.utime(os.path.join(self.root, "src", "src", "holt", "Cargo.toml"), (t, t))
        tag(self.root, "a-week", days=7, kib=64)
        tag(self.root, "b-month", days=29, kib=64)
        tag(self.root, "d-hours", days=5 * self.H, kib=64)
        r = self.cap(gib(du_kib(self.root) - 3 * 64), "--dry-run")
        order = [x.split()[2] for x in r.stdout.splitlines() if x.startswith("would prune ")]
        self.assertEqual(order, ["b-month:", "a-week:", "src:"], r.stdout)
        r = self.cap(gib(du_kib(self.root) - 3 * 64))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([x.split()[1] for x in r.stdout.splitlines() if x.startswith("prune ")], order, r.stdout)
        self.assertRegex(r.stdout, r"prune b-month: b-month/target \(\d+ KiB\), idle 696 h\n")
        for name in ("b-month", "a-week", "src"):
            self.assertFalse(os.path.exists(self.target(name)), name)
            self.assertTrue(os.path.isfile(os.path.join(self.root, name, "src", "holt", "Cargo.toml")))
            self.assertEqual(rd(os.path.join(self.root, name, "test.log")), "ok\n")
            self.assertEqual(sorted(os.listdir(os.path.join(self.root, name))), ["src", "test.log"])
        self.assertTrue(self.warm("c-day") and self.warm("d-hours"))
        self.assertNotIn("over the cap", r.stdout)
        self.assertRegex(r.stdout.splitlines()[-1], r"^freed [1-9][0-9]* KiB$")

    def test_the_cap_reached_exactly_is_enough(self):
        for i, name in enumerate(("old", "mid", "new")):
            tag(self.root, name, days=9 - i, kib=16 << i)
        before = tree(self.root)
        r = self.cap(gib(du_kib(self.root)))           # held already
        self.assertEqual((r.returncode, tree(self.root)), (0, before), r.stdout)
        self.assertEqual(r.stdout.splitlines()[-1], "freed 0 KiB")
        old = du_kib(self.target("old"))
        r = self.cap(gib(du_kib(self.root) - old))     # by the oldest alone
        self.assertEqual([self.warm(x) for x in ("old", "mid", "new")], [False, True, True], r.stdout)
        self.assertEqual(r.stdout.splitlines()[-1], f"freed {old} KiB")
        r = self.cap(gib(du_kib(self.root) - 1))       # a KiB over it
        self.assertEqual([self.warm(x) for x in ("old", "mid", "new")], [False, False, True], r.stdout)

    def test_tags_in_use_or_just_used_stay_above_the_cap(self):
        for name in ("cwd", "root", "exe", "fd", "waits", "mounted", "locked", "stamped", "changed", "free"):
            tag(self.root, name)
        for i, link in enumerate(("cwd", "root", "exe", "fd")):
            self.process(100 + i, "x", **{link: os.path.join(self.root, link, "target", "debug")})
        self.process(200, "bash", "/home/m/backotter-work/cmp-run.sh", "--reserve", "2", "4", "bash",
                     f"{self.root}/waits/.holt-warm-host.sh", "test", f"{self.root}/waits", "1.94.1")
        wr(os.path.join(self.proc, "self", "mounts"),
           f"/dev/sda1 {self.root} xfs rw 0 0\n/dev/sdb1 {self.root}/mounted/target/debug ext4 rw 0 0\n")
        lock = os.path.join(self.target("locked"), "debug", ".cargo-lock")
        wr(lock, "")
        age(os.path.join(self.root, "locked"), 10)
        held = open(lock)
        self.addCleanup(held.close)
        fcntl.flock(held, fcntl.LOCK_EX)
        age(os.path.join(self.root, "stamped"), 10)
        wr(os.path.join(self.root, "stamped", ".last-used"), "")
        t = time.time() - 1.9 * 3600
        os.utime(os.path.join(self.root, "stamped", ".last-used"), (t, t))
        os.utime(os.path.join(self.root, "stamped"), (t, t))
        os.utime(os.path.join(self.root, "changed", "src", "holt", "Cargo.toml"), (t, t))
        r = self.cap(self.TINY)
        self.assertEqual(r.returncode, 0, r.stderr)
        for name in ("cwd", "root", "exe", "fd"):
            self.assertIn(f"keep {name}: a process has it open\n", r.stdout)
        self.assertIn("keep waits: a process names it on its command line\n", r.stdout)
        self.assertIn("keep mounted: something is mounted in it\n", r.stdout)
        self.assertIn("keep locked: target/debug/.cargo-lock is held\n", r.stdout)
        self.assertIn("keep the other 2: used or changed in the last 2 hours\n", r.stdout)
        self.assertRegex(r.stdout, r"over the cap still, at \d+\.\d GiB: what is left must stay")
        gone = [x for x in os.listdir(self.root) if not self.warm(x)]
        self.assertEqual(gone, ["free"], r.stdout)

    def test_used_2_hours_ago_is_the_limit(self):
        tag(self.root, "over", days=2.1 * self.H)
        tag(self.root, "under", days=1.9 * self.H)
        r = self.cap(self.TINY)
        self.assertEqual((self.warm("over"), self.warm("under")), (False, True), r.stdout)

    def test_named_by_a_real_process_only(self):
        """The machine's own process list: a test that waits in cmp-run.sh's line for hours, its
        stamp long old, holds its tag by its command line, and no tag whose name only starts so."""
        del self.env["BKO_HOLT_WARM_PROC"]
        for name in ("og2-b1", "og2-b1-1", "og2-b1.x", "og2"):
            tag(self.root, name)
        p = subprocess.Popen([sys.executable, "-c", "import time; print(flush=True); time.sleep(300)", "--reserve", "2", "4",
                              "bash", f"{self.root}//og2-b1/.holt-warm-host.sh", "test", f"{self.root}/og2-b1"],
                             stdout=subprocess.PIPE)
        self.addCleanup(p.stdout.close)
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        p.stdout.readline()
        r = self.cap(self.TINY)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("keep og2-b1: a process names it on its command line\n", r.stdout)
        self.assertEqual([x for x in sorted(os.listdir(self.root)) if self.warm(x)], ["og2-b1"], r.stdout)
        r = self.prune()                               # the days' rule minds it too
        self.assertIn("keep og2-b1: a process names it on its command line\n", r.stdout)
        p.kill()
        p.wait()
        r = self.cap(self.TINY)
        self.assertFalse(self.warm("og2-b1"), r.stdout)

    def test_named_by_another_path_to_the_root(self):
        """A bind mount of the root (chopin's /mnt/chopin-cold/holt-warm) or a symlink to it."""
        for name in ("bind", "link", "free"):
            tag(self.root, name)
        other = os.path.join(self.t, "other-name")
        os.symlink(self.root, other)
        self.process(100, "cargo", "test", cwd=f"/mnt/cold/{os.path.basename(self.root)}/bind/src/holt")
        self.process(101, "sh", "-c", f"cd '{other}/link' && sleep 1")
        r = self.cap(self.TINY, root=other)
        self.assertEqual([self.warm(x) for x in ("bind", "link", "free")], [True, True, False], r.stdout)

    def test_what_cannot_be_read_counts_as_in_use(self):
        tag(self.root, "old")
        os.rename(os.path.join(self.proc, "1"), os.path.join(self.proc, "gone"))    # an empty process list
        r = self.cap(self.TINY)
        self.assertTrue(self.warm("old"), r.stdout)
        self.assertIn("keep old: the open files can't be read\n", r.stdout)

    def test_a_tag_gone_since_it_was_measured_counts_as_gone(self):
        """The janitor deletes whole tags: what it took is off the total, and no other tag goes for it."""
        for name, days in (("a", 9), ("b", 8), ("c", 7)):
            tag(self.root, name, days=days, kib=64)
        self.stand_in("du", 'out=$("$REAL" "$@"); rc=$?\n'
                            f'case "$*" in "-k -d 1 "*) rm -rf "{self.root}/a" ;; esac; echo "$out"; exit $rc')
        r = self.cap(gib(du_kib(self.root) - 1))
        self.assertEqual([self.warm(x) for x in ("a", "b", "c")], [False, True, True], r.stdout)
        self.assertNotIn("over the cap", r.stdout)

    def test_never_the_tag_being_tested(self):
        for name in ("mine", "other"):
            tag(self.root, name)
        r = self.cap(self.TINY, "--own", "mine")
        self.assertEqual((self.warm("mine"), self.warm("other")), (True, False), r.stdout)
        self.assertIn("keep mine: the tag being tested\n", r.stdout)
        r = self.cap(self.TINY, "--own", "mine", days="7")
        self.assertTrue(self.warm("mine"), r.stdout)

    def test_a_tag_used_since_it_was_chosen_stays(self):
        """Everything is looked at again after the last slow step, du, right before the rename."""
        for name in ("a", "b", "c"):
            tag(self.root, name, days={"a": 12, "b": 11, "c": 10}[name])
        self.stand_in("du", f'case "$*" in "-sk "*/a/target) touch "{self.root}/a/.last-used" ;;'
                            f' "-sk "*/b/target) mkdir "{self.proc}/77"; ln -s "{self.target("b")}" "{self.proc}/77/cwd" ;; esac\n'
                            'exec "$REAL" "$@"')
        r = self.cap(self.TINY)
        self.assertIn("keep a: used in the last 2 hours\n", r.stdout)
        self.assertIn("keep b: a process has it open\n", r.stdout)
        self.assertEqual([self.warm(x) for x in ("a", "b", "c")], [True, True, False], r.stdout)

    def test_dry_run_writes_nothing(self):
        for i, name in enumerate(("days", "cap", "stays")):
            tag(self.root, name, days=(20, 5, 4)[i], kib=64)
        wr(os.path.join(self.root, "stays", ".holt-warm-pruned.7.1", "x"), "x" * 65536)
        age(os.path.join(self.root, "stays"), 4)
        before = tree(self.root)
        r = self.cap(gib(du_kib(self.root) - 3 * 64), "--dry-run", days="7")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(tree(self.root), before)
        out = r.stdout.splitlines()
        self.assertRegex(out[0], r"^would prune stays/\.holt-warm-pruned\.7\.1: left by an interrupted prune \(\d+ KiB\)$")
        self.assertEqual([x.split()[2] for x in out if x.startswith("would prune ")][1:], ["days:", "cap:"], r.stdout)
        self.assertRegex(out[-1], r"^would free [1-9]\d* KiB$")

    def test_cap_0_is_none(self):
        for name, days in (("old", 10), ("mid", 3)):
            tag(self.root, name, days=days)
        for args, days, warm in ((("0",), "-", [True, True]), (("0.0", "--whole"), "-", [True, True]),
                                 (("0",), "7", [False, True])):
            r = self.cap(*args, days=days)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual([self.warm("old"), self.warm("mid")], warm, r.stdout)

    def test_the_days_rule_first(self):
        for i, name in enumerate(("days", "a", "b")):
            tag(self.root, name, days=(20, 5, 4)[i], kib=64)
        r = self.cap(gib(du_kib(self.root) - du_kib(self.target("days")) - 1), days="7")
        self.assertRegex(r.stdout, r"(?s)prune days: days/target .*holds 0\.0 GiB, the cap is .*prune a: a/target ")
        self.assertEqual([self.warm(x) for x in ("days", "a", "b")], [False, False, True], r.stdout)

    def test_whole_takes_the_tag(self):
        for name, days in (("old", 10), ("bare", 9), ("new", 0)):
            tag(self.root, name, days=days, target=None if name == "bare" else "target")
        r = self.cap(self.TINY, "--whole")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(os.listdir(self.root), ["new"], r.stdout)

    def test_only_cargos_target_dirs_and_no_symlinks(self):
        elsewhere = tag(self.t, "elsewhere")
        wr(os.path.join(elsewhere, ".holt-warm-pruned.1.1", "x"), "x")
        os.symlink(elsewhere, os.path.join(self.root, "link"))
        t = tag(self.root, "mixed", target=None)
        os.symlink(os.path.join(elsewhere, "target"), os.path.join(t, "target"))
        wr(os.path.join(t, "gocache", "CACHEDIR.TAG"), "Signature: something else\n")
        wr(os.path.join(t, "deep", "fz", "target", "CACHEDIR.TAG"), SIG)
        age(t, 10)
        wr(os.path.join(self.root, "CACHEDIR.TAG"), SIG)   # the root is no tag, whatever is in it
        before = tree(self.t)
        for extra in ((), ("--whole",)):
            r = self.cap(self.TINY, *extra)
            self.assertEqual(r.returncode, 0, r.stderr)
            if not extra:
                self.assertEqual(tree(self.t), before, r.stdout)
                self.assertIn("over the cap still", r.stdout)
        self.assertEqual(sorted(os.listdir(self.root)), ["CACHEDIR.TAG", "link"], r.stdout)
        self.assertTrue(os.path.isfile(os.path.join(elsewhere, "target", "CACHEDIR.TAG")))
        self.assertTrue(os.path.isfile(os.path.join(elsewhere, ".holt-warm-pruned.1.1", "x")))

    def test_renamed_before_it_is_deleted_and_an_interrupted_delete_finished(self):
        """While rm works there is no target dir (a build that starts then is cold, not broken);
        a prune killed there leaves the renamed dirs, and the next prune removes them, whatever the
        tag is doing by then."""
        t = tag(self.root, "old")
        wr(os.path.join(t, "target-185", "CACHEDIR.TAG"), SIG)
        age(t, 10)
        seen = os.path.join(self.t, "rm.log")
        self.stand_in("rm", f'ls -A "{t}" >"{seen}"; echo "$*" >>"{seen}"; kill -9 $PPID; exit 1')
        r = self.cap(self.TINY)
        self.assertEqual(r.returncode, -signal.SIGKILL, r.stdout)
        log = rd(seen).splitlines()
        self.assertFalse({"target", "target-185"} & set(log), log)
        self.assertRegex(log[-1], r"^-rf (\S+/old/\.holt-warm-pruned\.\d+\.\d+ ?){2}$")
        self.assertEqual(len([x for x in os.listdir(t) if x.startswith(".holt-warm-pruned.")]), 2)
        os.unlink(os.path.join(self.bin, "rm"))
        wr(os.path.join(t, "target", "CACHEDIR.TAG"), SIG)  # a test of the tag, meanwhile
        os.makedirs(os.path.join(self.root, ".holt-warm-pruned.5.1", "src"))   # a tag's, by --whole
        r = self.cap(gib(1 << 30))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(sorted(os.listdir(t)), ["src", "target", "test.log"], r.stdout)
        self.assertEqual(os.listdir(self.root), ["old"])

    def test_a_removal_that_fails_is_told_and_does_not_count(self):
        for name, days in (("a", 9), ("b", 8), ("c", 7)):
            tag(self.root, name, days=days, kib=64)
        self.stand_in("rm", 'case "$*" in */a/*) echo "rm: no" >&2; exit 1 ;; esac; exec "$REAL" "$@"')
        r = self.cap(gib(du_kib(self.root) - 1))   # one of them is enough
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertRegex(r.stderr, r"not all of a could be removed: \d+ KiB left")
        self.assertEqual([self.warm(x) for x in ("a", "b", "c")], [False, False, True], r.stdout)
        self.assertEqual(r.stdout.splitlines()[-1], f"freed {du_kib(self.target('c'))} KiB")

    def test_one_prune_at_a_time(self):
        tag(self.root, "old")
        fd = os.open(self.root, os.O_RDONLY)
        fcntl.flock(fd, fcntl.LOCK_EX)
        try:
            for days in ("-", "7"):
                r = self.cap(self.TINY, days=days)
                self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
                self.assertIn("another prune is at work", r.stderr)
            self.assertTrue(self.warm("old"))
        finally:
            os.close(fd)
        self.assertEqual(self.cap(self.TINY).returncode, 0)
        self.assertFalse(self.warm("old"))

    def test_low_priority(self):
        log = os.path.join(self.t, "nice.log")
        self.stand_in("nice", f'echo "$*" >>"{log}"; shift 2; exec "$@"')
        tag(self.root, "old")
        self.cap(self.TINY)
        low = rd(log)
        for cmd in ("du -k -d 1 ", f"find {self.root}/old ", "du -sk ", "rm -rf "):
            self.assertRegex(low, rf"(?m)^-n 19 (ionice -t -c 3 )?{cmd}")

    def test_bad_usage(self):
        for args, days in (((), "-"), (("--cap",), "7"), (("--cap", "x"), "7"), (("--cap", "-1"), "-"),
                           (("--cap", "1e3"), "-"), (("--cap", "80", "--own"), "-"), (("--cap", "80"), "0")):
            self.assertEqual(self.prune(*args, days=days).returncode, 2, (args, days))


if __name__ == "__main__":
    unittest.main()
