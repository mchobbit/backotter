"""A warm tag that leaves its host: testvm/holt-warm test moves an idle one from an overloaded host
to one with little to do, after it has asked the old host (testvm/holt-warm-host.sh idle), where
what can't be told counts as in use.  What it leaves there goes as any idle tag's does: by the cap
(test_holt_warm_cap.py) or by the janitor.
"""

import fcntl
import json
import os
import re
import subprocess
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import test_holt_warm_cap  # noqa: E402  (the module: a test class imported by name would run here too)
from test_holt_warm import FAR, HOST_SH, SIG, HostPrune, MacSide, age, rd, tag, wr  # noqa: E402

tree = test_holt_warm_cap.tree
MIN = 1 / 1440   # tag()'s and age()'s DAYS, in minutes


def crashes(times, count, only, prints=""):
    """The body of a stand-in that a signal kills the first TIMES times it is called with ONLY in its arguments,
    after it has printed PRINTS; else it is the real one.  File COUNT gets a line each time it is killed."""
    return f"""if [[ " $* " == *'{only}'* && $(cat '{count}' 2>/dev/null | wc -l) -lt {times} ]]; then
    echo killed >>'{count}'
    printf '%s' '{prints}'
    ulimit -c 0
    kill -ABRT $$
fi
exec "$REAL" "$@\""""


def own_proc(test):
    """A /proc of TEST's own, for BKO_HOLT_WARM_PROC: process 1 is in it, and Cap.process adds others."""
    test.proc = os.path.join(test.t, "proc")
    os.makedirs(os.path.join(test.proc, "self", "fd"))
    test_holt_warm_cap.Cap.process(test, 1, "init", cwd="/")
    return test.proc


