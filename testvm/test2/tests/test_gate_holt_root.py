"""gate:holt-root: holt's tests that only root can run, as root in a throwaway guest
(gate/holt-root.sh, t2lib/gate_judge_holt_root.py, gate.run_holt_root).  Which tests those are,
against holt's sources; the judge on a real run's output (cage, 2026-12-23) and on libtest's of
tests that failed; and the script, whole, with cargo, the test binaries and the guest faked
(a directory of this machine): its guest is gone and its RAM directory removed however it ends.
No host needed."""

import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_gate_holt as tgh  # noqa: E402
from test_gate_holt import setUpModule, tearDownModule  # noqa: E402,F401
from t2lib import gate, keys  # noqa: E402
from t2lib import gate_judge_holt as holt_judge  # noqa: E402
from t2lib import gate_judge_holt_root as judge  # noqa: E402
import test_gate_rescue as tgr  # noqa: E402
import world  # noqa: E402

tg, REPO = tgh.tg, tgh.REPO
SCRIPT = os.path.join(REPO, "testvm", "test2", "gate", "holt-root.sh")
HOLT_TEST = os.path.join(REPO, "testvm", "test2", "gate", "holt-test.sh")
FLAGS = "load::unflag::tests::kernel_flags_cleared_as_root"
CACHE = "mdsb::tests::superblock_read_past_the_cache"
BENEATH = "ovlorigin::tests::open_tree_sees_beneath"
E2E = "ovlorigin::tests::restored_btrfs_end_to_end"

# The run on cage: steps.tsv, tests.tsv, and the binaries' outputs.
STEPS = ("build\t0\t39\t\nguest\t0\t15\tport 33769\npackages\t0\t13\tmdadm cryptsetup-bin lvm2 xfsprogs btrfs-progs dosfstools\n"
         "run-lib\t0\t6\t\nrun-root_stack\t0\t4\t\n")
TESTS = "".join(f"{t}\t{n}\n" for t, n in (
    ("lib", CACHE), ("lib", "ovlorigin::tests::decodes_on_the_lower"), ("lib", BENEATH), ("lib", E2E),
    ("lib", "scenarios::zimaos::zimaos_check_past_the_disks_cache"),
    ("root_stack", "md_luks_lvm_stack"), ("root_stack", "zfs_mirror_pool"), ("lib", FLAGS)))
LIB = f"""
running 6 tests
test {FLAGS} ... ok
test {CACHE} ... ok
test ovlorigin::tests::decodes_on_the_lower ... ok
test {BENEATH} ... ok
test {E2E} ... ok
test scenarios::zimaos::zimaos_check_past_the_disks_cache ... ok

test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 2424 filtered out; finished in 5.21s

"""
LIB_ERR = """mount: /mnt/t/bko-holt-ovlorigin-e2e-2431-4/ovl: fsconfig() failed: Stale file handle.
       dmesg(1) may have more information after failed mount system call.
"""
STACK = """
running 2 tests
test md_luks_lvm_stack ... ok
test zfs_mirror_pool ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.21s

"""
# What libtest says of tests that failed (rustc 1.100, these names put in).
FAILURES = f"""
failures:

---- {CACHE} stdout ----
mdadm: something

thread '{CACHE}' (182663314) panicked at src/mdsb.rs:6:9:
not root, and BKO_HOLT_NEED_ROOT says the test has what it needs
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace

---- {E2E} stdout ----

thread '{E2E}' (182663312) panicked at src/ovlorigin.rs:22:9:
script failed:
truncate -s 64M var.img
mkfs.ext4 -q -F var.img
mkfs.ext4: No space left


failures:
    {CACHE}
    {E2E}

test result: FAILED. 4 passed; 2 failed; 0 ignored; 0 measured; 2424 filtered out; finished in 5.21s

"""


