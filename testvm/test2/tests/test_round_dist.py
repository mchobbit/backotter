"""A round's binaries and the shared bin sets reach every host, not only the build hosts
(gaps P7, P17, P22): stick/build-round.sh --dist-hosts and --dist-only (a round's bin from
Chopin to hosts that build nothing, checked there by sha256), testvm/promote-bins.sh
(bko-bin, cmp-bin and holt-bin from a build host), stic.py's round_step (built on the
table's build hosts whatever --hosts names, then copied to the rest) and holt.py's
ensure_holt (bko-holt built on build hosts only, shipped to every host when asked).

The shell scripts run against fake hosts: ssh runs the command here, in a directory that
is the host's home; rsync maps HOST:PATH there and runs this Mac's rsync; flock refuses
while the world's lock-held file exists."""

import contextlib
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

# The farm these tests model: the host table as it was on 2026-11-28 (testvm/test2/tests/
# farm/hosts.json), not the live testvm/hosts.json, whose hosts come and go (copland out
# from 2026-11-29); before t2lib reads it.  A BKO_HOSTS_JSON already set wins.
FARM_HOSTS = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "farm", "hosts.json"))
os.environ.setdefault("BKO_HOSTS_JSON", FARM_HOSTS)

HERE = os.path.dirname(os.path.abspath(__file__))
T2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(T2)
REPO = os.path.dirname(TESTVM)
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

from t2lib import holt, stic  # noqa: E402
from t2lib import hosts as H  # noqa: E402
import test_holt  # noqa: E402
import test_stic  # noqa: E402

BUILD_ROUND = os.path.join(REPO, "stick", "build-round.sh")
PROMOTE = os.path.join(TESTVM, "promote-bins.sh")
REAL_RSYNC = shutil.which("rsync")

FAKE_SSH = r'''#!/usr/bin/env python3
import os, subprocess, sys
root = os.environ["FAKE_ROOT"]
a = sys.argv[1:]
while a and a[0].startswith("-"):
    a = a[2:] if a[0] in ("-o", "-p", "-i", "-l") else a[1:]
dest, cmd = a[0], " ".join(a[1:])
host = dest.split("@")[-1].split(".")[0]
with open(os.path.join(root, "log"), "a") as f:
    f.write(f"ssh {host} {cmd}\n")
if os.path.exists(os.path.join(root, "down-" + host)):
    sys.stderr.write(f"ssh: connect to host {dest}: No route to host\n")
    sys.exit(255)
home = os.path.join(root, "hosts", host)
os.makedirs(home, exist_ok=True)
env = dict(os.environ, HOME=home, FAKE_ON=host)
if os.path.isdir(os.path.join(home, "bin")):   # the host's own tools first
    env["PATH"] = os.path.join(home, "bin") + os.pathsep + env["PATH"]
sys.exit(subprocess.run(["bash", "-c", cmd], cwd=home, env=env).returncode)
'''

FAKE_RSYNC = r'''#!/usr/bin/env python3
import os, re, sys
root = os.environ["FAKE_ROOT"]
on = os.environ.get("FAKE_ON")
out, remote, a = [], False, sys.argv[1:]
i = 0
while i < len(a):
    x = a[i]
    if x == "-e":
        i += 2
        continue
    m = re.match(r"(?:[\w.-]+@)?([\w-]+)(?:\.[\w.-]+)?:(.*)$", x)
    if m and not x.startswith("-"):
        remote = True
        host = m.group(1)
        if os.path.exists(os.path.join(root, "down-" + host)):
            sys.exit(255)
        p = m.group(2)
        x = p if p.startswith("/") else os.path.join(root, "hosts", host, p)
    out.append(x)
    i += 1
with open(os.path.join(root, "log"), "a") as f:
    f.write(f"rsync on={on or 'mac'} {' '.join(sys.argv[1:])}\n")
if on and remote and os.path.exists(os.path.join(root, "noh2h")):
    sys.stderr.write("ssh: Host key verification failed.\n")
    sys.exit(12)
os.execv(os.environ["FAKE_REAL_RSYNC"], ["rsync"] + out)
'''

# (A shared flock is the image round's lock, images/.round.lock, which round-held holds.)
FAKE_FLOCK = ('#!/bin/sh\ncase " $* " in *" -s "*) [ -e "$FAKE_ROOT/round-held" ] && exit 1; exit 0 ;; esac\n'
              '[ -e "$FAKE_ROOT/lock-held" ] && exit 1\nexit 0\n')

# build-round.sh's BKO_PICK_HOST: the host the world's "pick" file names (pick-host's
# answer), else no host (exit 1), as pick-host when every candidate was dropped.
FAKE_PICK = ('#!/bin/sh\necho "pick-host $*" >>"$FAKE_ROOT/log"\n'
             '[ -s "$FAKE_ROOT/pick" ] || exit 1\ncat "$FAKE_ROOT/pick"\n')

# BKO_CAPS for build-round.sh's deal: what each build host has, instead of the
# read-only ssh probe (no Go, Rust or guest image exists under a fake host's home).
ALL_CAPS = "go,musl,arm64-musl,dragonfly,haiku,zig,vm-freebsd,vm-netbsd,vm-openbsd,vm-illumos"


@contextlib.contextmanager
def no_build_role(*names):
    """The host table with the build role taken off NAMES, in a temporary file
    (BKO_HOSTS_JSON): what a run whose --hosts holds no build host sees."""
    from unittest import mock
    with open(H.path(), encoding="utf-8") as f:
        t = json.load(f)
    for r in t["hosts"]:
        if r["name"] in names and "build" in r["roles"]:
            r["roles"] = [x for x in r["roles"] if x != "build"]
    with tempfile.TemporaryDirectory() as d:
        p = os.path.join(d, "hosts.json")
        with open(p, "w", encoding="utf-8") as f:
            json.dump(t, f)
        with mock.patch.dict(os.environ, {H.ENV: p}):
            yield


def caps(**per_host):
    """BKO_CAPS: every build host fully capable, less what a keyword takes away
    (caps(cinqcent="go,musl") gives cinqcent those two alone)."""
    return " ".join(f"{h}={per_host.get(h, ALL_CAPS)}" for h in ("chopin", "cinqcent", "copland", "cage"))