class Idle(HostPrune):
    """holt-warm-host.sh idle ROOT TAG MINUTES: exit 0 for a tag that nothing uses or that isn't there,
    1 for all else.  The script comes on stdin, as holt-warm sends it.

    The processes are those of a /proc of the test's own.  This nice fails, for nothing here may
    run at the lowest priority: a test waits for the answer, on a host that is overloaded."""

    process = test_holt_warm_cap.Cap.process

    def setUp(self):
        super().setUp()
        self.env["BKO_HOLT_WARM_PROC"] = own_proc(self)
        self.stand_in("nice", "exit 9")

    def run_idle(self, *args, script=None):
        return subprocess.run(["bash", "-s", "--", "idle", *args], input=script or rd(HOST_SH),
                              capture_output=True, text=True, timeout=120, env=self.env)

    def idle(self, name, minutes="5", root=None, script=None):
        """The status and the answer for tag NAME."""
        r = self.run_idle(root or self.root, name, minutes, script=script)
        return r.returncode, r.stdout

    def test_nothing_uses_it(self):
        tag(self.root, "t", days=6 * MIN)
        tag(self.root, "t2", days=0)   # its name starts with the other's, and it is in use
        self.process(100, "cargo", "test", cwd=f"{self.root}/t2/src/holt")
        before = tree(self.t)
        self.assertEqual(self.idle("t"), (0, "free\n"))
        self.assertEqual(self.idle("not-there"), (0, "not there\n"))
        self.assertEqual(self.idle("t", minutes="7"), (1, "changed in the last 7 minutes\n"))
        self.assertEqual(self.idle("t2"), (1, "changed in the last 5 minutes\n"))
        self.assertEqual(tree(self.t), before, "idle has written something")

    def test_in_use(self):
        for name in ("cwd", "root", "exe", "fd", "waits", "mounted", "locked", "stamped", "link"):
            tag(self.root, name)
        for i, link in enumerate(("cwd", "root", "exe", "fd")):
            self.process(100 + i, "x", **{link: f"{self.root}/{link}/target/debug"})
        self.process(200, "bash", "/home/m/backotter-work/cmp-run.sh", "--reserve", "1", "4", "bash",
                     f"{self.root}/waits/.holt-warm-host.sh", "test", f"{self.root}/waits", "1.94.1")
        wr(os.path.join(self.proc, "self", "mounts"),
           f"/dev/sda1 {self.root} xfs rw 0 0\n/dev/sdb1 {self.root}/mounted/target ext4 rw 0 0\n")
        lock = os.path.join(self.root, "locked", "target", "debug", ".cargo-lock")
        wr(lock, "")
        age(os.path.join(self.root, "locked"), 10)
        held = open(lock)
        self.addCleanup(held.close)
        fcntl.flock(held, fcntl.LOCK_EX)
        stamp = os.path.join(self.root, "stamped", ".last-used")
        wr(stamp, "")
        age(os.path.join(self.root, "stamped"), 10)
        os.utime(stamp, (time.time() - 240,) * 2)
        other = os.path.join(self.t, "other-name")     # another path to the root
        os.symlink(self.root, other)
        self.process(300, "sh", "-c", f"cd '{other}/link' && sleep 1")
        for name, why in (("cwd", "a process has it open"), ("root", "a process has it open"),
                          ("exe", "a process has it open"), ("fd", "a process has it open"),
                          ("waits", "a process names it on its command line"),
                          ("mounted", "something is mounted in it"),
                          ("locked", "target/debug/.cargo-lock is held"),
                          ("stamped", "used in the last 5 minutes")):
            self.assertEqual(self.idle(name), (1, why + "\n"))
        self.assertEqual(self.idle("link", root=other), (1, "a process names it on its command line\n"))
        held.close()
        self.assertEqual(self.idle("locked"), (0, "free\n"))

    def test_what_cannot_be_read_counts_as_in_use(self):
        tag(self.root, "t")
        for name, why in (("find", "not all of it can be read"), ("awk", "the open files can't be read"),
                          ("cat", "the command lines can't be read")):
            self.stand_in(name, "exit 1")
            self.assertEqual(self.idle("t"), (1, why + "\n"), name)
            os.unlink(os.path.join(self.bin, name))
        self.assertEqual(self.idle("t"), (0, "free\n"))
        os.rename(os.path.join(self.proc, "1"), os.path.join(self.proc, "gone"))    # an empty process list
        self.assertEqual(self.idle("t"), (1, "the open files can't be read\n"))

    def test_a_list_cut_short_by_a_crash_is_read_again(self):
        """What reads /proc or looks for the locks is killed by a signal once, or twice: the answer is as without that."""
        tag(self.root, "t")
        tag(self.root, "open")
        self.process(100, "x", cwd=f"{self.root}/open/target")
        for name, only in (("find", "/cwd "), ("cat", "/cmdline"), ("find", "-name .cargo-lock ")):
            for times in (1, 2):
                with self.subTest(only, times=times):
                    count = os.path.join(self.t, "count")
                    self.stand_in(name, crashes(times, count, only, "/\n"))
                    self.assertEqual(self.idle("t"), (0, "free\n"))
                    self.assertEqual(rd(count), "killed\n" * times)
                    os.unlink(count)
                    self.assertEqual(self.idle("open"), (1, "a process has it open\n"))
                    os.unlink(os.path.join(self.bin, name))
                    if os.path.exists(count):
                        os.unlink(count)

    def test_a_list_cut_short_by_each_try_counts_as_in_use(self):
        """Neither idle nor the prune takes the part that was printed for the whole list."""
        tag(self.root, "t")
        for name, only, why in (("find", "/cwd ", "the open files can't be read"),
                                ("cat", "/cmdline", "the command lines can't be read"),
                                ("find", "-name .cargo-lock ", "its .cargo-lock files can't be read")):
            with self.subTest(only):
                count = os.path.join(self.t, "count")
                self.stand_in(name, crashes(99, count, only, "/\n"))
                rc, out = self.idle("t")
                self.assertEqual((rc, out.splitlines()[-1]), (1, why), out)
                self.assertEqual(rd(count), "killed\n" * 3)
                self.stand_in("nice", 'shift 2; exec "$@"')
                r = self.prune()
                self.assertIn(f"keep t: {why}\n", r.stdout)
                self.assertTrue(self.warm("t"))
                self.stand_in("nice", "exit 9")
                os.unlink(os.path.join(self.bin, name))
                os.unlink(count)

    def test_a_busy_that_fails_counts_as_in_use(self):
        """It stops at an error or without a word, isn't there, or complains and still says "free"."""
        tag(self.root, "t")
        text = rd(HOST_SH)
        for old, new, why in (
                ("\nbusy() {\n", '\nbusy() {\n    echo "$NOT_SET"\n', "NOT_SET: unbound variable\n"),
                ("    GIVEN=${1%/} GIVEN=${GIVEN##*/}\n", "", "GIVEN: unbound variable\n"),
                ("    ROOT=$(cd ", "    ROOT=$(false && cd ", "no telling whether it is in use\n"),
                ("\nbusy() {\n", "\nbusy() {\n    exit 0\n", "no telling whether it is in use\n"),
                ("\nbusy() {\n", "\nother() {\n", "busy: command not found\n"),
                ("\nbusy() {\n", "\nbusy() {\n    echo 'no more processes' >&2\n", "no more processes\nfree\n")):
            self.assertEqual(text.count(old), 1, old)
            rc, out = self.idle("t", script=text.replace(old, new))
            self.assertEqual((rc, out[-len(why):]), (1, why), new)
        self.assertEqual(self.idle("t"), (0, "free\n"))

    def test_what_cannot_be_looked_at_counts_as_in_use(self):
        no = (1, "no directory, or it can't be looked at\n")
        tag(self.root, "real")
        os.symlink("real", os.path.join(self.root, "link"))
        os.symlink("nowhere", os.path.join(self.root, "dangling"))
        wr(os.path.join(self.root, "file"), "")
        for name in ("link", "dangling", "file"):
            self.assertEqual(self.idle(name), no, name)
        self.assertEqual(self.idle("real", root=self.root + "-gone"), no)
        if os.geteuid() == 0:
            self.skipTest("root reads everything")
        self.addCleanup(os.chmod, self.root, 0o755)
        os.chmod(self.root, 0)
        self.assertEqual((self.idle("real"), self.idle("not-there")), (no, no))
        os.chmod(self.root, 0o444)                    # its names can be read, and nothing in it
        self.assertEqual(self.idle("real"), no)

    def test_bad_usage(self):
        for bad in ((), ("t",), ("t", "5", "x"), ("t", "0"), ("t", "soon"), ("", "5"), ("..", "5"), ("a/b", "5")):
            r = self.run_idle(self.root, *bad)
            self.assertEqual((r.returncode, r.stdout), (2, ""), bad)
            self.assertIn("usage: ", r.stderr)
        self.assertEqual(self.idle("t", root="warm")[0], 2)