def outputs(**change):
    f = {"steps.tsv": STEPS, "tests.tsv": TESTS, "build.log": "    Finished `test` profile\n", "run-lib.log": LIB,
         "run-lib.err": LIB_ERR, "run-root_stack.log": STACK, "run-root_stack.err": "",
         "info.txt": "commit=" + "c" * 40 + "\ntoolchain=1.95.0\ntargets=lib root_stack\n"
                     "guest=debian13-zfs: 6.12.121+deb13-amd64 zfsutils-linux 2.3.9-0+deb13u1\nram_peak_kib=851556\n"}
    f.update({k.replace("__", ".").replace("run_", "run-"): v for k, v in change.items()})
    return {k: v for k, v in f.items() if v is not None}


class Sources(unittest.TestCase):
    """The tests the script finds, against holt's sources in this checkout."""

    @classmethod
    def setUpClass(cls):
        cls.src, cls.text = tgh.holt_sources(), tg.read_file(SCRIPT)
        cls.root = {p for p, t in cls.src.items() if re.search(r'^ *#\[ignore = "root only: ', t, re.M)}

    def test_it_runs_every_target_that_has_one(self):
        want = {"lib" if p.startswith("holt/src/") else os.path.basename(p)[:-3] for p in self.root}
        self.assertEqual([p for p in self.root if not re.match(r"holt/(src/.*|tests/[^/]*)\.rs\Z", p)], [])
        r = subprocess.run(["bash", SCRIPT, "--list"], capture_output=True, text=True, timeout=120)
        self.assertEqual((r.returncode, sorted(r.stdout.split())), (0, sorted(want)), r.stderr)
        self.assertLessEqual({"lib", "root_stack"}, want)

    def test_and_the_one_that_gate_holt_lets_check_nothing_for_want_of_root(self):
        also = re.search(r"^ALSO=\((.*)\)$", self.text, re.M).group(1).split()
        self.assertEqual(also, [t for t, who in holt_judge.SKIPS_OK["cargo-test.log"].items() if who.startswith("gate:holt-root")])
        for t in also:
            path = "holt/src/" + "/".join(t.split("::")[:-2]) + ".rs"
            self.assertRegex(self.src[path], r"\n *#\[test\]\n *fn %s\(" % t.rsplit("::", 1)[-1])
        # no other file has a test that wants root (skip.rs has the name, suite.rs tests the marker)
        wants = {p for p, t in self.src.items() if re.search(r"\bNEED_ROOT\b", t)}
        self.assertEqual(sorted(wants - self.root), sorted({"holt/src/load/unflag.rs", "holt/tests/common/skip.rs", "holt/tests/suite.rs"}))

    def test_the_names_it_shares(self):
        marker = re.search(r'const MARKER: &str = "([^"]+)";', self.src["holt/tests/common/skip.rs"]).group(1)
        self.assertEqual(judge.IDLE.findall("x\n" + marker + "a::b: not root\n"), [("a::b", "not root")])
        need = re.search(r'const NEED_ROOT: &str = "([^"]+)";', self.src["holt/tests/common/skip.rs"]).group(1)
        self.assertIn(f" {need}=1 timeout ", self.text)
        tc = re.compile(r"^tc=\$\{HOLT_RUST_TOOLCHAIN:-([^}]+)\}", re.M)
        self.assertEqual(tc.search(self.text).group(1), tc.search(tg.read_file(HOLT_TEST)).group(1))
        lib = tg.read_file(os.path.join(REPO, "testvm", "vm-lib.sh"))
        for f in re.findall(r"^(vm_\w+)\(\) ", FAKE_VM_LIB, re.M):
            self.assertRegex(lib, r"(?m)^%s\(\) \{$" % f)


