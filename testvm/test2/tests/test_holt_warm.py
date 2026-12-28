"""F14's tests (docs/design/img-speed.md §12 F14): testvm/holt-warm, the warm bko-holt build dirs
on any build host (chosen by pick-host --reserve 1 4, recorded per tag), and
testvm/holt-warm-host.sh, its host side: the warm cargo test, and the prune of stale tags and, over
--cap GIB, of those idle longest (only cargo's target dirs, or --whole tags, and never a tag in use,
open, locked or named on a command line), which holt-warm test starts by itself.
(test_holt_warm_cap.py: the prune to a cap; test_holt_warm_move.py: a tag that leaves its host.)

No host, no ssh: ssh, rsync, pick-host, cmp-run.sh, rustup and cargo are stand-ins that work in a
temporary directory.  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import os
import re
import shutil
import subprocess
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(T2)
WT = os.path.dirname(TESTVM)
HOST_SH = os.path.join(TESTVM, "holt-warm-host.sh")
MAC = os.path.join(TESTVM, "holt-warm")
# The table holt-warm reads, and the one the expected hosts come from: the live one, pinned, since
# other test modules setdefault BKO_HOSTS_JSON to the farm table when imported in one process.
HOSTS_JSON = os.path.join(TESTVM, "hosts.json")
SIG = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n"
DAY = 86400
# How a stand-in ssh runs its command: without the caller's settings for cargo, which a real ssh doesn't pass on.
FAR = "env -u CARGO_BUILD_JOBS -u RUST_TEST_THREADS -u CARGO_PROFILE_DEV_DEBUG -u CARGO_PROFILE_TEST_DEBUG bash -c"


def wr(path, text, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)
    if mode is not None:
        os.chmod(path, mode)


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def age(top, days):
    """Every file and directory under TOP (TOP too) last changed DAYS days ago."""
    t = time.time() - days * DAY
    for d, dirs, files in os.walk(top, topdown=False):
        for n in files + dirs:
            os.utime(os.path.join(d, n), (t, t), follow_symlinks=False)
        os.utime(d, (t, t))


def without_cargos(env):
    """ENV less what cargo and the tests it runs read, so that the caller's own settings don't count."""
    return {k: v for k, v in env.items() if not k.startswith(("CARGO_", "RUST_"))}


def tag(root, name, target="target", src=True, days=10, kib=4):
    """A tag ROOT/NAME: src/holt, a log, and a cargo target dir named TARGET (None: none) with a
    binary of KIB KiB, all DAYS days old."""
    t = os.path.join(root, name)
    if src:
        wr(os.path.join(t, "src", "holt", "Cargo.toml"), "[package]\n")
    wr(os.path.join(t, "test.log"), "ok\n")
    if target:
        wr(os.path.join(t, target, "CACHEDIR.TAG"), SIG)
        wr(os.path.join(t, target, "debug", "bko-holt"), "x" * 1024 * kib)
    age(t, days)
    return t


STICK_BIN = "stick/layer/usr/local/bin"
STICK = ("bko-store", "bko-stick-backup")       # what holt/tests/backup_store.rs runs


class HostPrune(unittest.TestCase):
    """What the tests of holt-warm-host.sh prune share: a root in a temporary directory, its last
    name its own (the prune goes by ROOT's last name/TAG when it looks for a tag in open files and
    command lines, and other sessions run these tests on this machine too), and a bin/ of
    stand-ins first on PATH.  Its nice runs the command as it is: a busy Mac starves nice -n 19."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="holt-warm-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root = os.path.join(self.t, "warm" + os.path.basename(self.t)[len("holt-warm"):])
        os.makedirs(self.root)
        self.bin = os.path.join(self.t, "bin")
        self.stand_in("nice", 'shift 2; exec "$@"')
        self.env = dict(os.environ, PATH=self.bin + os.pathsep + os.environ["PATH"])

    def stand_in(self, name, body):
        """NAME on PATH is a script of BODY; $REAL in it is the real one."""
        wr(os.path.join(self.bin, name), f'#!/bin/bash\nREAL="{shutil.which(name)}"\n{body}\n', 0o755)

    def prune(self, *args, days="7", root=None):
        return subprocess.run(["bash", HOST_SH, "prune", root or self.root, days, *args],
                              capture_output=True, text=True, timeout=120, env=self.env)

    def warm(self, name, target="target"):
        """Tag NAME still has its cargo target dir."""
        return os.path.isfile(os.path.join(self.root, name, target, "CACHEDIR.TAG"))