class Move(MacSide):
    """testvm/holt-warm test, whose tag leaves an overloaded host.  Every host is this machine here
    too, but each has a root of its own: on()."""

    stand_in = HostPrune.stand_in

    def setUp(self):
        super().setUp()
        # MacSide's two, but the root in what they are given becomes that host's.  The question
        # "idle" is logged as such, and gets no answer with NO_ANSWER set; the disk of host FULL is full.
        wr(os.path.join(self.bin, "ssh"), f"""#!/bin/bash
while [ "$1" = -o ]; do shift 2; done
R={self.root} h=${{1#*@}} cmd=${{*:2}} what=ssh
[[ $cmd != 'bash -s -- idle '* ]] || what=idle
echo "$what $1" >>{self.calls}
[[ $what != idle || -z ${{NO_ANSWER:-}} ]] || exit 255
exec {FAR} "${{cmd//"$R"/$R-${{h%%.*}}}}"
""", 0o755)
        wr(os.path.join(self.bin, "rsync"), f"""#!/bin/bash
R={self.root} a=()
for x; do
    case $x in *:/*) h=${{x%%:*}} h=${{h#*@}} x=${{x#*:}}; x=${{x/"$R"/$R-${{h%%.*}}}} ;; esac
    a+=("$x")
done
[[ -z ${{FULL:-}} || ${{h%%.*}} != "$FULL" ]] || {{ echo "rsync: No space left on device (28)" >&2; exit 11; }}
exec /usr/bin/rsync "${{a[@]}}"
""", 0o755)

    def on(self, host, *path):
        """PATH in HOST's root."""
        return os.path.join(f"{self.root}-{host}", *path)

    def rank(self, *hosts):
        """What pick-host --json says: each host (name, load_per_core, fits_now), best first."""
        wr(self.ranked, json.dumps({"ranked": [
            {"host": h, "ssh": f"m@{h}.local", "load_per_core": load, "busy": load >= 1.0, "fits_now": fits}
            for h, load, fits in hosts]}))

    def recorded(self, name, text="m@chopin.local\npicked\n", minutes=10):
        """Tag NAME, warm on chopin, last used MINUTES ago; its state file has TEXT."""
        f = os.path.join(self.state, name + ".host")
        wr(f, text)
        wr(os.path.join(tag(self.on("chopin"), name), ".last-used"), "")
        self.last_used(name, minutes)
        return f

    def last_used(self, name, minutes):
        """Nothing in tag NAME on chopin nor its state file has changed for MINUTES."""
        os.utime(os.path.join(self.state, name + ".host"), (time.time() - minutes * 60,) * 2)
        age(self.on("chopin", name), minutes * MIN)

    def ran_on(self):
        """The host of the last run: whose root cargo was run in."""
        last = [x for x in self.calls_() if x.startswith("cargo ")][-1]
        return re.search(re.escape(self.root) + "-([a-z]+)/", last)[1]

    def asked(self, what):
        return [x for x in self.calls_() if x.startswith(what + " ")]

    def stays(self, name, why, there=False, **env):
        """The next test of tag NAME runs on chopin, says WHY, and leaves what is recorded.  THERE: cage has got
        something of the tag."""
        r = self.hw("test", name, **env)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stderr, rf"(?m)^holt-warm: {name} stays on m@chopin\.local, which is overloaded: (.*: )?{why}$")
        self.assertEqual((self.ran_on(), rd(os.path.join(self.state, name + ".host"))),
                         ("chopin", "m@chopin.local\npicked\n"))
        self.assertEqual(os.path.exists(self.on("cage")), there)

    def moves(self, name, **env):
        """The next test of tag NAME runs on cage."""
        r = self.hw("test", name, **env)
        self.assertEqual((r.returncode, self.ran_on()), (0, "cage"), r.stderr)
        self.assertIn(f"{name} moves from m@chopin.local, which is overloaded, to m@cage.local: a cold build", r.stderr)

    def test_an_idle_tag_leaves_an_overloaded_host(self):
        f = self.recorded("t")
        self.rank(("cinqcent", 0.7, True), ("clementi", 0.2, False), ("cage", 0.3, True), ("czerny", 0.1, True),
                  ("chopin", 3.8, True))
        self.moves("t")
        self.assertEqual(self.asked("pick"), ["pick --reserve 1 4 --hosts " + self.build_hosts() + " --json"])
        self.assertEqual(self.asked("idle"), ["idle m@chopin.local"])
        self.assertEqual(rd(f), "m@cage.local\npicked\n")
        # A holt-warm from before still reads the host from it (its host_of).
        old = subprocess.run(["bash", "-c", 'read -r h <"$1"; echo "[$h]"', "_", f], capture_output=True, text=True)
        self.assertEqual(old.stdout, "[m@cage.local]\n")
        self.assertEqual((self.hw("test", "t").returncode, self.ran_on()), (0, "cage"))
        self.assertEqual(len(self.asked("pick")), 1, "just used, and looked for a host again")

    def test_a_tag_stays_on_its_host(self):
        """Just used, given by --host (or recorded before there was a rule), on a host that isn't
        overloaded, or with no other host that has little to do."""
        busy, idle, picked = ("chopin", 3.8, True), ("cage", 0.3, True), "m@chopin.local\npicked\n"
        for name, text, minutes, ranked, looks in (
                ("recent", picked, 2, (idle, busy), 0),
                ("given", "m@chopin.local\n", 600, (idle, busy), 0),
                ("fine", picked, 10, (("chopin", 0.99, True), idle), 1),
                ("none-idle", picked, 10, (("cage", 0.5, True), busy), 1),
                ("none-fits", picked, 10, (("cage", 0.1, False), busy), 1),
                ("gone", picked, 10, (idle,), 1)):
            with self.subTest(name):
                f = self.recorded(name, text, minutes)
                self.rank(*ranked)
                before = len(self.asked("pick"))
                r = self.hw("test", name)
                self.assertEqual((r.returncode, self.ran_on(), rd(f)), (0, "chopin", text), r.stderr)
                self.assertNotIn("stays", r.stderr)
                self.assertEqual((len(self.asked("pick")) - before, self.asked("idle")), (looks, []))

    def test_a_look_that_fails_is_told(self):
        """pick-host fails, after words of its own, or its rows have no "busy": the tag stays, and the run says why.
        Unsaid, no tag would ever leave an overloaded host, and nobody would know."""
        wr(self.ranked, json.dumps({"ranked": [{"ssh": "m@chopin.local", "load_per_core": 3.8, "fits_now": True}]}))
        for name, words, does in (("fails", "pick-host: the table is broken\n", "exit 2"),
                                  ("no-busy", "", f"cat {self.ranked}")):
            with self.subTest(name):
                f = self.recorded(name)
                wr(self.pick, f"#!/bin/sh\nprintf '{words}' >&2\n{does}\n", 0o755)
                r = self.hw("test", name)
                self.assertEqual((r.returncode, self.ran_on(), rd(f)), (0, "chopin", "m@chopin.local\npicked\n"), r.stderr)
                self.assertEqual(r.stderr.split(f"holt-warm: {name} on ")[0],
                                 f"{words}holt-warm: {name} stays on m@chopin.local: no figures from pick-host\n")
                self.assertEqual(self.asked("idle"), [])

    def test_the_host_knows_better(self):
        """The state file is old (another machine's holt-warm has its own), and the tag was just used."""
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("stamped")
        wr(self.on("chopin", "stamped", ".last-used"), "")
        self.stays("stamped", "used in the last 5 minutes")
        self.recorded("built")
        wr(self.on("chopin", "built", "target", "debug", "bko-holt"), "new\n")
        self.stays("built", "changed in the last 5 minutes")

    def test_a_run_that_waits_in_line_holds_its_tag(self):
        """For hours, with nothing in the tag changing: its command line alone names the tag."""
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t", minutes=1)
        gate, waits = os.path.join(self.t, "gate"), os.path.join(self.t, "waits")
        wr(gate, "")
        # A cmp-run.sh that has no room for the run with WAIT set while there is a gate.
        wr(self.cmp, f"#!/bin/bash\nif [ -n \"$WAIT\" ]; then echo >{waits}; while [ -e {gate} ]; do sleep 0.1; done; fi\n"
                     "shift 3\nexec \"$@\"\n", 0o755)
        p = subprocess.Popen(["bash", os.path.join(self.repo, "testvm", "holt-warm"), "test", "t"],
                             env=self.hw_env(WAIT="1"), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(p.wait)
        self.addCleanup(lambda: os.path.exists(gate) and os.unlink(gate))
        for _ in range(600):
            if os.path.exists(waits):
                break
            time.sleep(0.1)
        self.last_used("t", 120)
        self.stays("t", "a process names it on its command line")
        self.assertIsNone(p.poll(), "the first run waits no more")
        os.unlink(gate)
        self.assertEqual(p.wait(60), 0)
        self.last_used("t", 120)
        self.moves("t")

    def test_no_answer_or_no_telling_and_the_tag_stays(self):
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t", minutes=120)
        self.stays("t", "no answer from there", NO_ANSWER="1")
        script = os.path.join(self.repo, "testvm", "holt-warm-host.sh")
        text = rd(script)
        for old, new, why in (("\nbusy() {\n", '\nbusy() {\n    echo "$NOT_SET"\n', "NOT_SET: unbound variable"),
                              ("\nbusy() {\n", "\nbusy() {\n    return 0\n", "no telling whether it is in use"),
                              ("\ndo_idle() {\n", "\ndo_idle() {\n    exit 3\n", "no answer from there")):
            self.assertEqual(text.count(old), 1, old)
            wr(script, text.replace(old, new))
            self.last_used("t", 120)
            self.stays("t", why)
        wr(script, text)
        self.last_used("t", 120)
        self.moves("t")

    def test_a_find_that_crashes_once_does_not_hold_the_tag(self):
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t", minutes=120)
        count = os.path.join(self.t, "count")
        self.stand_in("find", crashes(1, count, "/cwd "))
        self.moves("t", BKO_HOLT_WARM_PROC=own_proc(self))    # (a Mac has no /proc, and uses lsof)
        self.assertEqual(rd(count), "killed\n")

    def test_a_find_that_always_crashes_and_the_tag_stays(self):
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t", minutes=120)
        count = os.path.join(self.t, "count")
        self.stand_in("find", crashes(99, count, "/cwd "))
        r = self.hw("test", "t", BKO_HOLT_WARM_PROC=own_proc(self))
        self.assertEqual((r.returncode, self.ran_on()), (0, "chopin"), r.stderr)
        self.assertRegex(r.stderr, r"(?m)^holt-warm: t stays on m@chopin\.local, which is overloaded: proc_links: ended by signal 6, 3 times\n"
                                   r"the open files can't be read$")
        self.assertEqual(rd(count), "killed\n" * 3)
        self.assertFalse(os.path.exists(self.on("cage")))

    def test_a_host_that_cannot_take_the_tag_does_not_get_it(self):
        """Its root can't be made (a disk that is gone or read-only), or the tree doesn't go there (one that is full).
        The run goes on where the tag is, and nothing sends the next one to that host."""
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t")
        os.symlink("no/such/disk", self.on("cage"))        # (mkdir -p fails at a link that leads nowhere)
        self.stays("t", "m@cage\\.local can't take it")
        self.last_used("t", 10)
        os.unlink(self.on("cage"))
        self.stays("t", "m@cage\\.local can't take it", there=True, FULL="cage")
        self.last_used("t", 10)
        self.rank(("cage", 0.3, True), ("chopin", 0.2, True))
        r = self.hw("test", "t", FULL="cage")
        self.assertEqual((r.returncode, self.ran_on()), (0, "chopin"), r.stderr)
        self.assertNotIn("stays", r.stderr)
        self.last_used("t", 10)
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.moves("t")                                    # (with room there again)

    def test_a_run_is_its_tags_last_use(self):
        """The state file's time is the last run's start, then its end; what it says stays."""
        f = self.recorded("t", "m@chopin.local\n", 600)
        wr(self.cmp, f"#!/bin/bash\nfind {f} -mmin -1 >>{self.calls}\ntouch -t 202601010000 {f}\nexit 7\n", 0o755)
        self.assertEqual(self.hw("test", "t").returncode, 7)
        self.assertIn(f, self.calls_())
        self.assertLess(time.time() - os.stat(f).st_mtime, 60)
        self.assertEqual(rd(f), "m@chopin.local\n")

    def test_what_it_leaves_is_the_old_hosts_caps(self):
        """The move changes nothing there, so the tag's idle hours go on: under 2 the cap spares it, and
        then takes its target dir as any tag's, the tests of other tags there starting that prune."""
        self.rank(("cage", 0.3, True), ("chopin", 3.8, True))
        self.recorded("t", minutes=30)
        tag(self.on("cage"), "old", days=9)
        left = tree(self.on("chopin"))
        r = self.hw("test", "t", BKO_HOLT_WARM_CAP="0.000001")
        self.assertEqual((r.returncode, self.ran_on()), (0, "cage"), r.stderr)
        self.assertEqual(tree(self.on("chopin")), left, "the move changed something on the host it left")
        # This run's own prune is the new host's, and spares the tag being tested as ever.
        self.assertRegex(self.pruned(self.on("cage")), r"(?m)^prune old: old/target \(\d+ KiB\), idle 216 h$")
        self.assertTrue(os.path.isdir(self.on("cage", "t", "src", "holt")))
        wr(self.on("cage", "t", "target", "CACHEDIR.TAG"), SIG)    # (what a cargo would have made)

        def test_another():
            if os.path.exists(self.on("chopin", ".prune.log")):
                os.unlink(self.on("chopin", ".prune.log"))
            r = self.hw("test", "another", "--host", "chopin", BKO_HOLT_WARM_CAP="0.000001")
            self.assertEqual((r.returncode, self.ran_on()), (0, "chopin"), r.stderr)
            return self.pruned(self.on("chopin"))

        log = test_another()
        self.assertIn("\nkeep the other 2: used or changed in the last 2 hours\n", log)
        self.assertTrue(os.path.isfile(self.on("chopin", "t", "target", "CACHEDIR.TAG")), log)
        age(self.on("chopin", "t"), 200 * MIN)
        log = test_another()
        self.assertRegex(log, r"(?m)^prune t: t/target \(\d+ KiB\), idle 3 h$")
        self.assertEqual(sorted(os.listdir(self.on("chopin", "t"))), [".last-used", "src", "test.log"], log)
        self.assertTrue(os.path.isfile(self.on("cage", "t", "target", "CACHEDIR.TAG")), "the tag's new copy")
        self.assertEqual(self.hw("host", "t").stdout, "m@cage.local\n")


if __name__ == "__main__":
    unittest.main()