# A stand-in for a host's part of build-round.sh: it "builds" whatever --units
# names (one file a unit, and its commit file), writes the build-HOST.files and
# .tsv the gather takes, and makes its own SHA256SUMS, as the real part does.
FAKE_PART = r'''#!/usr/bin/env bash
mode="" units="" dry=no
while [[ $# -gt 1 ]]; do
    case $1 in --host) mode=$2; shift ;; --units) units=$2; shift ;; --sums) mode=sums ;;
               --dry-run) dry=yes ;; esac
    shift
done
b=$BKO_ROUNDS/round${@: -1}/bin
mkdir -p "$b"
sums() {
    (cd "$b" && find . -type f ! -name 'SHA256SUMS*' ! -name 'build-*' | LC_ALL=C sort |
        xargs sha256sum > SHA256SUMS)
}
[[ $mode == sums ]] && { sums; exit 0; }
[[ $dry == yes ]] && exit 0
: > "$b/build-$mode.files"
: > "$b/build-$mode.tsv"
for u in ${units//,/ }; do
    case $u in
      restic) n=restic-bko d=linux ;;
      *) n=rustic-bko d=$u ;;
    esac
    mkdir -p "$b/$d"
    echo "$n $d" > "$b/$d/$n"
    case $n in
      restic-bko) echo "$RESTIC_COMMIT (from src/restic)" ;;
      *) printf '%s (local, unpushed, from src/rustic)\nrustic_core %s (local, unpushed, from src/rustic_core)\n' \
             "$RUSTIC_COMMIT" "$RUSTIC_CORE_COMMIT" ;;
    esac > "$b/$d/${n%-bko}-commit"
    printf '%s\t%s\t%s\tbuilt\t1\tx\ty\n' "$mode" "$n" "$d" >> "$b/build-$mode.tsv"
    printf '%s\n' "$d/$n" "$d/${n%-bko}-commit" >> "$b/build-$mode.files"
done
sums
'''


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