class Inputs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.layers = gate.load_layers(REPO)
        cls.entry = gate.layer_entry(cls.layers, "holt-root")

    def test_the_layer(self):
        e = self.entry
        self.assertEqual((e["part"], e["families"], e["reserve"]), ("fast", ["gate"], [2, 4]))
        self.assertIn("holt-root", gate.family_layers("gate", self.layers)["fast"])
        for fam in ("holt", "stic"):          # GateTest2's alone (and SweepTest2's)
            self.assertNotIn("holt-root", sum(gate.family_layers(fam, self.layers).values(), []))
        self.assertIn("holt-root", gate.FAST_ORDER)
        # the plan keeps it off a host with no such guest, or no such toolchain
        pub = "~/backotter-work/vms/%s/id_ed25519.pub" % re.search(r"^GUEST=(\S+)$", tg.read_file(SCRIPT), re.M).group(1)
        self.assertEqual(gate.needed_inputs(e), [pub, tg.HOLT_TC_RUSTC])
        self.assertEqual(gate.lacking(e, {"host_inputs": {pub: "absent", tg.HOLT_TC_RUSTC: "sha256:1"}}), [pub])

    def test_it_is_keyed_on_all_of_holt_and_what_runs_it(self):
        src = tg.repo_source()

        def keyed(entry, path, groups=("harness", "judge")):
            pats = [p[len("tree:"):] if p.startswith("tree:") else p for g in groups for p in entry.get(g) or []]
            return any(keys.glob_re(p.lstrip("?")).match(path) for p in pats)
        for p in [p for p in src.files() if p.startswith("holt/")] + [
                "testvm/test2/gate/holt-root.sh", "testvm/vm-lib.sh", "testvm/vm-run", "testvm/holttest1d/holt_e2.py",
                "testvm/test2/t2lib/gate_judge_holt_root.py", "testvm/test2/t2lib/gate_judge.py"]:
            self.assertTrue(keyed(self.entry, p), p)
        r = tgh.resolve(src, "gate:holt-root")
        self.assertEqual((r.unknown, len(r.inputs["harness"])), ([], len(self.entry["harness"])))
        # its own files are no other layer's (but gate:selftest's, which tests every module)
        for n, e in gate.layer_entries(self.layers):
            if n not in ("holt-root", "selftest"):
                self.assertFalse(keyed(e, "testvm/test2/gate/holt-root.sh"), n)
                self.assertFalse(keyed(e, "testvm/test2/t2lib/gate_judge_holt_root.py"), n)