class Prune(HostPrune):
    """holt-warm-host.sh prune ROOT DAYS: a stale tag loses its cargo target dirs, and only those."""

    def test_stale_tag_loses_its_target_only(self):
        t = tag(self.root, "old", target="target")
        wr(os.path.join(t, "target-185", "CACHEDIR.TAG"), SIG)
        age(t, 10)
        r = self.prune()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(os.path.join(t, "target")))
        self.assertFalse(os.path.exists(os.path.join(t, "target-185")))
        self.assertTrue(os.path.isfile(os.path.join(t, "src", "holt", "Cargo.toml")))
        self.assertEqual(rd(os.path.join(t, "test.log")), "ok\n")
        self.assertRegex(r.stdout, r"prune old: (old/target old/target-185|old/target-185 old/target) ")
        self.assertRegex(r.stdout, r"freed [1-9][0-9]* KiB")

    def test_recent_tag_kept(self):
        t = tag(self.root, "busy")
        wr(os.path.join(t, "src", "holt", "src", "main.rs"), "fn main() {}\n")  # changed now
        r = self.prune()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(os.path.join(t, "target")))
        self.assertIn("keep busy: changed in the last 7 days", r.stdout)
        self.assertIn("freed 0 KiB", r.stdout)

    def test_last_used_stamp_keeps_a_tag_of_old_files(self):
        t = tag(self.root, "reused")
        wr(os.path.join(t, ".last-used"), "")
        r = self.prune()
        self.assertTrue(os.path.isdir(os.path.join(t, "target")))
        self.assertIn("keep reused: used in the last 7 days", r.stdout)

    def test_days_threshold(self):
        t = tag(self.root, "five", days=5)
        r = self.prune(days="7")
        self.assertTrue(os.path.isdir(os.path.join(t, "target")), r.stdout)
        r = self.prune(days="3")
        self.assertFalse(os.path.exists(os.path.join(t, "target")), r.stdout)

    def test_tag_that_is_a_target_dir_goes(self):
        t = os.path.join(self.root, "a6gp")
        wr(os.path.join(t, "CACHEDIR.TAG"), SIG)
        wr(os.path.join(t, "x86_64-unknown-linux-musl", "CACHEDIR.TAG"), SIG)
        wr(os.path.join(t, "debug", "x"), "x")
        age(t, 10)
        r = self.prune()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(t))

    def test_cachedir_tag_not_cargos_kept(self):
        t = tag(self.root, "other", target=None)
        wr(os.path.join(t, "cache", "CACHEDIR.TAG"), "Signature: something else\n")
        age(t, 10)
        r = self.prune()
        self.assertTrue(os.path.isfile(os.path.join(t, "cache", "CACHEDIR.TAG")))
        self.assertIn("keep other: stale, no cargo target dir", r.stdout)

    def test_dry_run_removes_nothing(self):
        t = tag(self.root, "old")
        r = self.prune("--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(os.path.join(t, "target")))
        self.assertIn("would prune old: old/target", r.stdout)
        self.assertRegex(r.stdout, r"would free [1-9][0-9]* KiB")

    def test_whole_removes_stale_tags_only(self):
        old = tag(self.root, "old", target=None)
        new = tag(self.root, "new", days=0)
        r = self.prune("--whole")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse(os.path.exists(old))
        self.assertTrue(os.path.isdir(os.path.join(new, "target")))

    def test_symlinks_not_followed(self):
        elsewhere = tag(self.t, "elsewhere")
        os.symlink(elsewhere, os.path.join(self.root, "link"))
        t = tag(self.root, "old", target=None)
        os.symlink(os.path.join(elsewhere, "target"), os.path.join(t, "target"))
        age(t, 10)
        r = self.prune("--whole")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(os.path.isdir(os.path.join(elsewhere, "target")))
        self.assertTrue(os.path.islink(os.path.join(self.root, "link")))

    def test_tag_with_a_process_in_it_kept(self):
        t = tag(self.root, "running")
        p = subprocess.Popen(["sleep", "300"], cwd=os.path.join(t, "src", "holt"))
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        r = self.prune()
        self.assertTrue(os.path.isdir(os.path.join(t, "target")), r.stdout)
        self.assertIn("keep running: a process has it open", r.stdout)

    @unittest.skipUnless(os.path.isdir("/proc/self/fd") and shutil.which("readlink"), "no /proc here")
    def test_open_paths_scan_not_a_readlink_per_fd(self):
        # c6 gate:selftest: one readlink per process and per fd took 40 s on the controller (523
        # processes, 8393 fds), longer than test_tag_with_a_process_in_it_kept's sleep 30 lived.
        t = tag(self.root, "running")
        n = os.path.join(self.t, "readlink.n")
        self.stand_in("readlink", f'echo x >>"{n}"; exec "$REAL" "$@"')
        p = subprocess.Popen(["sleep", "300"], cwd=os.path.join(t, "src", "holt"))
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        r = self.prune()
        self.assertIn("keep running: a process has it open", r.stdout)
        self.assertLessEqual(len(rd(n).splitlines()), 10)

    @unittest.skipUnless(shutil.which("flock"), "no flock(1) here")
    def test_held_cargo_lock_kept(self):
        t = tag(self.root, "locked")
        lock = os.path.join(t, "target", "debug", ".cargo-lock")
        wr(lock, "")
        age(t, 10)
        p = subprocess.Popen(["flock", lock, "sleep", "30"], cwd=self.t)
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        time.sleep(0.5)
        r = self.prune()
        self.assertTrue(os.path.isdir(os.path.join(t, "target")), r.stdout)
        self.assertIn("keep locked:", r.stdout)

    def test_bad_usage(self):
        self.assertEqual(self.prune(days="0").returncode, 2)
        self.assertEqual(self.prune("--frobnicate").returncode, 2)
        r = subprocess.run(["bash", HOST_SH, "prune", "relative", "7"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)


class HostTest(unittest.TestCase):
    """holt-warm-host.sh test DIR TOOLCHAIN ARGS: cargo test --offline in DIR/src/holt, the
    target dir DIR/target, the toolchain named, TMPDIR in the RAM disk and removed after."""

    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="holt-warm-")
        self.addCleanup(shutil.rmtree, self.t, True)
        self.home = os.path.join(self.t, "home")
        self.ram = os.path.join(self.t, "ram")
        os.makedirs(self.ram)
        self.log = os.path.join(self.t, "cargo.log")
        bin_ = os.path.join(self.home, ".cargo", "bin")
        wr(os.path.join(bin_, "rustup"), "#!/bin/sh\n[ \"$1 $2\" = \"run 1.94.1\" ] || exit 1\necho rustc 1.94.1\n", 0o755)
        wr(os.path.join(bin_, "cargo"),
           f"#!/bin/sh\n{{ echo \"pwd=$(pwd -P)\"; echo \"tc=$RUSTUP_TOOLCHAIN\"; echo \"target=$CARGO_TARGET_DIR\";"
           f" echo \"tmp=$TMPDIR\"; [ -d \"$TMPDIR\" ] && echo tmpdir-exists; echo \"args=$*\"; echo \"stick=$BKO_HOLT_NEED_STICK\";"
           f" echo \"cpus=$CARGO_BUILD_JOBS,$RUST_TEST_THREADS debug=$CARGO_PROFILE_DEV_DEBUG\"; }} >>{self.log}\n"
           "exit ${CARGO_RC:-0}\n", 0o755)
        self.dir = os.path.join(os.path.realpath(self.t), "holt-warm", "f14")
        wr(os.path.join(self.dir, "src", "holt", "Cargo.toml"), "[package]\n")

    def run_test(self, *args, tc="1.94.1", rc="0", **extra):
        env = without_cargos(os.environ)
        env.update(HOME=self.home, BKO_HOLT_WARM_TMP=self.ram, CARGO_RC=rc,
                   BKO_TESTVM=os.path.join(self.t, "no-testvm"), **extra)
        return subprocess.run(["bash", HOST_SH, "test", self.dir, tc, *args], env=env,
                              capture_output=True, text=True, timeout=60)

    def test_cargo_test_warm(self):
        r = self.run_test("--lib", "stick::")
        self.assertEqual(r.returncode, 0, r.stderr)
        log = rd(self.log)
        self.assertIn(f"pwd={os.path.join(self.dir, 'src', 'holt')}\n", log)
        self.assertIn("tc=1.94.1\n", log)
        self.assertIn(f"target={self.dir}/target\n", log)
        self.assertIn(f"tmp={self.ram}/holt-warm-f14.", log)
        self.assertIn("tmpdir-exists\n", log)
        self.assertIn("args=test --no-fail-fast --offline --lib stick::\n", log)
        self.assertIn("stick=1\n", log)                          # its tests of the stick's programs may not skip
        self.assertTrue(os.path.isfile(os.path.join(self.dir, ".last-used")))
        self.assertEqual(os.listdir(self.ram), [], "TMPDIR left behind")

    def test_no_fail_fast_is_given_once(self):
        """cargo refuses it twice; after -- it is the test programs' own argument."""
        for args, want in ((["--no-fail-fast", "--lib"], "args=test --offline --no-fail-fast --lib\n"),
                           (["--lib", "--", "--no-fail-fast"], "args=test --no-fail-fast --offline --lib -- --no-fail-fast\n")):
            self.assertEqual(self.run_test(*args).returncode, 0)
            self.assertIn(want, rd(self.log))

    def test_half_the_cpus_and_line_tables_unless_set(self):
        """One job leaves half the host to the others, and builds what a backtrace needs; the
        environment's own settings win."""
        half = (os.cpu_count() + 1) // 2
        self.assertEqual(self.run_test().returncode, 0)
        self.assertIn(f"cpus={half},{half} debug=line-tables-only\n", rd(self.log))
        self.assertEqual(self.run_test(CARGO_BUILD_JOBS="3", RUST_TEST_THREADS="1",
                                       CARGO_PROFILE_DEV_DEBUG="2").returncode, 0)
        self.assertIn("cpus=3,1 debug=2\n", rd(self.log))

    def test_cargo_failure_is_the_status(self):
        r = self.run_test(rc="101")
        self.assertEqual(r.returncode, 101)
        self.assertEqual(os.listdir(self.ram), [])

    def test_missing_toolchain_refused(self):
        r = self.run_test(tc="1.99.0")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no Rust 1.99.0 here", r.stderr)
        self.assertFalse(os.path.exists(self.log))

    def test_no_tree_refused(self):
        shutil.rmtree(os.path.join(self.dir, "src"))
        self.assertEqual(self.run_test().returncode, 2)


LAYOUT = "mondo/tests/fixtures/layout/"
# Files beside holt/; the last two aren't read by its tests.
BESIDE = ("stick/illumos/checks.sh", "stick/haiku/checks.sh", "mondo/src/lib.rs", "mondo/src/layout/fs.rs", LAYOUT + "deb.json",
          LAYOUT + "deb.plan", "stick/illumos/build.sh", LAYOUT + "deb/df.txt")


class MacSide(unittest.TestCase):
    """What the tests of testvm/holt-warm share: a copy of it in a small repository, and stand-ins
    for all it calls.  Every host is this machine.  The prune to the cap is off but where a test
    turns it on."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="holt-warm-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.repo = os.path.join(self.t, "repo")
        tv = os.path.join(self.repo, "testvm")
        os.makedirs(tv)
        shutil.copy(MAC, os.path.join(tv, "holt-warm"))
        shutil.copy(HOST_SH, os.path.join(tv, "holt-warm-host.sh"))
        os.symlink(T2, os.path.join(tv, "test2"))  # hosts.py and classes.json
        wr(os.path.join(self.repo, "holt", "Cargo.toml"), "[package]\n")
        wr(os.path.join(self.repo, "holt", "src", "main.rs"), "fn main() {}\n")
        wr(os.path.join(self.repo, "holt", "target", "debug", "big"), "not synced\n")
        wr(os.path.join(self.repo, "docs", "design", "holt-json.md"), "# codes\n")
        for n in STICK:
            wr(os.path.join(self.repo, STICK_BIN, n), f"# {n}\n", 0o755)
        wr(os.path.join(self.repo, STICK_BIN, "bko-other"), "# read by no test of holt's\n", 0o755)
        for p in BESIDE:
            wr(os.path.join(self.repo, p), "x\n")
        self.bin = os.path.join(self.t, "bin")
        self.calls = os.path.join(self.t, "calls")
        # ssh [-o X]... HOST CMD: CMD here, with HOST logged; rsync with HOST:PATH as PATH.
        wr(os.path.join(self.bin, "ssh"),
           "#!/bin/bash\nwhile [ \"$1\" = -o ]; do shift 2; done\n"
           f"h=$1; shift; echo \"ssh $h\" >>{self.calls}\nexec {FAR} \"$*\"\n", 0o755)
        wr(os.path.join(self.bin, "rsync"),
           "#!/bin/bash\na=()\nfor x; do case $x in *:/*) x=/${x#*:/} ;; esac; a+=(\"$x\"); done\n"
           f"echo \"rsync ${{a[*]}}\" >>{self.calls}\nexec /usr/bin/rsync \"${{a[@]}}\"\n", 0o755)
        wr(os.path.join(self.bin, "nice"), '#!/bin/sh\nshift 2\nexec "$@"\n', 0o755)   # (HostPrune)
        # pick-host: PICKED, or with --json what the test put in ranked.json (none: it fails).
        self.pick = os.path.join(self.t, "pick-host")
        self.ranked = os.path.join(self.t, "ranked.json")
        wr(self.pick, f"#!/bin/sh\necho \"pick $*\" >>{self.calls}\n"
                      f"case \" $* \" in *' --json '*) exec cat {self.ranked} ;; esac\n"
                      "echo ${PICKED:-m@copland.local}\n", 0o755)
        self.cmp = os.path.join(self.t, "cmp-run.sh")
        wr(self.cmp, f"#!/bin/bash\necho \"cmp $1 $2 $3 tag=$WEAR_TAG\" >>{self.calls}\n"
                     "[ \"$1 $2 $3\" = \"--reserve 1 4\" ] || exit 9\nshift 3\nexec \"$@\"\n", 0o755)
        self.home = os.path.join(self.t, "home")
        cb = os.path.join(self.home, ".cargo", "bin")
        wr(os.path.join(cb, "rustup"), "#!/bin/sh\necho rustc\n", 0o755)
        wr(os.path.join(cb, "cargo"), f"#!/bin/sh\necho \"cargo $* in $(pwd -P)\" >>{self.calls}\n"
                                      f"echo \"cpus=$CARGO_BUILD_JOBS,$RUST_TEST_THREADS debug=$CARGO_PROFILE_DEV_DEBUG,"
                                      f"${{CARGO_PROFILE_TEST_DEBUG:-}}\" >>{self.calls}\n", 0o755)
        self.root = os.path.join(self.t, "host" + os.path.basename(self.t))   # (its own: HostPrune)
        self.state = os.path.join(self.t, "state")
        self.ram = os.path.join(self.t, "ram")
        os.makedirs(self.ram)

    def hw_env(self, **extra):
        """holt-warm's environment here, with EXTRA (None: unset)."""
        env = without_cargos(os.environ)
        env.update(PATH=f"{self.bin}:{os.environ['PATH']}", HOME=self.home,
                   BKO_PICK_HOST=self.pick, BKO_CMP_RUN=self.cmp, BKO_HOLT_WARM_ROOT=self.root,
                   BKO_HOLT_WARM_STATE=self.state, BKO_HOLT_WARM_TMP=self.ram,
                   BKO_TESTVM=os.path.join(self.t, "no-testvm"),
                   BKO_HOSTS_JSON=HOSTS_JSON, BKO_HOLT_WARM_CAP="0")
        env.update(extra)
        return {k: v for k, v in env.items() if v is not None}

    def hw(self, *args, **extra):
        return subprocess.run(["bash", os.path.join(self.repo, "testvm", "holt-warm"), *args],
                              env=self.hw_env(**extra), capture_output=True, text=True, timeout=60)

    def hosts_names(self, *args):
        """hosts.py names ARGS on the table holt-warm reads."""
        return subprocess.run(["python3", "-I", "-B", os.path.join(T2, "t2lib", "hosts.py"), "names", *args],
                              env=dict(os.environ, BKO_HOSTS_JSON=HOSTS_JSON),
                              capture_output=True, text=True, check=True).stdout.split()

    def build_hosts(self):
        """pick-host's --hosts: the table's default amd64 build hosts, by name."""
        return ",".join(self.hosts_names("--default", "--role", "build", "--arch", "amd64"))

    def calls_(self):
        return rd(self.calls).splitlines() if os.path.exists(self.calls) else []

    def pruned(self, root=None):
        """The log of the prune a test started in the background in ROOT, once that has ended."""
        log = os.path.join(root or self.root, ".prune.log")
        for _ in range(600):
            text = rd(log) if os.path.exists(log) else ""
            if re.search(r"(?m)^freed \d+ KiB$", text):
                return text
            time.sleep(0.1)
        self.fail("the prune hasn't ended: " + text)


class Mac(MacSide):
    """testvm/holt-warm on the Mac: the host is pick-host --reserve 1 4's, recorded per tag; test
    syncs the tree, starts the host's prune to the cap and runs the host side under cmp-run.sh
    --reserve 1 4; prune runs on each host."""

    def test_host_picked_once_then_recorded(self):
        r = self.hw("host", "f14")
        self.assertEqual((r.returncode, r.stdout), (0, "m@copland.local\n"), r.stderr)
        self.assertEqual(self.calls_(), ["pick --reserve 1 4 --hosts " + self.build_hosts()])
        self.assertNotIn("choubox", self.build_hosts(), "choubox has no build role")
        self.assertEqual(rd(os.path.join(self.state, "f14.host")), "m@copland.local\npicked\n")
        r = self.hw("host", "f14", PICKED="m@cage.local")
        self.assertEqual(r.stdout, "m@copland.local\n")
        self.assertEqual(len(self.calls_()), 1, "pick-host asked again for a recorded tag")
        r = self.hw("host", "f14", "--repick", PICKED="m@cage.local")
        self.assertEqual(r.stdout, "m@cage.local\n")
        self.assertEqual(rd(os.path.join(self.state, "f14.host")), "m@cage.local\npicked\n")

    def test_bad_tags_refused(self):
        for bad in ("", "-x", ".hidden", "a/b", "a b", ".."):
            r = self.hw("host", bad)
            self.assertEqual(r.returncode, 2, bad)
        self.assertEqual(self.calls_(), [])

    def test_test_syncs_and_runs_under_a_reservation(self):
        r = self.hw("test", "f14", "--", "--lib", "stick::")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        d = os.path.join(self.root, "f14")
        self.assertEqual(rd(os.path.join(d, "src", "holt", "src", "main.rs")), "fn main() {}\n")
        self.assertFalse(os.path.exists(os.path.join(d, "src", "holt", "target")), "target/ synced")
        self.assertTrue(os.path.isfile(os.path.join(d, "src", "testvm", "test2", "classes.json")))
        self.assertTrue(os.path.isfile(os.path.join(d, "src", "docs", "design", "holt-json.md")))
        got = {os.path.relpath(os.path.join(p, n), os.path.join(d, "src")) for x in ("stick", "mondo")
               for p, _, ns in os.walk(os.path.join(d, "src", x)) for n in ns}
        # What holt's tests read, and no more.
        self.assertEqual(got, set(BESIDE[:-2]) | {f"{STICK_BIN}/{n}" for n in STICK})
        self.assertTrue(os.path.isfile(os.path.join(d, ".holt-warm-host.sh")))
        self.assertTrue(os.path.isfile(os.path.join(d, ".last-used")))
        c = self.calls_()
        self.assertEqual(c[0], "pick --reserve 1 4 --hosts " + self.build_hosts())
        self.assertIn("cmp --reserve 1 4 tag=holt-warm:f14", c)
        self.assertIn(f"cargo test --no-fail-fast --offline --lib stick:: in {d}/src/holt", c)
        self.assertEqual({x for x in c if x.startswith("ssh ")}, {"ssh m@copland.local"})

    def test_test_syncs_holds_and_drops_a_removed_one(self):
        """holds.json goes beside classes.json (golden_plans leaves its held guests out), and
        leaves the warm dir once it leaves the tree; nothing else of testvm/test2 goes."""
        tv2 = os.path.join(self.repo, "testvm", "test2")
        os.unlink(tv2)
        os.makedirs(tv2)
        os.symlink(os.path.join(T2, "t2lib"), os.path.join(tv2, "t2lib"))
        shutil.copy(os.path.join(T2, "classes.json"), tv2)
        wr(os.path.join(tv2, "holds.json"), '{"v": 1, "guests": {"g": "why"}}\n')
        d = os.path.join(self.root, "f14", "src", "testvm", "test2")
        r = self.hw("test", "f14")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertEqual(rd(os.path.join(d, "holds.json")), '{"v": 1, "guests": {"g": "why"}}\n')
        self.assertTrue(os.path.isfile(os.path.join(d, "classes.json")))
        self.assertFalse(os.path.exists(os.path.join(d, "t2lib")), "more of testvm/test2 synced")
        os.unlink(os.path.join(tv2, "holds.json"))
        r = self.hw("test", "f14")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertFalse(os.path.exists(os.path.join(d, "holds.json")), "a removed holds.json stayed")
        self.assertTrue(os.path.isfile(os.path.join(d, "classes.json")))

    def test_test_host_given_by_name_is_recorded(self):
        r = self.hw("test", "f14", "--host", "czerny")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse([x for x in self.calls_() if x.startswith("pick ")])
        self.assertIn("ssh m@czerny.local", self.calls_())
        self.assertEqual(rd(os.path.join(self.state, "f14.host")), "m@czerny.local\n")

    def test_the_callers_settings_go_with_the_run(self):
        half = (os.cpu_count() + 1) // 2
        self.assertEqual(self.hw("test", "f14").returncode, 0)
        self.assertIn(f"cpus={half},{half} debug=line-tables-only,", self.calls_())
        self.assertEqual(self.hw("test", "f14", CARGO_BUILD_JOBS="3", RUST_TEST_THREADS="1",
                                 CARGO_PROFILE_DEV_DEBUG="2", CARGO_PROFILE_TEST_DEBUG="0").returncode, 0)
        self.assertIn("cpus=3,1 debug=2,0", self.calls_())

    def test_tag_stamped_before_the_reservation(self):
        """.last-used is there before cmp-run.sh's wait for room, so a prune meanwhile keeps the tag."""
        wr(self.cmp, f"#!/bin/bash\nls -a {self.root}/f14 >>{self.calls}\nexit 7\n", 0o755)
        r = self.hw("test", "f14")
        self.assertEqual(r.returncode, 7, r.stderr)
        self.assertIn(".last-used", self.calls_())

    def test_content_put_back_is_newer_than_the_build(self):
        """A source put back to older content, with its older mtime, lands newer than the last
        build (cargo goes by mtimes), and an unchanged one keeps its time (the build stays warm)."""
        main = os.path.join(self.repo, "holt", "src", "main.rs")
        keep = os.path.join(self.repo, "holt", "Cargo.toml")
        self.assertEqual(self.hw("test", "f14").returncode, 0)
        d = os.path.join(self.root, "f14", "src", "holt")
        built = time.time()
        old = os.stat(main).st_mtime
        wr(main, "fn main() { edited() }\n")
        self.assertEqual(self.hw("test", "f14").returncode, 0)
        kept = os.stat(os.path.join(d, "Cargo.toml")).st_mtime
        wr(main, "fn main() {}\n")
        os.utime(main, (old - DAY, old - DAY))   # a revert: the old content, an old time
        os.utime(keep, (old - DAY, old - DAY))   # same content, another time
        time.sleep(1.1)
        self.assertEqual(self.hw("test", "f14").returncode, 0)
        self.assertEqual(rd(os.path.join(d, "src", "main.rs")), "fn main() {}\n")
        self.assertGreater(os.stat(os.path.join(d, "src", "main.rs")).st_mtime, built)
        self.assertEqual(os.stat(os.path.join(d, "Cargo.toml")).st_mtime, kept)

    def test_test_failure_is_the_status(self):
        wr(os.path.join(self.home, ".cargo", "bin", "cargo"), "#!/bin/sh\nexit 101\n", 0o755)
        r = self.hw("test", "f14")
        self.assertEqual(r.returncode, 101)

    def test_test_keeps_the_host_within_the_cap(self):
        for name, days in (("f14", 30), ("old", 20), ("used", 0)):
            tag(self.root, name, days=days)
        r = self.hw("test", "f14", BKO_HOLT_WARM_CAP="0.000001")
        self.assertEqual(r.returncode, 0, r.stderr)
        log = self.pruned()
        self.assertRegex(log, r"(?m)^== 20\d\d-\d\d-\d\dT\d\d:\d\d:\d\dZ for the test of f14$")
        self.assertRegex(log, r"(?m)^prune old: old/target \(\d+ KiB\), idle 480 h$")
        self.assertRegex(log, r"(?m)^over the cap still, ")
        self.assertEqual([os.path.isdir(os.path.join(self.root, x, "target")) for x in ("f14", "old", "used")],
                         [True, False, True], log)
        self.assertTrue(os.path.isdir(os.path.join(self.root, "old", "src")))
        c = self.calls_()
        self.assertIn("cmp --reserve 1 4 tag=holt-warm:f14", c)
        self.assertIn(f"cargo test --no-fail-fast --offline in {self.root}/f14/src/holt", c)

    def test_cap_from_the_environment(self):
        """80 GiB unless BKO_HOLT_WARM_CAP says otherwise; 0 starts no prune, and what is no
        number is refused before any host is asked."""
        r = self.hw("test", "f14", BKO_HOLT_WARM_CAP=None)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"{self.root} holds 0.0 GiB, the cap is 80 GiB\n", self.pruned())
        os.unlink(os.path.join(self.root, ".prune.log"))
        for off in ("0", "0.0"):
            self.assertEqual(self.hw("test", "f14", BKO_HOLT_WARM_CAP=off).returncode, 0)
        os.unlink(self.calls)
        for bad in ("lots", "-1", "80G"):
            r = self.hw("test", "f14", BKO_HOLT_WARM_CAP=bad)
            self.assertEqual((r.returncode, self.calls_()), (2, []), bad)
            self.assertIn("bad BKO_HOLT_WARM_CAP", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.root, ".prune.log")))

    def test_test_neither_waits_for_the_prune_nor_fails_by_it(self):
        gate = os.path.join(self.t, "gate")
        wr(gate, "")
        self.addCleanup(self.pruned)
        self.addCleanup(lambda: os.path.exists(gate) and os.unlink(gate))
        # A du that says nothing for as long as the gate is there, and then fails.
        wr(os.path.join(self.bin, "du"), f'#!/bin/sh\nwhile [ -e "{gate}" ]; do sleep 0.1; done\nexit 3\n', 0o755)
        tag(self.root, "old")
        r = self.hw("test", "f14", "--", "--lib", BKO_HOLT_WARM_CAP="0.000001")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"cargo test --no-fail-fast --offline --lib in {self.root}/f14/src/holt", self.calls_())
        self.assertNotIn("freed", rd(os.path.join(self.root, ".prune.log")), "the prune isn't at its du any more")
        os.unlink(gate)
        self.assertIn(f"can't tell what {self.root} holds", self.pruned())
        self.assertTrue(os.path.isdir(os.path.join(self.root, "old", "target")))

    def test_test_runs_when_no_prune_can_start(self):
        """Not even its log can be written, and the host side of it is broken."""
        os.makedirs(os.path.join(self.root, ".prune.log"))
        r = self.hw("test", "f14", BKO_HOLT_WARM_CAP="80")
        self.assertEqual(r.returncode, 0, r.stderr)
        host = os.path.join(self.repo, "testvm", "holt-warm-host.sh")
        text = rd(host)
        self.assertEqual(text.count("\ndo_cap() {\n"), 1)
        wr(host, text.replace("\ndo_cap() {\n", "\ndo_cap() {\n    exit 1\n"))
        r = self.hw("test", "f14", BKO_HOLT_WARM_CAP="80")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(len([x for x in self.calls_() if x.startswith("cargo test ")]), 2)

    def test_prune_log_starts_anew_at_1_mib(self):
        log = os.path.join(self.root, ".prune.log")
        wr(log, "x" * 1023 * 1024 + "\n")
        self.assertEqual(self.hw("test", "f14", BKO_HOLT_WARM_CAP="80").returncode, 0)
        self.assertTrue(self.pruned().startswith("xxx"))
        wr(log, "x" * 1025 * 1024 + "\n")
        self.assertEqual(self.hw("test", "f14", BKO_HOLT_WARM_CAP="80").returncode, 0)
        self.assertTrue(self.pruned().startswith("== "))
        self.assertTrue(rd(log + ".1").startswith("xxx"))

    def test_prune_to_a_cap(self):
        for name, days in (("old", 20), ("mid", 5), ("new", 0)):
            tag(self.root, name, days=days)
        r = self.hw("prune", "--host", "m@chopin.local", "--cap", "0.000001", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertRegex(r.stdout, r"would prune old: old/target .*, idle 480 h\nwould prune mid: mid/target ")
        r = self.hw("prune", "--host", "m@chopin.local", "--cap", "80")   # the cap alone: no 7 days' rule
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("freed 0 KiB", r.stdout)
        r = self.hw("prune", "--host", "m@chopin.local", "--cap", "80", "--days", "7")
        self.assertIn("prune old: old/target", r.stdout)
        r = self.hw("prune", "--host", "m@chopin.local", "--cap", "0.000001")
        self.assertRegex(r.stdout, r"(?s)prune mid: mid/target .*\nfreed [1-9]\d* KiB\n$")
        self.assertEqual([os.path.isdir(os.path.join(self.root, x, "target")) for x in ("old", "mid", "new")],
                         [False, False, True])

    def test_prune_on_named_hosts(self):
        t = tag(self.root, "old")
        r = self.hw("prune", "--host", "m@chopin.local", "--days", "7")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("== m@chopin.local", r.stdout)
        self.assertIn("prune old: old/target", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(t, "target")))
        self.assertTrue(os.path.isdir(os.path.join(t, "src")))

    def test_prune_defaults_to_the_default_hosts(self):
        r = self.hw("prune", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        hosts = [x[3:] for x in r.stdout.splitlines() if x.startswith("== ")]
        want = self.hosts_names("--default", "--arch", "amd64", "--field", "ssh")
        self.assertEqual(hosts, want)
        self.assertEqual(r.stdout.count("no " + self.root), len(want))

    def test_prune_bad_usage(self):
        self.assertEqual(self.hw("prune", "--days", "0").returncode, 2)
        self.assertEqual(self.hw("prune", "--bogus").returncode, 2)
        self.assertEqual(self.hw("prune", "--cap").returncode, 2)
        self.assertEqual(self.hw("prune", "--cap", "lots").returncode, 2)


if __name__ == "__main__":
    unittest.main()