class World:
    """Fake hosts under a temporary directory: ROOT/hosts/NAME is NAME's home."""

    def __init__(self):
        self.root = tempfile.mkdtemp(prefix="t2-dist-")
        self.bin = os.path.join(self.root, "bin")
        os.makedirs(self.bin)
        for name, text in (("ssh", FAKE_SSH), ("rsync", FAKE_RSYNC), ("flock", FAKE_FLOCK), ("pick-host", FAKE_PICK)):
            p = os.path.join(self.bin, name)
            with open(p, "w") as f:
                f.write(text)
            os.chmod(p, 0o755)
        if not shutil.which("sha256sum"):   # (an older Mac: shasum does what the hosts' sha256sum does)
            p = os.path.join(self.bin, "sha256sum")
            with open(p, "w") as f:
                f.write('#!/bin/sh\nexec shasum -a 256 "$@"\n')
            os.chmod(p, 0o755)
        self.tmp = os.path.join(self.root, "tmp")
        os.makedirs(self.tmp)

    def close(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def home(self, host):
        return os.path.join(self.root, "hosts", host)

    def put(self, host, rel, text, mode=0o644):
        p = os.path.join(self.home(host), rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)
        os.chmod(p, mode)
        return p

    def read(self, host, rel):
        try:
            with open(os.path.join(self.home(host), rel)) as f:
                return f.read()
        except OSError:
            return None

    def files(self, host, rel):
        top = os.path.join(self.home(host), rel)
        out = {}
        for dp, dns, fns in os.walk(top):
            for n in fns:
                p = os.path.join(dp, n)
                with open(p) as f:
                    out[os.path.relpath(p, top)] = f.read()
        return out

    def untouched(self, host):
        """Nothing was written on HOST (an ssh that only asked it something leaves its home empty)."""
        return not self.files(host, ".")

    def sums(self, host, rel, skip=("SHA256SUMS",)):
        """SHA256SUMS of HOST:REL, as build-round.sh's shasums makes it."""
        top = os.path.join(self.home(host), rel)
        lines = []
        for r in sorted(self.files(host, rel)):
            if os.path.basename(r) in skip or os.path.basename(r).startswith("build-"):
                continue
            with open(os.path.join(top, r), "rb") as f:
                lines.append(f"{hashlib.sha256(f.read()).hexdigest()}  ./{r}\n")
        return "".join(lines)

    def flag(self, name, on=True):
        p = os.path.join(self.root, name)
        if on:
            open(p, "w").close()
        elif os.path.exists(p):
            os.unlink(p)

    def pick(self, host):
        """What the fake pick-host answers (None: no host, exit 1)."""
        with open(os.path.join(self.root, "pick"), "w") as f:
            f.write(f"{host}\n" if host else "")

    def log(self):
        try:
            with open(os.path.join(self.root, "log")) as f:
                return f.read().splitlines()
        except OSError:
            return []

    def run(self, argv, env=None):
        e = dict(os.environ)
        for k in (H.ENV, "CHOPIN", "CINQCENT", "BKO_ROUNDS", "BKO_REMOTE_DIR", "BKO_WORK_REMOTE", "BKO_CAPS"):
            e.pop(k, None)
        e[H.ENV] = FARM_HOSTS   # the farm these tests model, not the live table
        e.update(PATH=self.bin + os.pathsep + e["PATH"], FAKE_ROOT=self.root, FAKE_REAL_RSYNC=REAL_RSYNC,
                 TMPDIR=self.tmp, BKO_PICK_HOST=os.path.join(self.bin, "pick-host"), **(env or {}))
        return subprocess.run(["bash"] + list(argv), capture_output=True, text=True, env=e, timeout=120,
                              cwd=self.root)


def round_bin(w, host="chopin", rnd="r1", extra=None):
    """A built round's bin on HOST, with its commit files and SHA256SUMS."""
    b = f"backotter-work/round{rnd}/bin"
    w.put(host, f"{b}/linux/restic-bko", "restic-bko linux\n", 0o755)
    w.put(host, f"{b}/linux/restic-commit", "a" * 40 + " (from src/restic)\n")
    for d in ("linux", "freebsd"):
        w.put(host, f"{b}/{d}/rustic-bko", f"rustic-bko {d}\n", 0o755)
        w.put(host, f"{b}/{d}/rustic-commit", "b" * 40 + " (local, unpushed, from src/rustic)\n"
              "rustic_core " + "c" * 40 + " (local, unpushed, from src/rustic_core)\n")
    w.put(host, f"{b}/restic-commit", "abc\n")
    w.put(host, f"{b}/build-chopin.files", "linux/restic-bko\nlinux/rustic-bko\nrestic-commit\n")
    w.put(host, f"{b}/build-chopin.tsv", "chopin\trestic-bko\tlinux\tbuilt\t1\tx\ty\n")
    w.put(host, f"{b}/build-cinqcent.files", "freebsd/rustic-bko\n")
    for k, v in (extra or {}).items():
        w.put(host, f"{b}/{k}", v)
    w.put(host, f"{b}/SHA256SUMS", w.sums(host, b))
    return b


@unittest.skipUnless(REAL_RSYNC, "no rsync here")
class BuildRoundDist(unittest.TestCase):
    """build-round.sh --dist-hosts / --dist-only: the round's bin, whole, from the source build
    host to hosts that build nothing; checked there by sha256sum -c and SHA256SUMS."""

    def setUp(self):
        self.w = World()
        self.addCleanup(self.w.close)

    def br(self, *args, env=None):
        return self.w.run([BUILD_ROUND] + list(args), env)

    def test_dist_only_copies_and_checks(self):
        b = round_bin(self.w)
        r = self.br("--dist-only", "--dist-hosts", "cage,copland", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for h in ("cage", "copland"):
            self.assertEqual(self.w.files(h, b), self.w.files("chopin", b), h)
            self.assertIn(f"{h}: {b} copied from chopin, 7 sums checked there", r.stdout)
        self.assertTrue(self.w.untouched("cinqcent"))   # a build host not named: only asked
        # host to host: rsync ran on chopin
        self.assertTrue(any(x.startswith("rsync on=chopin ") and "m@cage.local:" in x for x in self.w.log()))

    def test_dist_through_the_mac_when_hosts_cant_reach_each_other(self):
        b = round_bin(self.w)
        self.w.flag("noh2h")
        r = self.br("--dist-only", "--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage: chopin can't copy to m@cage.local: through the Mac", r.stdout)
        self.assertEqual(self.w.files("cage", b), self.w.files("chopin", b))
        self.assertEqual(os.listdir(self.w.tmp), [])   # the Mac's copy is gone

    def test_dist_all_means_every_enabled_host_that_doesnt_build(self):
        round_bin(self.w)
        r = self.br("--dist-only", "--dry-run", "--dist-hosts", "all", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        named = [x.split()[1].rstrip(":") for x in r.stdout.splitlines() if "would copy" in x]
        # every enabled amd64 host but the one the copies come from (chopin, the
        # table's first build host, which --dist-only takes by default);
        # bigfoot is an arm64 one; nothing is written
        self.assertEqual(named, ["cinqcent", "copland", "cage", "czerny", "choubox"])
        self.assertTrue(self.w.untouched("cage"))
        r = self.br("--dist-only", "--dry-run", "--hosts", "cinqcent", "--dist-hosts", "all", "r1")
        named = [x.split()[1].rstrip(":") for x in r.stdout.splitlines() if "would copy" in x]
        self.assertEqual(named, ["chopin", "copland", "cage", "czerny", "choubox"])

    def test_a_source_that_doesnt_check_is_copied_nowhere(self):
        b = round_bin(self.w)
        self.w.put("chopin", f"{b}/linux/rustic-bko", "changed after SHA256SUMS\n")
        r = self.br("--dist-only", "--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("FAILED: chopin:" + b + " has no SHA256SUMS that checks: copied to no host", r.stdout)
        self.assertTrue(self.w.untouched("cage"))

    def test_a_host_that_is_down_fails_alone(self):
        b = round_bin(self.w)
        self.w.flag("down-copland")
        r = self.br("--dist-only", "--dist-hosts", "copland,cage", "r1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("copland: FAILED: can't reach m@copland.local", r.stdout)
        self.assertEqual(self.w.files("cage", b), self.w.files("chopin", b))

    def test_a_copy_that_differs_there_fails(self):
        b = round_bin(self.w)

        # cage's sha256sum: a disk that returns other bytes
        self.w.put("cage", "bin/sha256sum", '#!/bin/sh\necho "x: FAILED" >&2; exit 1\n', 0o755)
        r = self.br("--dist-only", "--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(f"cage: FAILED: m@cage.local:{b} doesn't check against its SHA256SUMS", r.stdout)

    def test_the_source_is_the_one_build_host(self):
        b = round_bin(self.w, "cinqcent")
        r = self.br("--dist-only", "--hosts", "cinqcent", "--dist-hosts", "cage", "r1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.w.files("cage", b), self.w.files("cinqcent", b))
        self.assertTrue(self.w.untouched("chopin"))

    def test_refusals(self):
        def no(args, msg):
            r = self.br(*args)
            self.assertEqual(r.returncode, 2, (args, r.stdout, r.stderr))
            self.assertIn(msg, r.stderr, args)
        no(["--dist-only", "r1"], "--dist-only needs --dist-hosts")
        no(["--dist-only", "--dist-hosts", "liszt", "r1"], "liszt isn't an enabled host of testvm/hosts.json")
        no(["--dist-only", "--dist-hosts", "bigfoot2", "r1"], "bigfoot2 isn't an enabled host of testvm/hosts.json")
        no(["--dist-only", "--dist-hosts", "chopin", "r1"],
           "--dist-hosts: chopin is where the copies come from")
        no(["--hosts", "liszt", "--dist-only", "--dist-hosts", "copland", "r1"],
           "--hosts: all, both, or build hosts of testvm/hosts.json "
           "(chopin cinqcent copland cage czerny), not liszt")
        no(["--hosts", "chopin,cage", "--dist-only", "--dist-hosts", "copland", "r1"],
           "--dist-only takes one --hosts")
        no(["--host", "chopin", "--dist-hosts", "cage", "r1"], "--dist-hosts and --dist-only are the Mac part's")
        self.assertEqual(self.w.log(), [])

    def git_trees(self):
        """Three clean checkouts for the Mac part; restic's build-backotter.sh gives a digest."""
        g = os.path.join(self.w.root, "git")
        for r in ("restic", "rustic_core", "rustic"):
            d = os.path.join(g, r)
            os.makedirs(d)
            with open(os.path.join(d, "README"), "w") as f:
                f.write(r + "\n")
            if r == "restic":
                p = os.path.join(d, "build-backotter.sh")
                with open(p, "w") as f:
                    f.write("#!/bin/sh\necho digest-of-restic\n")
                os.chmod(p, 0o755)
            for cmd in (["init", "-q"], ["add", "-A"],
                        ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "x"]):
                subprocess.run(["git", "-C", d] + cmd, check=True, capture_output=True)
        for h in ("chopin", "cinqcent", "copland", "cage"):
            self.w.put(h, "w/stick/build-round.sh", FAKE_PART, 0o755)
        self.w.pick("chopin")
        return {"BKO_GIT": g, "BKO_REMOTE_DIR": "w", "BKO_CAPS": caps()}

    def pick(self, host):
        self.w.pick(host)

    def test_a_build_then_dist(self):
        env = self.git_trees()
        r = self.br("--hosts", "chopin,cinqcent", "--dist-hosts", "cage", "r2", env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        b = "backotter-work/roundr2/bin"
        # the collector holds the whole round, and so does every host copied to
        for h in ("cage", "cinqcent"):
            self.assertEqual(self.w.files(h, b), self.w.files("chopin", b), h)
            self.assertIn(f"{h}: {b} copied from chopin", r.stdout)
        self.assertLess(r.stdout.index("HOST\tBINARY"), r.stdout.index("cage: " + b))   # after the table
        self.assertIn("EXPECT_RESTIC_COMMIT=", r.stdout)

    def test_a_build_without_dist_hosts_touches_no_other_host(self):
        env = self.git_trees()
        r = self.br("--hosts", "chopin,cinqcent", "r2", env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # the others are asked what they hold under the round's name, once, and that is all
        others = [x for x in self.w.log() if x.startswith("ssh ") and x.split()[1] not in ("chopin", "cinqcent")]
        self.assertEqual(sorted(others), [f"ssh {h} bash -s" for h in ("bigfoot", "cage", "choubox", "copland", "czerny")])
        self.assertTrue(self.w.untouched("czerny"))
        self.assertNotIn("copland", r.stdout)

    # --- the collector (img-speed F20): by load, else the tie order; --collector; legacy ---

    def gathered_to(self, r, host, rnd="r2"):
        """The round was gathered to HOST and copied from it to every other host of --hosts."""
        b = f"backotter-work/round{rnd}/bin"
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(os.path.isfile(os.path.join(self.w.home(host), b, "build-hosts")), host)
        sums = self.w.read(host, f"{b}/SHA256SUMS")
        self.assertTrue(sums)
        return b, sums

    def test_the_collector_is_pick_hosts_choice(self):
        env = self.git_trees()
        self.pick("cinqcent")
        r = self.br("--hosts", "chopin,cinqcent", "--dist-hosts", "cage", "r2", env=env)
        b, sums = self.gathered_to(r, "cinqcent")
        self.assertIn("collector: cinqcent (by load: pick-host)", r.stdout)
        self.assertIn("chopin: what it built is on cinqcent", r.stdout)
        for h in ("chopin", "cage"):
            self.assertEqual(self.w.files(h, b), self.w.files("cinqcent", b), h)
            self.assertIn(f"{h}: {b} copied from cinqcent", r.stdout)
        # one pick-host over the round's hosts, by name
        picks = [x for x in self.w.log() if x.startswith("pick-host ")]
        self.assertEqual(picks, ["pick-host --hosts chopin,cinqcent --field name --timeout 15"])

    def test_a_small_build_host_collects(self):
        env = self.git_trees()
        self.pick("cage")
        self.w.flag("down-chopin")   # Chopin isn't needed for a round
        r = self.br("--hosts", "copland,cage", "r2", env=env)
        b, _ = self.gathered_to(r, "cage")
        self.assertIn("collector: cage (by load: pick-host)", r.stdout)
        self.assertEqual(self.w.files("copland", b), self.w.files("cage", b))

    def test_no_pick_falls_back_to_the_tie_order(self):
        env = self.git_trees()
        for answer in (None, "copland"):   # none, or a host outside --hosts
            with self.subTest(answer=answer):
                self.pick(answer)
                r = self.br("--hosts", "chopin,cinqcent", "r2", env=env)
                self.gathered_to(r, "cinqcent")   # hosts.py tie_key: cinqcent's heat 0 beats chopin's 1
                self.assertIn("collector: cinqcent (the first in the table's tie order: pick-host gave no host "
                              "among them)", r.stdout)

    def test_collector_named(self):
        env = self.git_trees()
        self.pick("cinqcent")
        r = self.br("--hosts", "chopin,cinqcent", "--collector", "chopin", "r2", env=env)
        self.gathered_to(r, "chopin")
        self.assertIn("collector: chopin (--collector)", r.stdout)
        self.assertFalse([x for x in self.w.log() if x.startswith("pick-host ")])
        for args, msg in ((["--hosts", "chopin,cinqcent", "--collector", "cage", "r2"],
                           "--collector cage: not one of the round's --hosts (chopin cinqcent)"),
                          (["--dist-only", "--hosts", "chopin", "--dist-hosts", "cage", "--collector", "chopin", "r2"],
                           "--collector is the build's"),
                          (["--host", "chopin", "--units", "restic", "--collector", "chopin", "r2"],
                           "--collector is the Mac part's"),
                          (["--collector"], "--collector needs a host")):
            r = self.br(*args, env=env)
            self.assertEqual(r.returncode, 2, (args, r.stdout, r.stderr))
            self.assertIn(msg, r.stderr, args)

    def test_legacy_and_one_host_keep_their_collector(self):
        env = self.git_trees()
        self.pick("cinqcent")
        r = self.br("--split", "legacy", "r2", env=env)
        self.gathered_to(r, "chopin")
        self.assertIn("collector: chopin (--split legacy: chopin, else the first given)", r.stdout)
        r = self.br("--hosts", "copland", "--only", "restic", "r3", env=env)
        self.gathered_to(r, "copland", "r3")
        self.assertIn("collector: copland (the one build host)", r.stdout)
        self.assertFalse([x for x in self.w.log() if x.startswith("pick-host ")])

    def test_a_dry_run_with_caps_asks_no_pick_host(self):
        env = self.git_trees()
        self.pick("cinqcent")
        r = self.br("--dry-run", "--hosts", "chopin,cinqcent", "r2", env=env)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("collector: cinqcent (the first in the table's tie order: a dry run with BKO_CAPS asks no "
                      "pick-host)", r.stdout)
        self.assertFalse([x for x in self.w.log() if x.startswith("pick-host ")])

    def test_a_failed_build_is_not_distributed(self):
        env = self.git_trees()
        self.w.put("cinqcent", "w/stick/build-round.sh", "#!/bin/sh\nexit 1\n", 0o755)
        r = self.br("--hosts", "chopin,cinqcent", "--dist-hosts", "cage", "r2", env=env)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("roundr2 not copied to cinqcent cage (the build failed)", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), "backotter-work")))


@unittest.skipUnless(REAL_RSYNC, "no rsync here")
class PromoteBins(unittest.TestCase):
    """testvm/promote-bins.sh: bko-bin, cmp-bin and holt-bin from a build host, checked by a
    manifest of sha256s on the source (its own SHA256SUMS checked first)."""

    def setUp(self):
        self.w = World()
        self.addCleanup(self.w.close)
        w = "backotter-work"
        self.w.put("chopin", f"{w}/bko-bin/linux/restic-bko", "restic linux\n", 0o755)
        self.w.put("chopin", f"{w}/bko-bin/freebsd/rustic-bko", "rustic freebsd\n", 0o755)
        self.w.put("chopin", f"{w}/bko-bin/BUILD-INFO", "assembled on chopin\n")
        self.w.put("chopin", f"{w}/bko-bin/SHA256SUMS", self.w.sums("chopin", f"{w}/bko-bin"))
        self.w.put("chopin", f"{w}/cmp-bin/restic-bko", "cmp restic\n", 0o755)
        self.w.put("chopin", f"{w}/cmp-bin/restic-bko.digest", "d1\n")
        self.w.put("chopin", f"{w}/holt-bin/linux/bko-holt", "holt linux\n", 0o755)
        self.w.put("chopin", f"{w}/holt-bin/linux/COMMIT", "c" * 40 + "\n")
        # (every image carries bko-rescue: a source without a rescue-bin fails that set)
        self.w.put("chopin", f"{w}/rescue-bin/linux/bko-rescue", "rescue linux\n", 0o755)
        self.w.put("chopin", f"{w}/rescue-bin/linux/COMMIT", "c" * 40 + "\n")
        self.w.put("chopin", f"{w}/rescue-bin/SHA256SUMS",   # (as img-refresh-rescue.sh writes it)
                   hashlib.sha256(b"rescue linux\n").hexdigest() + "  linux/bko-rescue\n")
        os.makedirs(os.path.join(self.w.home("chopin"), w, "images"))
        os.makedirs(os.path.join(self.w.home("cage"), w))

    def pb(self, *args, env=None):
        return self.w.run([PROMOTE] + list(args), env=env)

    def test_dry_run_writes_nothing(self):
        r = self.pb("--dry-run", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage bko-bin: would copy 4 of 4 files", r.stdout)
        self.assertIn("cage cmp-bin: would copy 2 of 2 files", r.stdout)
        self.assertIn("cage holt-bin: would copy 2 of 2 files", r.stdout)
        self.assertEqual(os.listdir(os.path.join(self.w.home("cage"), "backotter-work")), [])

    def test_promote_then_up_to_date(self):
        r = self.pb("--sets", "bko-bin,cmp-bin,holt-bin,rescue-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for s in ("bko-bin", "cmp-bin", "holt-bin", "rescue-bin"):
            self.assertEqual(self.w.files("cage", "backotter-work/" + s), self.w.files("chopin", "backotter-work/" + s))
        self.assertIn("cage bko-bin: 4 of 4 files copied from chopin, all 4 checked by sha256", r.stdout)
        self.assertEqual([n for n in os.listdir(os.path.join(self.w.home("cage"), "backotter-work"))
                          if n.startswith(".promote-")], [])
        # the SHA256SUMS (and BUILD-INFO) are the source's: the same on every host
        self.assertEqual(self.w.read("cage", "backotter-work/bko-bin/SHA256SUMS"),
                         self.w.read("chopin", "backotter-work/bko-bin/SHA256SUMS"))
        r = self.pb("cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage bko-bin: up to date (4 files)", r.stdout)
        self.assertNotIn("copied", r.stdout)

    def test_extra_files_stay_unless_delete(self):
        self.pb("--sets", "cmp-bin", "cage")
        self.w.put("cage", "backotter-work/cmp-bin/old-bko", "stale\n")
        r = self.pb("--sets", "cmp-bin", "cage")
        self.assertIn("cage cmp-bin: up to date (2 files; 1 there that chopin hasn't (./old-bko), kept)", r.stdout)
        r = self.pb("--delete", "--sets", "cmp-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIsNone(self.w.read("cage", "backotter-work/cmp-bin/old-bko"))

    def test_a_source_whose_sums_dont_check_goes_nowhere(self):
        self.w.put("chopin", "backotter-work/bko-bin/linux/restic-bko", "changed\n")
        r = self.pb("--sets", "bko-bin,cmp-bin", "cage")
        self.assertEqual(r.returncode, 1)
        self.assertIn("bko-bin: FAILED: a SHA256SUMS in chopin:backotter-work/bko-bin doesn't check", r.stdout)
        self.assertIsNone(self.w.read("cage", "backotter-work/bko-bin/linux/restic-bko"))
        self.assertIsNotNone(self.w.read("cage", "backotter-work/cmp-bin/restic-bko"))   # the others still go

    def test_a_held_image_lock_refuses_that_host(self):
        os.makedirs(os.path.join(self.w.home("cage"), "backotter-work", "images"))
        self.w.flag("lock-held")
        r = self.pb("--sets", "holt-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("images/.lock-linux is held", r.stderr)
        self.assertIsNone(self.w.read("cage", "backotter-work/holt-bin/linux/bko-holt"))
        self.assertEqual([n for n in os.listdir(os.path.join(self.w.home("cage"), "backotter-work"))
                          if n.startswith(".promote-")], [])

    def test_a_round_holding_the_host_refuses_its_images_sets(self):
        # C10, D16: while img-round.sh run holds cage's images/.round.lock, its bko-bin and
        # holt-bin are refused, with the round's name; cmp-bin still goes.
        self.w.put("cage", "backotter-work/images/.round.lock", "r8 (img-round.sh from mac, since now, pid 1)\n")
        self.w.flag("round-held")
        r = self.pb("cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        for s in ("bko-bin", "holt-bin"):
            self.assertIn(f"cage {s}: REFUSED: image round r8 (img-round.sh from mac", r.stdout)
            self.assertIsNone(self.w.read("cage", f"backotter-work/{s}/SHA256SUMS" if s == "bko-bin"
                                          else f"backotter-work/{s}/linux/bko-holt"))
        self.assertIn("cage cmp-bin: 2 of 2 files copied", r.stdout)
        r = self.pb("--dry-run", "--sets", "holt-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage holt-bin: would be REFUSED: image round r8", r.stdout)
        self.w.flag("round-held", False)
        r = self.pb("--sets", "holt-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIsNotNone(self.w.read("cage", "backotter-work/holt-bin/linux/bko-holt"))

    def test_through_the_mac(self):
        self.w.flag("noh2h")
        os.makedirs(os.path.join(self.w.home("copland"), "backotter-work"))
        r = self.pb("--sets", "holt-bin", "cage", "copland")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage holt-bin: chopin can't copy to m@cage.local: through the Mac", r.stdout)
        for h in ("cage", "copland"):
            self.assertEqual(self.w.files(h, "backotter-work/holt-bin"), self.w.files("chopin", "backotter-work/holt-bin"))
        pulls = [x for x in self.w.log() if x.startswith("rsync on=mac ") and "m@chopin.local:" in x]
        self.assertEqual(len(pulls), 1)   # one pull from the source for both hosts

    def test_all_and_refusals(self):
        r = self.pb("--dry-run", "all")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        hosts = sorted({x.split()[1] for x in r.stdout.splitlines() if " bko-bin: " in x})
        self.assertEqual(hosts, ["cage", "choubox", "cinqcent", "copland", "czerny"])   # not bigfoot: an arm64 host
        for args, msg in ((["--from", "choubox", "chopin"], "--from choubox: not an amd64 build host"),
                          (["--from", "bigfoot", "chopin"], "--from bigfoot: not an amd64 build host"),
                          (["chopin"], "chopin is the source"),
                          (["liszt"], "no such enabled host liszt"),
                          (["--sets", "images", "cage"], "--sets: of bko-bin cmp-bin holt-bin"),
                          ([], "Usage: promote-bins.sh")):
            r = self.pb(*args)
            self.assertEqual(r.returncode, 2, (args, r.stdout, r.stderr))
            self.assertIn(msg, r.stderr, args)

    def test_a_small_build_host_is_a_source(self):
        """img-speed F20: any amd64 build host is a source, its sets checked there first."""
        w = "backotter-work"
        for s in ("bko-bin", "cmp-bin", "holt-bin", "rescue-bin"):   # copland holds chopin's sets, as every build host does
            shutil.copytree(os.path.join(self.w.home("chopin"), w, s), os.path.join(self.w.home("copland"), w, s))
        r = self.pb("--from", "copland", "cage", "chopin")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage bko-bin: 4 of 4 files copied from copland, all 4 checked by sha256", r.stdout)
        self.assertIn("chopin bko-bin: up to date (4 files)", r.stdout)
        for s in ("bko-bin", "cmp-bin", "holt-bin"):
            self.assertEqual(self.w.files("cage", f"{w}/{s}"), self.w.files("copland", f"{w}/{s}"))
        # one whose sets don't check goes nowhere, as from a big one
        self.w.put("copland", f"{w}/bko-bin/linux/restic-bko", "changed\n")
        r = self.pb("--from", "copland", "--sets", "bko-bin", "czerny")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("bko-bin: FAILED: a SHA256SUMS in copland:backotter-work/bko-bin doesn't check", r.stdout)
        self.assertFalse(os.path.exists(self.w.home("czerny")))

    def netbsd_restic(self, embeds, commit_go="go1.26.10"):
        """bko-bin/netbsd/restic-bko on chopin, whose (fake) go version FILE says EMBEDS (None:
        no go there, its restic-commit's line is read), and the set's SHA256SUMS again."""
        w = "backotter-work"
        self.w.put("chopin", f"{w}/bko-bin/netbsd/restic-bko", "restic netbsd\n", 0o755)
        self.w.put("chopin", f"{w}/bko-bin/netbsd/restic-commit",
                   f"{'f' * 40} (from src)\nsource digest 1\ngo version {commit_go} linux/amd64, built 2026-11-22\n")
        self.w.put("chopin", f"{w}/bko-bin/SHA256SUMS", self.w.sums("chopin", f"{w}/bko-bin"))
        if embeds:
            self.w.put("chopin", "bin/go", f'#!/bin/sh\n[ "$1" = version ] && echo "$2: {embeds}"\n', 0o755)

    def test_a_fixless_netbsd_restic_goes_nowhere(self):
        """golang/go#80285: a netbsd restic-bko built by a Go without the NetBSD AVX fix
        (go1.25.10) isn't promoted; the other sets still go."""
        self.netbsd_restic("go1.25.10")
        r = self.pb("--sets", "bko-bin,cmp-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("bko-bin: FAILED: chopin:backotter-work/bko-bin/netbsd/restic-bko embeds", r.stdout)
        self.assertIn("go1.25.10, without golang/go#80285's NetBSD AVX fix", r.stdout)
        self.assertIsNone(self.w.read("cage", "backotter-work/bko-bin/netbsd/restic-bko"))
        self.assertIsNotNone(self.w.read("cage", "backotter-work/cmp-bin/restic-bko"))
        r = self.pb("--sets", "bko-bin", "cage", env={"BKO_ALLOW_FIXLESS_GO": "1"})
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("bko-bin: WARNING: chopin:backotter-work/bko-bin/netbsd/restic-bko embeds", r.stdout)
        self.assertEqual(self.w.read("cage", "backotter-work/bko-bin/netbsd/restic-bko"), "restic netbsd\n")

    def test_a_fixed_netbsd_restic_is_promoted(self):
        for embeds, commit_go in (("go1.26.10", "go1.25.10"), (None, "go1.26.8")):
            with self.subTest(embeds=embeds):
                self.netbsd_restic(embeds, commit_go)
                r = self.pb("--sets", "bko-bin", "cage")
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertNotIn("80285", r.stdout)
                self.assertEqual(self.w.read("cage", "backotter-work/bko-bin/netbsd/restic-bko"), "restic netbsd\n")
                p = os.path.join(self.w.home("chopin"), "bin", "go")
                if os.path.exists(p):
                    os.unlink(p)
        # no go there and the restic-commit's is fixless
        self.netbsd_restic(None, "go1.25.10")
        r = self.pb("--sets", "bko-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("embeds go version go1.25.10 linux/amd64, built 2026-11-22, without", r.stdout)


# --- stic.py: round_step -------------------------------------------------------------------------

class SticRoundStep(unittest.TestCase):
    """A pending round is built on the table's build hosts whatever --hosts names (the four
    together have the capabilities every unit needs), its units dealt over them, then its bin
    copied to the --hosts hosts that build nothing; a built round is left as it is (run.py
    refuses one that a --hosts host lacks)."""

    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="t2-dist-stic-")
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.ctx = test_stic.RunCtx(self.tmp)
        self.copy = self.ctx.options["run"]["copy"]["path"]

    def step(self, hosts, st, copies=None, rc=0):
        self.ctx.hosts = list(hosts)
        self.ctx.options["run"]["hosts"] = list(hosts)
        plan = test_stic.Plan([test_stic.PC("stic:debian12", "due", "changed:bin", key="1" * 64)])
        plan.set = st
        after = test_stic.Plan([test_stic.PC("stic:debian12", "due", "changed:bin", key="2" * 64)])
        after.set = dict(st, pending=None, missing_on=[])
        env = test_stic.FakeEnv({})
        self.built, self.copied, self.probed = [], [], []
        env.run = lambda argv, env=None, timeout=None: (self.built.append((argv, env)),
                                                        type("R", (), {"returncode": rc})())[1]
        env.refresh_facts = lambda ctx, sets: (self.probed.append((list(ctx.hosts), sets)), {})[1]
        env.replan = lambda word, ctx: after
        if copies is not False:
            env.make_copy = lambda checkout, hs: (self.copied.append(list(hs)),
                                                  {h: (copies or {}).get(h, self.copy) for h in hs})[1]
        r = stic.SticRun(self.ctx, plan, env)
        r.setup()
        r.round_step()
        return r, env

    PENDING = {"name": "roundt2r-x", "round": "t2r-x", "dir": "~/backotter-work/roundt2r-x/bin", "pending": "restic=x"}

    def argv(self):
        return [a for a in self.built[0][0][2:]]

    def test_the_tables_build_hosts_are_named(self):
        """A run on two of them: the units are still dealt over every build host of the table
        (only together can they take every unit), and those outside --hosts build from the
        run's copy."""
        self.step(["chopin", "cinqcent"], dict(self.PENDING))
        self.assertEqual(self.argv(), ["--hosts", "chopin,cinqcent,copland,cage,czerny", "t2r-x"])
        self.assertEqual(self.copied, [["copland", "cage", "czerny"]])
        e = self.built[0][1]
        self.assertEqual((e["BKO_PROFILE"], e["BKO_GUEST_PROFILE"], e["BKO_REMOTE_DIR"]),
                         ("release", "release", self.copy))
        self.assertEqual(self.probed, [(["chopin", "cinqcent"], ["roundt2r-x"])])

    def test_every_build_host_of_the_run_builds_and_none_is_copied_to(self):
        """The build role is on five amd64 hosts (copland and cage since 2026-11-14, czerny
        since 2026-11-19): a run on all of them deals the units over all of them, and there is
        nothing left to copy."""
        self.step(["chopin", "cinqcent", "copland", "cage", "czerny"], dict(self.PENDING))
        self.assertEqual(self.argv(), ["--hosts", "chopin,cinqcent,copland,cage,czerny", "t2r-x"])
        self.assertEqual(self.copied, [])
        self.assertEqual(self.probed[0][0],
                         ["chopin", "cinqcent", "copland", "cage", "czerny"])   # facts of every --hosts host

    def test_hosts_without_build_hosts_still_build_there(self):
        """A run whose --hosts has no build host at all (a table where cage hasn't the role):
        every build host of the table builds it, from a copy made there first, and its bin is
        then copied to --hosts."""
        with no_build_role("cage", "copland", "czerny"):
            _, env = self.step(["cage"], dict(self.PENDING))
            self.assertEqual(self.copied, [["chopin", "cinqcent"]])   # the copy on both build hosts first
            self.assertEqual(self.argv(), ["--hosts", "chopin,cinqcent", "--dist-hosts", "cage", "t2r-x"])
            self.assertTrue(any("building round t2r-x on chopin and cinqcent" in m and "then its bin to cage" in m
                                for m in env.logs), env.logs)

    def test_one_build_host_in_the_table(self):
        """A table where only chopin has the role: it is dealt the whole round, and the
        --hosts host that builds nothing is copied to."""
        with no_build_role("cage", "copland", "cinqcent", "czerny"):
            self.step(["chopin", "copland"], dict(self.PENDING))
            self.assertEqual(self.copied, [])   # chopin is in --hosts: it builds the whole round
            self.assertEqual(self.argv(), ["--hosts", "chopin", "--dist-hosts", "copland", "t2r-x"])

    def test_a_copy_elsewhere_refuses(self):
        """A builder outside --hosts builds from a private copy there, at the same path as the
        --hosts hosts' (build-round.sh takes one BKO_REMOTE_DIR)."""
        with no_build_role("copland"):
            with self.assertRaisesRegex(stic.SticError, "the copy on chopin is at /elsewhere, not "):
                self.step(["copland"], dict(self.PENDING), copies={"chopin": "/elsewhere"})
            self.assertEqual(self.built, [])
            with self.assertRaisesRegex(stic.SticError, "no private copy on chopin, cinqcent, cage, czerny"):
                self.step(["copland"], dict(self.PENDING), copies=False)

    def test_a_failed_build_refuses(self):
        with self.assertRaisesRegex(stic.SticError, r"build-round.sh t2r-x failed \(exit 1\)"):
            self.step(["chopin", "cinqcent", "cage"], dict(self.PENDING), rc=1)

    def test_a_built_round_is_left_as_it_is(self):
        """round_step builds a pending round only: a built one that a --hosts host lacks is
        run.py's refusal (below), copied by hand with build-round.sh --dist-only."""
        for hosts, miss in ((["chopin", "cinqcent", "copland", "cage"], ["cage"]),
                            (["chopin", "copland"], ["chopin", "copland"]),
                            (["chopin", "cinqcent"], ["cinqcent"]),
                            (["chopin", "cinqcent"], [])):
            st = {"name": "roundrel6", "round": "rel6", "dir": "~/backotter-work/roundrel6/bin",
                  "pending": None, "missing_on": miss}
            self.step(hosts, st)
            self.assertEqual((self.built, self.copied, self.probed), ([], [], []), (hosts, miss))

    def test_run_refuses_a_round_missing_on_a_small_host(self):
        """run.py refuses a plan whose ROUND some --hosts host lacks, before any runner: no
        run id, no host work (copy it there with build-round.sh --dist-only first)."""
        import types
        from t2lib import run
        mac = os.path.join(self.tmp, "mac")
        good = {"preflight": {"ram": {"mounted": True}, "kvm": True, "scratch_free_gb": 500}}
        self.ctx.hosts = ["chopin", "cage"]
        self.ctx.facts = {h: dict(good) for h in self.ctx.hosts}
        self.assertEqual(run.preflight(self.ctx.facts, self.ctx.hosts), [])   # (this test is about the ROUND)
        plan = test_stic.Plan([test_stic.PC("stic:debian12", "due", "changed:bin", key="1" * 64)])
        plan.set = {"name": "roundrel6", "round": "rel6", "dir": "~/backotter-work/roundrel6/bin",
                    "pending": None, "missing_on": ["cage"]}
        word = types.SimpleNamespace(family="stic", word="SticTest2", form="bare", round="rel6")
        shared = types.SimpleNamespace(plan=plan, stamp=None, suffix=None)
        out = []
        code = run.lifecycle(word, self.ctx, mac_root=mac, out=out.append, shared=shared)
        self.assertEqual(code, run.EXIT_REFUSED, out)
        self.assertTrue(any("isn't on cage: a ROUND must be on every host in use" in m for m in out), out)
        # (what to run: a copy of chopin's; the round built again on cage would be the forks' HEADs')
        self.assertTrue(any("stick/build-round.sh --dist-only --hosts chopin --dist-hosts cage rel6 " in m for m in out), out)
        self.assertFalse(os.path.isdir(os.path.join(mac, "runs")) and os.listdir(os.path.join(mac, "runs")), out)


# --- holt.py: ensure_holt ------------------------------------------------------------------------

class Remote4(test_holt.FakeRemote):
    """FakeRemote with every other known amd64 host too (copland, cage, czerny and choubox)."""

    def __init__(self, outcomes):
        super().__init__(outcomes)
        for h in ("copland", "cage", "czerny", "choubox"):
            self.files[h], self.ledger[h] = {}, []


class HoltBuildHosts(unittest.TestCase):
    """bko-holt builds go to the table's build hosts only (role build: big or small since
    img-speed.md F8, 2026-11-27); the builds go to every --hosts host, and (holt_ship known) to
    every known host."""
    PC = test_holt.U53HoltRun.PC
    go = test_holt.U53HoltRun.go

    def setUp(self):
        """The fake remote expects MAXJOBS 3 on every host: a copy of the table without the
        small class's limits (holt_jobs 1 there since 2026-11-13)."""
        from unittest import mock
        with open(H.path()) as f:
            t = json.load(f)
        t["class_limits"] = {"big": {}, "small": {}}
        d = tempfile.mkdtemp(prefix="t2-rd-")
        self.addCleanup(shutil.rmtree, d, True)
        p = os.path.join(d, "hosts.json")
        with open(p, "w") as f:
            json.dump(t, f)
        patcher = mock.patch.dict(os.environ, {H.ENV: p})
        patcher.start()
        self.addCleanup(patcher.stop)
        test_holt.U53HoltRun.setUp(self)
    gate = test_holt.U53HoltRun.gate
    HB = "/bkoscratch/t2test/holt-bin/" + "c" * 64

    def hosts(self, hs, copies=None):
        self.rs.hosts = list(hs)
        self.rs.copy = {h: {"id": "6fff54b", "path": "/home/m/backotter-work/t2/copy/6fff54b", "commit": "6fff54b"}
                        for h in (copies or hs)}
        for pc in self.cells:
            pc.keys = {h: "1" * 64 for h in hs}

    def builds(self, r):
        import re
        return [(h, re.search(r"--reserved \S+ (\S+)", c[0]).group(1))
                for h, op, *c in r.calls if op == "start" and "build-holt.sh --reserved" in c[0]]

    def test_a_small_build_host_in_hosts_builds_too(self):
        """F8: a small host with the build role builds as a big one does, in --hosts' order
        (linux on the first), and the other host gets its binaries."""
        self.hosts(["copland", "chopin"])
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(self.builds(r), [("copland", "linux"), ("chopin", "freebsd"), ("copland", "openbsd")])
        for p in ("bko-holt", "freebsd/bko-holt", "openbsd/bko-holt"):
            self.assertEqual(r.files["copland"][f"{self.HB}/{p}"], r.files["chopin"][f"{self.HB}/{p}"])
        self.assertEqual(r.files["copland"][self.HB + "/SHA256SUMS"], r.files["chopin"][self.HB + "/SHA256SUMS"])

    def test_an_all_small_set_builds(self):
        """F8's proof, in a fake world: --hosts copland,cage,czerny (all small) builds every
        platform there, one deep, and every host holds every build; each build's two scratch
        places (the RAM disk's, the SSD's: build-holt.sh picks) are recorded for the sweep."""
        self.hosts(["copland", "cage", "czerny"])
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(self.builds(r), [("copland", "linux"), ("cage", "freebsd"), ("czerny", "openbsd")])
        for h in ("copland", "cage", "czerny"):
            self.assertEqual(r.files[h][self.HB + "/SHA256SUMS"], r.files["copland"][self.HB + "/SHA256SUMS"], h)
            for p in ("bko-holt", "freebsd/bko-holt", "openbsd/bko-holt"):
                self.assertEqual(r.files[h][f"{self.HB}/{p}"], r.files["copland"][f"{self.HB}/{p}"], h)
        made = {(h, p) for h, p, _ in self.rs.made}
        for h, plat in self.builds(r):
            for root in ("/mnt/bko-ram", "/bkoscratch"):
                self.assertIn((h, f"{root}/t2b-{self.rs.run}-{plat}"), made)

    def test_the_builds_stay_on_the_build_hosts_and_reach_the_others(self):
        """The build hosts build, as ever; the binaries reach every other default host,
        the small ones among them since they joined the defaults (2026-11-14)."""
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(self.builds(r), [("chopin", "linux"), ("cinqcent", "freebsd"), ("chopin", "openbsd")])
        for h in ("copland", "cage"):
            self.assertEqual(r.files[h][self.HB + "/SHA256SUMS"], r.files["chopin"][self.HB + "/SHA256SUMS"], h)
            for plat in ("bko-holt", "freebsd/bko-holt", "openbsd/bko-holt"):
                self.assertEqual(r.files[h][f"{self.HB}/{plat}"], r.files["chopin"][f"{self.HB}/{plat}"], h)

    def test_holt_ship_known_ships_to_every_known_host(self):
        self.ctx.options["holt_ship"] = "known"
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        for h in ("copland", "cage", "czerny", "choubox"):   # known, not default: holt_ship known reaches them too
            self.assertEqual(r.files[h][self.HB + "/SHA256SUMS"], r.files["chopin"][self.HB + "/SHA256SUMS"], h)
            self.assertIn(self.HB + "/openbsd/bko-holt", r.files[h])
        self.assertEqual({h for h, _ in self.builds(r)}, {"chopin", "cinqcent"})

    def test_no_build_host_refuses_the_build(self):
        self.hosts(["choubox"])   # (no build role: cache only)
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 1, res)
        self.assertEqual(self.builds(r), [])
        self.assertTrue(any("no build host (role build in testvm/hosts.json) in --hosts choubox" in s
                            for s in res["stops"]), res["stops"])

    def test_a_build_host_holding_the_copy_builds_for_the_others(self):
        self.cells[:] = [pc for pc in self.cells if pc.cell in ("holt:debian13", "holt:freebsd15", "holt:mint22")]
        self.hosts(["choubox"], copies=["choubox", "cinqcent"])
        r = Remote4({})
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual({h for h, _ in self.builds(r)}, {"cinqcent"})
        self.assertEqual(r.files["choubox"][self.HB + "/SHA256SUMS"], r.files["cinqcent"][self.HB + "/SHA256SUMS"])

    def test_a_platform_a_host_has_needs_no_build_host(self):
        import hashlib as hl
        old = "bko-holt linux, an earlier run's"
        info = {"platform": "linux", "sha256": hl.sha256(old.encode()).hexdigest(), "host": "chopin"}
        r = Remote4({})
        r.files["chopin"][self.HB + "/bko-holt"] = old
        r.files["chopin"][self.HB + "/build-linux.json"] = json.dumps(info, sort_keys=True) + "\n"
        self.hosts(["cage"])
        self.cells[:] = [pc for pc in self.cells if pc.cell in ("holt:debian13", "holt:mint22")]
        for pc in self.cells:
            pc.keys = {"cage": "1" * 64}
        res = self.go({}, r)
        self.assertEqual(res["exit"], 0, res)
        self.assertEqual(self.builds(r), [])
        self.assertEqual(r.files["cage"][self.HB + "/bko-holt"], old)


if __name__ == "__main__":
    unittest.main()