class Judge(unittest.TestCase):
    def judge(self, **change):
        f = outputs(**change)
        return judge.holt_root_outcome(gate.parse_steps(f.get("steps.tsv")), f, gate.parse_kv(f.get("info.txt")))

    def fails(self, want, **change):
        """The needs that fail, with their lines, and no other."""
        o = self.judge(**change)
        self.assertEqual((o.verdict, sorted(n for n, v in o.needs.items() if v != "PASS")), ("FAIL", sorted(want)))
        self.assertEqual(o.fails, [f"{n}: {why}" for n, why in want.items()])
        return o

    def test_a_run_whose_tests_all_passed(self):
        o = self.judge()
        self.assertEqual((o.verdict, o.fails, o.extra, o.ram_peak_kib, o.invalid), ("PASS", [], {"tests": 8}, 851556, None))
        self.assertEqual(sorted(o.needs), sorted(["build"] + [x.split("\t")[1].rsplit("::", 1)[-1] for x in TESTS.splitlines()]))

    def test_one_that_failed_says_why(self):
        log = LIB.split("\ntest result:")[0]
        for t in (CACHE, E2E):
            log = log.replace(f"test {t} ... ok", f"test {t} ... FAILED")
        self.fails({"superblock_read_past_the_cache": "not root, and BKO_HOLT_NEED_ROOT says the test has what it needs",
                    "restored_btrfs_end_to_end": "script failed: .. mkfs.ext4 -q -F var.img mkfs.ext4: No space left"},
                   run_lib__log=log + FAILURES, steps__tsv=STEPS.replace("run-lib\t0", "run-lib\t101"))

    def test_one_that_checked_nothing_is_no_pass(self):
        line = tgh.marker(FLAGS, "+i refused in /mnt/t/bko-holt-unflag-root-2431-1")
        self.fails({"kernel_flags_cleared_as_root": "checked nothing: +i refused in /mnt/t/bko-holt-unflag-root-2431-1"},
                   run_lib__err=LIB_ERR + line)

    def test_one_without_a_result_is_no_pass(self):
        self.fails({"open_tree_sees_beneath": "no result (lib: exit 0 after 6 s)"},
                   run_lib__log=LIB.replace(f"test {BENEATH} ... ok\n", ""))
        # its binary ran to its limit in it, or never ran
        cut = LIB[:LIB.index(f"test {E2E}")] + f"test {E2E} ... "
        o = self.fails(self.late(cut), run_lib__log=cut, steps__tsv=STEPS.replace("run-lib\t0\t6", "run-lib\t124\t900"))
        self.assertEqual((o.needs["md_luks_lvm_stack"], sum("no result" in x for x in o.fails)), ("PASS", 2))
        self.fails({"md_luks_lvm_stack": "no result (root_stack: didn't run)", "zfs_mirror_pool": "no result (root_stack: didn't run)"},
                   steps__tsv=STEPS.replace("run-root_stack\t0\t4\t\n", ""))

    @staticmethod
    def late(log):
        """What a library run cut off at its limit after LOG makes of each of its tests."""
        end = "(lib: exit 124 after 900 s)"
        return {n.rsplit("::", 1)[-1]: (f"ok, but its test binary isn't {end}" if f"test {n} ... ok" in log else f"no result {end}")
                for t, n in (x.split("\t") for x in TESTS.splitlines()) if t == "lib"}

    def test_a_childs_words_between_a_name_and_its_result(self):
        o = self.judge(run_root_stack__log=STACK.replace("md_luks_lvm_stack ... ok", 'md_luks_lvm_stack ...   Volume "x" made.\nok'))
        self.assertEqual((o.verdict, o.needs["md_luks_lvm_stack"]), ("PASS", "PASS"))

    def test_a_build_that_failed(self):
        log = "error[E0425]: cannot find value `x` in this scope\n --> src/mdsb.rs:3:5\nerror: could not compile `bko-holt`\n"
        o = self.fails({"build": "cannot find value `x` in this scope"}, steps__tsv="build\t101\t20\t\n",
                       tests__tsv=None, run_lib__log=None, build__log=log)
        self.assertEqual(o.needs, {"build": "FAIL"})
        self.fails({"build": "didn't run"}, steps__tsv="")

    def test_an_empty_list_is_no_pass(self):
        self.fails({"tests": "no root-only test was found"}, tests__tsv="")

    def test_two_of_one_name(self):
        o = self.judge(tests__tsv=TESTS + "root_stack\tother::zfs_mirror_pool\n")
        self.assertEqual((o.needs["zfs_mirror_pool"], o.needs["other::zfs_mirror_pool"]), ("PASS", "FAIL"))


class RootIO(tgr.RescueIO):
    """A host whose holt-root.sh ended with exit RC and left FILES; LOST: names it doesn't give."""

    def __init__(self, files, rc=0, lost=()):
        super().__init__(files)
        self.rc, self.lost = rc, lost

    def sh(self, host, cmd, timeout=60, input=None):
        got = super().sh(host, cmd, timeout, input)
        return (0, f"{self.rc}\n1000\n", "") if "cat .exit" in cmd and got[1].strip() else got

    def fetch(self, host, d, names):
        return {n: t for n, t in super().fetch(host, d, names).items() if n not in self.lost}


class Runner(unittest.TestCase):
    def go(self, io):
        env, _ = tg.env_with(io, ["gate:holt-root"])
        r = gate.run_layers(None, ["holt-root"], "fast", env=env)
        return r, r["cells"][0]

    def test_a_run(self):
        io = RootIO(outputs())
        r, c = self.go(io)
        self.assertEqual((r["exit"], c["verdict"], c["fails"]), (0, "PASS", []))
        start = next(x[2] for x in io.calls if x[0] == "start")
        self.assertIn("~/backotter-work/cmp-run.sh --reserve 2 4", start)
        self.assertIn("/testvm/test2/gate/holt-root.sh --out ", start)
        self.assertIn("--ram /mnt/bko-ram/t2g-20261108T0500-4f2a-holt-root", start)
        self.assertIn("WEAR_TAG=gate:t2g-20261108T0500-4f2a:holt-root ", start)
        self.assertEqual(io.put, [])                                  # holt/ is in every copy
        row = io.rows[0]
        self.assertEqual((row["cell"], len(row["needs"]), row["ram_peak_kib"], row["meta"]["holt"]["guest"]),
                         ("gate:holt-root", 9, 851556, "debian13-zfs: 6.12.121+deb13-amd64 zfsutils-linux 2.3.9-0+deb13u1"))

    def test_a_test_that_fails_fails_the_layer(self):
        r, c = self.go(RootIO(outputs(run_lib__log=LIB.replace(f"test {CACHE} ... ok", f"test {CACHE} ... FAILED") + FAILURES,
                                      steps__tsv=STEPS.replace("run-lib\t0", "run-lib\t101"))))
        self.assertEqual((r["exit"], c["verdict"], c["needs"]["superblock_read_past_the_cache"]), (1, "FAIL", "FAIL"))

    def test_a_guest_without_packages_is_harness(self):
        """Neither a PASS nor a FAIL: it says nothing about holt."""
        why = "holt-root: the guest got no packages (its network, or Debian's mirror): E: Failed to fetch x"
        r, c = self.go(RootIO({"steps.tsv": STEPS.split("run-lib")[0].replace("packages\t0", "packages\t100"),
                               "job.log": "21:00:00 holt-root: end packages: exit 100, 62s\n" + why + "\n"}, rc=3))
        self.assertEqual((r["exit"], c["verdict"]), (1, "HARNESS"))
        self.assertIn("holt-root.sh exit 3: ", c["fails"][0])
        self.assertIn(why, c["fails"][0])

    def test_outputs_that_cant_be_read_are_no_failure_of_holts(self):
        _, c = self.go(RootIO(outputs(), lost=("run-lib.log",)))
        self.assertEqual(c["verdict"], "HARNESS")
        self.assertIn("can't read what holt-root.sh left on ", c["fails"][0])


# --- gate/holt-root.sh -----------------------------------------------------------------------

# rustup's cargo: the build makes FAKE_DIR/built's binaries, and says so as cargo does.
FAKE_CARGO = r"""#!/bin/bash
tc=${1#+}; shift
[[ $tc == "${FAKE_TC:-1.95.0}" ]] || exit 1
[[ ${1:-} == -V ]] && { echo "cargo $tc (fake)"; exit 0; }
echo "cargo $*" >>"$FAKE_DIR/calls"
if [[ -n ${FAKE_BUILD_ERROR:-} ]]; then echo "$FAKE_BUILD_ERROR" >&2; exit 101; fi
for n in lib:bko_holt:true test:root_stack:true bin:bko-holt:false; do
    IFS=: read -r kind name test <<<"$n"
    mkdir -p "$CARGO_TARGET_DIR/debug"
    cp "$FAKE_DIR/fake-test" "$CARGO_TARGET_DIR/debug/$name"
    echo '{"reason":"compiler-artifact","target":{"kind":["'$kind'"],"name":"'$name'"},"profile":{"test":'$test'},"executable":"'"$CARGO_TARGET_DIR/debug/$name"'"}'
done
"""
# A libtest binary: its tests are FAKE_DIR/tests.NAME's lines, NAME and why it is ignored.
FAKE_TEST = r"""#!/bin/bash
list=$FAKE_DIR/tests.$(basename "$0")
case "$*" in
    "--ignored --list") awk -F'\t' '$2 != "" { print $1 ": test" }' "$list"; echo; echo "N tests, 0 benchmarks" ;;
    "--exact "*) shift; for n; do awk -F'\t' -v n="$n" '$1 == n { print "test " n " ... ignored, " $2 }' "$list"; done ;;
    "--include-ignored --test-threads 1 --exact "*)
        shift 4
        echo "run $(basename "$0") $* ROOT=${BKO_HOLT_NEED_ROOT-} TMPDIR=$TMPDIR BIN=$BKO_HOLT_BIN" >>"$FAKE_DIR/calls"
        touch "$FAKE_DIR/running"
        [[ -z ${FAKE_GONE:-} ]] || { touch "$FAKE_DIR/gone"; exit 255; }
        [[ -z ${FAKE_SLOW:-} ]] || sleep "$FAKE_SLOW"
        [[ -z ${FAKE_UNTIL:-} ]] || for ((i = 0; i < 300; i++)); do [[ ! -e $FAKE_UNTIL ]] || break; sleep 0.1; done
        rc=0
        for n; do if [[ $n == "${FAKE_FAIL:-}" ]]; then echo "test $n ... FAILED"; rc=101; else echo "test $n ... ok"; fi; done
        exit $rc ;;
    *) echo "fake test: $*" >&2; exit 2 ;;
esac
"""
# vm-lib.sh, its guest a directory of this machine: a command's /root/t, /mnt/t and /etc are there.
FAKE_VM_LIB = r"""VM_PID=""
vm_boot() {
    echo "boot $* RAM_DIR=$RAM_DIR WORK=$WORK" >>"$FAKE_DIR/calls"
    [[ -z ${FAKE_NO_BOOT:-} ]] || return 1
    mkdir -p "$3"
    "$FAKE_PY" -I -c 'import os; os.setsid(); os.execvp("sleep", ["sleep", "600"])' &
    VM_PID=$!
    echo "$VM_PID" >"$FAKE_DIR/vm.pid"
}
fake_guest() {
    local c=$1 g=$FAKE_DIR/guest
    [[ ! -e $FAKE_DIR/gone ]] || return 255
    mkdir -p "$g/root/t" "$g/mnt/t"
    case $c in *mkfs.ext4*) return 0 ;; esac
    c=${c//\/root\/t/$g/root/t} c=${c//\/mnt\/t/$g/mnt/t} c=${c//\/etc\//$g/etc/}
    c=${c//\/usr\/sbin:\/usr\/bin:\/sbin:\/bin/$FAKE_DIR/gbin:$PATH}
    PATH=$FAKE_DIR/gbin:$PATH /bin/sh -c "$c"
}
vm_ssh() { fake_guest "$1"; }
vm_sh() { fake_guest "$1"; }
vm_put() { [[ ! -e $FAKE_DIR/gone ]] && cp "$1" "$FAKE_DIR/guest$2"; }
vm_halt() {
    [[ -n $VM_PID ]] || return 0
    echo "halt $VM_PID" >>"$FAKE_DIR/calls"
    kill "$VM_PID"; wait "$VM_PID" 2>/dev/null
    VM_PID=""
}
"""
GUEST_BIN = {
    "timeout": "#!/bin/sh\nshift 3\nexec \"$@\"\n",                               # timeout -k 10 900 CMD...
    "dpkg-query": "#!/bin/sh\ncase \"$*\" in *zfsutils-linux*) echo installed ;; esac\n",
    "apt-get": "#!/bin/sh\necho \"apt-get $*\" >>\"$FAKE_DIR/calls\"\n"
               "[ -z \"$FAKE_NO_NET\" ] || { echo \"E: Failed to fetch http://deb.debian.org/x\"; exit 100; }\n",
}


class Script(unittest.TestCase):
    """holt-root.sh, whole, with a /mnt/bko-ram and a home of the test's own."""

    def setUp(self):
        self.d = tempfile.mkdtemp(prefix="t2hr", dir=tgh._tmp)
        self.top, self.ram, self.home = (os.path.join(self.d, n) for n in ("copy", "ram", "home"))
        self.fake = os.path.join(self.d, "fake")
        os.makedirs(self.ram)
        world.write(self.d, "bin/cargo", FAKE_CARGO, 0o755)
        world.write(self.d, "bin/mountpoint", "#!/bin/bash\nexit 0\n", 0o755)
        world.write(self.fake, "fake-test", FAKE_TEST, 0o755)
        for n, t in GUEST_BIN.items():
            world.write(self.fake, "gbin/" + n, t, 0o755)
        world.write(self.fake, "tests.lib", f"{CACHE}\troot only: a loop device\na::pinned\trecords-7: a bug\nb::hand\tneeds BKO_X\n{FLAGS}\t\n")
        world.write(self.fake, "tests.root_stack", "md_luks_lvm_stack\troot only: real stacks\nzfs_mirror_pool\troot only: real stacks\n")
        world.write(self.home, "backotter-work/vms/debian13-zfs/debian13-zfs.qcow2", "")
        for p, t in {"holt/Cargo.toml": tg.HOLT_TOML % "1.95", "holt/src/mdsb.rs": '    #[ignore = "root only: a loop device"]\n',
                     "holt/tests/root_stack.rs": '#[ignore = "root only: real stacks"]\n', "holt/tests/cli.rs": "// root only: no\n",
                     "testvm/vm-lib.sh": FAKE_VM_LIB, "COMMIT": "c" * 40 + "\n"}.items():
            world.write(self.top, p, t)
        os.makedirs(os.path.join(self.top, "testvm", "holttest1d"))
        shutil.copy(os.path.join(REPO, "testvm", "holttest1d", "holt_e2.py"), os.path.join(self.top, "testvm", "holttest1d"))
        text = tg.read_file(SCRIPT)
        self.assertIn("/mnt/bko-ram", text)
        world.write(self.top, "testvm/test2/gate/holt-root.sh", text.replace("/mnt/bko-ram", self.ram), 0o755)
        self.out, self.run_ram = os.path.join(self.d, "out"), os.path.join(self.ram, "run-holt-root")

    def cmd(self, **env):
        e = {k: v for k, v in os.environ.items() if not k.startswith(("HOLT_", "RUSTUP_", "CARGO", "BKO_HOLT", "FAKE_", "VM_"))}
        e.update(CARGO=os.path.join(self.d, "bin", "cargo"), PATH=os.path.join(self.d, "bin") + os.pathsep + os.environ["PATH"],
                 HOME=self.home, FAKE_DIR=self.fake, FAKE_PY=sys.executable, **env)
        return dict(args=["bash", os.path.join(self.top, "testvm/test2/gate/holt-root.sh"), "--out", self.out, "--ram", self.run_ram],
                    env=e, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)

    def calls(self):
        p = os.path.join(self.fake, "calls")
        return tg.read_file(p).splitlines() if os.path.exists(p) else []

    def ended(self):
        """Its guest was taken down by the pid it was started as, and its RAM directory is gone."""
        pid = os.path.join(self.fake, "vm.pid")
        if os.path.exists(pid):
            pid = int(tg.read_file(pid))
            self.assertEqual([c for c in self.calls() if c.startswith("halt")], [f"halt {pid}"])
            self.assertRaises(ProcessLookupError, os.kill, pid, 0)
        self.assertEqual(os.listdir(self.ram), [])

    def run_it(self, rc=0, **env):
        """(what it printed, its files) of a run that ends with exit RC."""
        r = subprocess.run(timeout=180, **self.cmd(**env))
        self.assertEqual(r.returncode, rc, r.stdout)
        self.ended()
        names = os.listdir(self.out) if os.path.isdir(self.out) else []
        return r.stdout, {n: tg.read_file(os.path.join(self.out, n)) for n in names if os.path.isfile(os.path.join(self.out, n))}

    def judged(self, f):
        return judge.holt_root_outcome(gate.parse_steps(f["steps.tsv"]), f, gate.parse_kv(f["info.txt"]))

    def test_a_run(self):
        # Until the sampler has seen something in the RAM directory: its first look is at empty directories, 0 KiB on a
        # tmpfs, and this run is over before its next, a second later.
        _, f = self.run_it(FAKE_UNTIL=os.path.join(self.run_ram, ".peak"))
        o = self.judged(f)
        self.assertEqual((o.verdict, o.fails), ("PASS", []))
        self.assertEqual(sorted(o.needs), ["build", "kernel_flags_cleared_as_root", "md_luks_lvm_stack",
                                           "superblock_read_past_the_cache", "zfs_mirror_pool"])
        self.assertGreater(o.ram_peak_kib, 0)
        g = self.fake + "/guest"
        env = f"ROOT=1 TMPDIR={g}/mnt/t BIN={g}/root/t/bko-holt"
        c = self.calls()
        self.assertEqual(c[0], "cargo test --locked --offline --no-run --message-format=json-render-diagnostics --lib --test root_stack")
        self.assertRegex(c[1], r"^boot debian13-zfs \d+ %s/vm --ram --memory 3072 RAM_DIR=%s/vm WORK=%s/backotter-work$"
                               % (self.out, self.run_ram, self.home))
        self.assertRegex(c[2], r"^apt-get update ")
        self.assertRegex(c[3], r"^apt-get install -y .* mdadm cryptsetup-bin lvm2 e2fsprogs xfsprogs btrfs-progs dosfstools fdisk$")
        # each binary's own, and no other test
        self.assertEqual(c[4:6], [f"run lib {CACHE} {FLAGS} {env}", f"run root_stack md_luks_lvm_stack zfs_mirror_pool {env}"])
        self.assertEqual([s.split("\t")[0] for s in f["steps.tsv"].splitlines()], ["build", "guest", "packages", "run-lib", "run-root_stack"])

    def test_one_that_fails(self):
        _, f = self.run_it(FAKE_FAIL="zfs_mirror_pool")
        o = self.judged(f)
        self.assertEqual((o.verdict, o.fails), ("FAIL", ["zfs_mirror_pool: it failed"]))

    def test_a_build_that_fails_boots_nothing(self):
        _, f = self.run_it(FAKE_BUILD_ERROR="error[E0425]: cannot find value `x` in this scope")
        self.assertEqual(self.judged(f).fails, ["build: cannot find value `x` in this scope"])
        self.assertEqual(len(self.calls()), 1)

    def test_no_network_no_guest_or_a_guest_that_goes_away_is_exit_3(self):
        for env, why in (({"FAKE_NO_NET": "1"}, "the guest got no packages (its network, or Debian's mirror): "
                                                "E: Failed to fetch http://deb.debian.org/x"),
                         ({"FAKE_NO_BOOT": "1"}, "the guest debian13-zfs didn't boot"),
                         ({"FAKE_GONE": "1"}, "the guest went away in run-lib (exit 255)")):
            with self.subTest(why):
                for n in ("calls", "vm.pid", "gone"):
                    if os.path.exists(os.path.join(self.fake, n)):
                        os.unlink(os.path.join(self.fake, n))
                said, _ = self.run_it(rc=3, **env)
                self.assertEqual(said.splitlines()[-1], "holt-root: " + why)

    def test_a_stop_takes_the_guest_down(self):
        """As the runner stops a job (hostjob.stop): a TERM to its process group."""
        p = subprocess.Popen(start_new_session=True, **self.cmd(FAKE_SLOW="600"))
        try:
            end = time.time() + 150
            while not os.path.exists(os.path.join(self.fake, "running")) and p.poll() is None and time.time() < end:
                time.sleep(0.1)
            self.assertIsNone(p.poll())
            os.kill(int(tg.read_file(os.path.join(self.fake, "vm.pid"))), 0)
            os.killpg(p.pid, signal.SIGTERM)
            out, _ = p.communicate(timeout=60)
        finally:
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGKILL)
                p.communicate()
        self.assertEqual(p.returncode, 130, out)
        self.ended()

    def test_tests_it_cant_find_are_no_pass(self):
        """A binary that names no test for the reason its source gives (libtest's words have changed, say)."""
        world.write(self.fake, "tests.root_stack", "md_luks_lvm_stack\tas root\n")
        said, _ = self.run_it(rc=2)
        self.assertEqual(said.splitlines()[-1], "holt-root: root_stack has a root-only test, and its binary names none")
        self.assertFalse([c for c in self.calls() if c.startswith("boot")])

    def test_what_it_refuses(self):
        self.assertIn("no Rust 1.95.0", self.run_it(rc=2, FAKE_TC="1.90.0")[0])
        os.unlink(os.path.join(self.home, "backotter-work/vms/debian13-zfs/debian13-zfs.qcow2"))
        self.assertIn("no guest debian13-zfs here", self.run_it(rc=2)[0])
        self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
