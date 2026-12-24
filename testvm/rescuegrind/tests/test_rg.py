"""rg (testvm/rescuegrind/rg, RescueGrind1's grind world): its guards, the real images' proof,
the builder lock it never takes, the build's plan and dry run, world init, seed and the
isolated t2 world's ledger seed.  Everything runs in a temporary directory: RG_REAL_WORK,
RG_WORK_ROOT, RG_SCRATCH, RG_RAM, RG_REAL_HOST_ROOT and RG_CMP_RUN name fakes there, and the
tree is a fake one (its img-one.sh writes a set and exits)."""
import fcntl
import hashlib
import importlib.machinery
import importlib.util
import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "..", "rg")
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
sys.dont_write_bytecode = True
_loader = importlib.machinery.SourceFileLoader("rg_under_test", TOOL)
_spec = importlib.util.spec_from_loader("rg_under_test", _loader)
rg = importlib.util.module_from_spec(_spec)
_loader.exec_module(rg)

LINUX = sys.platform.startswith("linux") and os.path.exists("/proc/locks")

FAKE_IMG_ONE = r'''#!/usr/bin/env bash
# A stand-in for stick/img-one.sh: writes a set into BKO_IMG_DIR/P, records its environment.
MODES_linux="bios uefi uefi-secureboot cdrom uefi-2stick bios-2stick uefi-toram uefi-toram-repo"
MODES_other="bios uefi"
P=${!#}
D=$BKO_IMG_DIR/$P
mkdir -p "$D/test" || exit 1
env | sort >"$D/env.txt"
echo "$*" >"$D/args.txt"
echo "release $P" >"$D/backotter-live-$P-x-amd64.img"
echo "test $P" >"$D/test/backotter-live-$P-x-amd64.img"
(cd "$D" && sha256sum backotter-live-$P-x-amd64.img >SHA256SUMS)
(cd "$D/test" && sha256sum backotter-live-$P-x-amd64.img >SHA256SUMS)
[[ -z ${RG_TEST_TOUCH_REAL:-} ]] || echo spoiled >>"$RG_TEST_TOUCH_REAL"
echo 0 >"$D/done.exit"
'''

FAKE_CMP_RUN = '#!/bin/sh\n# cmp-run.sh --reserve D M CMD...: records the reservation, runs CMD\n' \
               'echo "$2 $3 WEAR_TAG=$WEAR_TAG" >"$RG_TEST_RESERVE"\nshift 3\nexec "$@"\n'

FAKE_REFRESH_HOLT = r'''#!/usr/bin/env bash
# A stand-in for stick/img-refresh-holt.sh COMMIT CODE P...: copies HR/holt-bin/CODE to BKO_WORK/holt-bin.
C=$1 CODE=$2; shift 2
for p; do
  r=$p/bko-holt; [[ $p == linux ]] && r=bko-holt
  mkdir -p "$BKO_WORK/holt-bin/$p" && cp "$T2_HOST_ROOT/holt-bin/$CODE/$r" "$BKO_WORK/holt-bin/$p/bko-holt" &&
    echo "$C" >"$BKO_WORK/holt-bin/$p/COMMIT" || exit 1
done
(cd "$BKO_WORK/holt-bin" && sha256sum */bko-holt >SHA256SUMS)
echo "BKO_IMG_DIR=$BKO_IMG_DIR" >"$BKO_WORK/holt-bin/env.txt"
'''


# Each platform's peak-kib and test image's bytes on the six farm hosts, 2026-12-23.
FARM = {"linux": (9970716, 1284833280), "freebsd": (758572, 1213616640), "netbsd": (2295592, 854589440),
        "openbsd": (3401492, 1067450368), "dragonfly": (1580624, 1614413824), "illumos": (4478800, 523256320),
        "haiku": (2955784, 1190133760)}


def write(p, text, mode=None):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)
    if mode:
        os.chmod(p, mode)


def farm_sets(images, peaks=True):
    """What a build's size is read from, in IMAGES, with FARM's figures (sparse images)."""
    for p, (kib, size) in FARM.items():
        img = os.path.join(images, p, "test", "x.img")
        write(img, "")
        os.truncate(img, size)
        if peaks:
            write(os.path.join(images, p, "peak-kib"), f"{kib}\n")


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


class Base(unittest.TestCase):
    def setUp(self):
        self.t = tempfile.mkdtemp(prefix="rg-test-")
        self.home = os.path.join(self.t, "home")
        self.real = os.path.join(self.home, "backotter-work")   # the hosts' layout: rg-L beside the real dirs
        for d in ("images/linux/test", "images/haiku/test", "bko-bin", "vms/haiku6", "vms/netbsd11",
                  "vms/freebsd15-builder", "img-media", "holt-bin"):
            os.makedirs(os.path.join(self.real, d))
        for g, q in (("haiku6", "haiku6"), ("netbsd11", "netbsd11"), ("freebsd15-builder", "freebsd15")):
            write(os.path.join(self.real, "vms", g, q + ".qcow2"), "disk")
        os.symlink(os.path.join(self.t, "imgbuild-server"), os.path.join(self.real, "server"))
        os.makedirs(os.path.join(self.t, "imgbuild-server"))
        self.make_real_set("linux")
        self.make_real_set("haiku")
        self.scratch = os.path.join(self.t, "bkoscratch")
        self.ram = os.path.join(self.t, "ram")
        os.makedirs(self.ram)
        self.hr = os.path.join(self.scratch, "test2")
        self.tree = os.path.join(self.t, "tree")
        write(os.path.join(self.tree, "stick", "img-one.sh"), FAKE_IMG_ONE, 0o755)
        write(os.path.join(self.tree, "stick", "img-refresh-holt.sh"), FAKE_REFRESH_HOLT, 0o755)
        for p in ("haiku", "netbsd", "freebsd", "illumos", "openbsd", "dragonfly"):
            shutil.copy(os.path.join(REPO, "stick", p, "platform.conf"), self.mk(self.tree, "stick", p))
        self.cmp = os.path.join(self.t, "cmp-run.sh")
        write(self.cmp, FAKE_CMP_RUN, 0o755)
        self.env = {"RG_REAL_WORK": self.real, "RG_WORK_ROOT": self.real, "RG_SCRATCH": self.scratch,
                    "RG_RAM": self.ram, "RG_REAL_HOST_ROOT": self.hr, "RG_CMP_RUN": self.cmp, "HOME": self.home}

    def tearDown(self):
        shutil.rmtree(self.t, ignore_errors=True)

    def mk(self, *parts):
        p = os.path.join(*parts)
        os.makedirs(p, exist_ok=True)
        return p

    def make_real_set(self, p):
        d = os.path.join(self.real, "images", p)
        write(os.path.join(d, f"backotter-live-{p}-real-amd64.img"), f"real release {p}")
        write(os.path.join(d, "test", f"backotter-live-{p}-real-amd64.img"), f"real test {p}")
        write(os.path.join(d, "SHA256SUMS"), f"{sha(f'real release {p}')}  backotter-live-{p}-real-amd64.img\n")
        write(os.path.join(d, "test", "SHA256SUMS"), f"{sha(f'real test {p}')}  backotter-live-{p}-real-amd64.img\n")
        write(os.path.join(d, "done.exit"), "0\n")
        write(os.path.join(d, "provenance.json"), "{}\n")
        write(os.path.join(self.real, "images", f".lock-{p}"), "")

    def world(self, label="t"):
        return rg.World(label, env=self.env, tree=self.tree)

    def cli(self, *args, extra=None):
        env = dict(os.environ, **self.env, **(extra or {}), PYTHONDONTWRITEBYTECODE="1")
        for k in rg.SCRUB:
            env.pop(k, None)
        env.pop("FARM_CLAIM_OWNER", None)
        p = subprocess.run([sys.executable, TOOL] + list(args), env=env, capture_output=True, text=True, timeout=120)
        return p.returncode, p.stdout, p.stderr

    def init(self, label="t"):
        rc, out, err = self.cli("world", "init", "--label", label, "--tree", self.tree)
        self.assertEqual(rc, 0, out + err)
        return self.world(label)


class Guard(Base):
    def test_fresh_world_passes_and_init_makes_it(self):
        w = self.world()
        rg.guard_world(w)   # (nothing there yet: by path)
        w = self.init()
        rg.guard_world(w)
        self.assertTrue(os.path.isdir(w.images) and not os.path.islink(w.images))
        for n, (ok, why) in rg.check_links(w).items():
            self.assertTrue(ok, f"{n}: {why}")
            self.assertEqual(os.path.realpath(os.path.join(w.root, n)), os.path.realpath(os.path.join(self.real, n)))
        self.assertTrue(os.path.isdir(w.t2_host_root))
        self.assertEqual(self.init().root, w.root)   # (again: nothing to do, no refusal)

    def test_images_link_to_real_refused(self):
        w = self.world()
        os.makedirs(w.root)
        os.symlink(os.path.join(self.real, "images"), w.images)
        with self.assertRaisesRegex(rg.Refused, "symlink"):
            rg.guard_world(w)
        rc, out, err = self.cli("build", "linux", "--label", "t", "--tree", self.tree, "--dry-run")
        self.assertEqual(rc, 2, out + err)
        self.assertIn("symlink", err)

    def test_platform_dir_link_to_real_refused(self):
        w = self.init()
        os.symlink(os.path.join(self.real, "images", "haiku"), os.path.join(w.images, "haiku"))
        with self.assertRaisesRegex(rg.Refused, "symlink"):
            rg.guard_world(w)

    def test_root_through_a_symlinked_ancestor_refused(self):
        # RG_WORK_ROOT reached through a link into the real images dir: the grind images
        # would be inside the real one, which only the resolved path shows.
        alias = os.path.join(self.t, "alias")
        os.symlink(os.path.join(self.real, "images"), alias)
        w = rg.World("t", env=dict(self.env, RG_WORK_ROOT=alias), tree=self.tree)
        with self.assertRaisesRegex(rg.Refused, "real images"):
            rg.guard_world(w)

    def test_root_is_real_work_refused(self):
        os.symlink(self.real, os.path.join(self.real, "rg-t"))
        with self.assertRaises(rg.Refused):
            rg.guard_world(self.world())

    def test_same_place_by_inode_and_path(self):
        a = self.mk(self.t, "x", "images")
        self.assertIsNone(rg.same_place(a, os.path.join(self.real, "images")))
        self.assertIn("same path", rg.same_place(os.path.join(self.real, "images", "linux"),
                                                 os.path.join(self.real, "images")))
        self.assertIsNotNone(rg.same_place(os.path.join(self.real), os.path.join(self.real, "images")))
        ln = os.path.join(self.t, "ln")
        os.symlink(os.path.join(self.real, "images"), ln)
        self.assertIn("resolves", rg.same_place(ln, os.path.join(self.real, "images")))

    def test_holt_bin_real_refused(self):
        w = self.world()
        os.makedirs(w.root)
        os.symlink(os.path.join(self.real, "holt-bin"), w.holt_bin)
        with self.assertRaises(rg.Refused):
            rg.guard_world(w)

    def test_init_never_replaces_a_dir_where_a_link_goes(self):
        w = self.world()
        os.makedirs(os.path.join(w.root, "vms"))
        rc, out, err = self.cli("world", "init", "--label", "t", "--tree", self.tree)
        self.assertEqual(rc, 2, out + err)
        self.assertIn("replaces nothing", err)

    def test_init_dry_run_writes_nothing(self):
        rc, out, err = self.cli("world", "init", "--label", "t", "--tree", self.tree, "--dry-run")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("would link", out)
        self.assertFalse(os.path.exists(self.world().root))
        self.assertFalse(os.path.exists(self.scratch))

    def test_bad_label(self):
        rc, _, err = self.cli("status", "--label", "../x")
        self.assertEqual(rc, 2)
        self.assertIn("label", err)


class RealState(Base):
    def test_unchanged_then_each_kind_of_change(self):
        im = os.path.join(self.real, "images")
        a = rg.real_state(im, hash_plats=("linux",))
        self.assertEqual(rg.diff_state(a, rg.real_state(im, hash_plats=("linux",))), [])
        self.assertIn("sha256", a["entries"]["linux/backotter-live-linux-real-amd64.img"])
        self.assertIn("sha256", a["entries"]["linux/test/backotter-live-linux-real-amd64.img"])
        self.assertNotIn("sha256", a["entries"]["haiku/backotter-live-haiku-real-amd64.img"])
        self.assertIn(".lock-linux", a["entries"])
        # same size, mtime put back: only the sha256 sees it
        f = os.path.join(im, "linux", "test", "backotter-live-linux-real-amd64.img")
        st = os.stat(f)
        with open(f, "r+") as fh:
            fh.write("X")
        os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns))
        d = rg.diff_state(a, rg.real_state(im, hash_plats=("linux",)))
        self.assertEqual(d, ["linux/test/backotter-live-linux-real-amd64.img: sha256 changed"])
        # a lock touched, a set moved aside
        b = rg.real_state(im)
        os.utime(os.path.join(im, ".lock-haiku"), ns=(1, 1))
        os.mkdir(os.path.join(im, "haiku", "prev-20261210-000000"))
        d = rg.diff_state(b, rg.real_state(im))
        self.assertIn(".lock-haiku: mtime_ns changed", d)
        self.assertIn("haiku/prev-20261210-000000: new", d)

    def test_cli_json(self):
        rc, out, err = self.cli("real-state", "--hash", "linux", "--json")
        self.assertEqual(rc, 0, err)
        self.assertIn("linux/SHA256SUMS", json.loads(out)["entries"])
        self.assertEqual(self.cli("real-state", "--hash", "beos")[0], 2)


class Holder:
    """A child process holding an flock on PATH (as img-one.sh or vm-update would)."""

    def __init__(self, path):
        self.p = subprocess.Popen([sys.executable, "-c", "import fcntl,os,sys,time\n"
                                   "fd=os.open(sys.argv[1],os.O_RDWR|os.O_CREAT)\nfcntl.flock(fd,fcntl.LOCK_EX)\n"
                                   "print('held',flush=True)\ntime.sleep(60)", path], stdout=subprocess.PIPE, text=True)
        assert self.p.stdout.readline().strip() == "held"

    def stop(self):
        if self.p.poll() is None:
            self.p.kill()
            self.p.wait()
        self.p.stdout.close()


@unittest.skipUnless(LINUX, "/proc/locks: Linux only (rg's builds run on the Linux hosts)")
class Locks(Base):
    def test_holders_read_only_and_never_stolen(self):
        f = os.path.join(self.t, "lock")
        write(f, "")
        self.assertEqual(rg.lock_holders(f), [])
        h = Holder(f)
        try:
            self.assertEqual(rg.lock_holders(f), [h.p.pid])
            # (and the holder still holds it: nobody else can take it now)
            fd = os.open(f, os.O_RDONLY)
            try:
                with self.assertRaises(OSError):
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            finally:
                os.close(fd)
        finally:
            h.stop()
        self.assertEqual(rg.lock_holders(f), [])
        self.assertEqual(rg.lock_holders(os.path.join(self.t, "absent")), [])

    def test_builder_lock_waits_then_proceeds(self):
        w = self.init()
        lk = os.path.join(self.real, "vms", "haiku6", ".vm-update.lock")
        write(lk, "")
        self.assertIsNone(rg.builder_busy(w, "haiku", w.stick))
        h = Holder(lk)
        try:
            self.assertIn("builder lock", rg.builder_busy(w, "haiku", w.stick))
            with self.assertRaisesRegex(rg.Busy, "still so after 0 s"):
                rg.wait_builder(w, "haiku", w.stick, 0, out=lambda *a: None)
            t = [0.0]
            said = []

            def sleep(s):
                t[0] += s
                if t[0] >= 60:
                    h.stop()
            self.assertIsNone(rg.wait_builder(w, "haiku", w.stick, 600, poll_s=30, clock=lambda: t[0], sleep=sleep,
                                              out=said.append))
            self.assertEqual(len(said), 1)
        finally:
            h.stop()
        self.assertTrue(os.path.exists(lk))   # (never removed)

    def test_grind_lock_busy(self):
        w = self.init()
        lk = os.path.join(w.images, ".lock-linux")
        write(lk, "")
        h = Holder(lk)
        try:
            self.assertIn("grind build of linux", rg.builder_busy(w, "linux", w.stick))
        finally:
            h.stop()

    def test_port_listening(self):
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        s.listen(1)
        try:
            self.assertTrue(rg.port_listening(s.getsockname()[1]))
        finally:
            s.close()


class Plan(Base):
    def test_env_is_the_grind_world_only(self):
        w = self.init()
        base = dict(os.environ, BKO_IMG_DIR=os.path.join(self.real, "images"), BKO_HOLT_BIN="/x", ISO="/y",
                    BUILD_VM_PORT="2440", T2_HOST_ROOT="/bkoscratch/test2")
        p = rg.build_plan(w, "haiku", "t-1", base_env=base)
        for k in ("BKO_IMG_DIR", "BKO_HOLT_BIN", "ISO", "BUILD_VM_PORT", "T2_HOST_ROOT"):
            self.assertNotIn(k, p["env"])
        i = p["inner_env"]
        self.assertEqual(i["BKO_IMG_DIR"], w.images)
        self.assertEqual(i["BKO_WORK"], w.root)
        self.assertEqual(i["BKO_HOLT_BIN"], w.holt_bin)
        self.assertEqual(i["BKO_RESCUE_BIN"], w.rescue_bin)
        self.assertEqual(i["BKO_BIN"], os.path.join(w.root, "bko-bin"))
        self.assertEqual(i["S"], os.path.join(self.tree, "stick"))
        self.assertEqual(i["T2_HOST_ROOT"], w.t2_host_root)
        self.assertEqual(i["BUILD_VM_PORT"], "2475")
        self.assertEqual(p["env"]["WEAR_TAG"], "rg1:t-1:haiku")
        self.assertEqual(p["argv"][:4], [self.cmp, "--reserve", "6.0", "10"])
        self.assertEqual(p["argv"][-2:], [os.path.join(self.tree, "stick", "img-one.sh"), "haiku"])
        self.assertTrue(i["TMPDIR"].startswith(self.ram + "/rg1-t-1-haiku"))

    def test_ports_and_sizes(self):
        w = self.init()
        self.assertEqual(rg.build_plan(w, "netbsd", "r")["inner_env"]["BKO_NETBSD_PORT"], "2471")
        f = rg.build_plan(w, "freebsd", "r")["inner_env"]
        self.assertFalse(any(k in f for k in ("BUILD_VM_PORT", "BKO_NETBSD_PORT")))
        # linux: no peak, the real test image's size and its two 2-stick modes at width 2
        lin = rg.build_plan(w, "linux", "r")
        self.assertEqual(lin["ram_gib"], 1.0)
        write(os.path.join(self.real, "images", "linux", "peak-kib"), str(4 * 1048576))
        self.assertEqual(rg.build_plan(w, "linux", "r")["ram_gib"], 4.7)
        self.assertEqual(rg.build_plan(w, "linux", "r", mem=7)["width"], 1)

    def test_sizes_are_img_lanes_own(self):
        """With the real stick/, a build reserves what img-lanes.sh's size() says of the same set.  (Till
        2026-12-23 rg lacked its 5.5 GiB for uefi-restore-ram-otherdisk: linux 5.0 with no set, not 10.5.)"""
        stick, images = os.path.join(REPO, "stick"), os.path.join(self.t, "farm", "images")
        parts = ["/^MEM=/p", "/^WIDTH=/p"] + [f"/^{f}() {{/,/^}}/p" for f in ("twostick", "modetmp", "size")]
        fns = subprocess.run(["sed", "-n", ";".join(parts), os.path.join(stick, "img-lanes.sh")],
                             capture_output=True, text=True, check=True).stdout
        # Its stat -Lc %s is GNU's: a stand-in, wherever the test runs.
        write(os.path.join(self.t, "path", "stat"), '#!/bin/sh\nfor a; do f=$a; done\nwc -c <"$f" | tr -d " "\n', 0o755)
        env = dict(os.environ, HERE=stick, I=images, PATH=os.path.join(self.t, "path") + os.pathsep + os.environ["PATH"])
        w = rg.World("t", env=dict(self.env, RG_REAL_WORK=os.path.join(self.t, "farm")), tree=REPO)

        def sizes():
            r = subprocess.run(["bash", "-c", f'set -uo pipefail\n{fns}\nfor p; do size "$p"; done', "-", *rg.PLATS],
                               env=env, capture_output=True, text=True)
            out = {p: f"{rg.build_plan(w, p, 'r')['ram_gib']:.1f}" for p in rg.PLATS}
            self.assertEqual(dict(zip(rg.PLATS, r.stdout.split())), out, r.stderr)
            return out

        self.assertEqual(sizes(), dict.fromkeys(rg.PLATS, "6.0") | {"linux": "10.5"})   # no set yet
        farm_sets(images, peaks=False)
        self.assertEqual(sizes(), dict.fromkeys(rg.PLATS, "6.0") | {"linux": "9.6"})    # an image, no peak
        farm_sets(images)
        self.assertEqual(sizes(), {"linux": "10.8", "freebsd": "1.7", "netbsd": "2.7", "openbsd": "3.9",
                                   "dragonfly": "2.1", "illumos": "5.0", "haiku": "3.4"})

    def test_refresh_parent(self):
        w = self.init()
        with self.assertRaisesRegex(rg.Refused, "no grind set"):
            rg.build_plan(w, "linux", "r", refresh=True)
        with self.assertRaisesRegex(rg.Refused, "goes with --refresh"):
            rg.build_plan(w, "linux", "r", parent="a" * 64)
        write(os.path.join(w.images, "linux", "test", "SHA256SUMS"), "b" * 64 + "  x.img\n")
        p = rg.build_plan(w, "linux", "r", refresh=True)
        self.assertEqual(p["argv"][-3:], ["--refresh-from", "b" * 64, "linux"])
        self.assertEqual(p["mode"], "refresh")

    def test_bad_platform_and_tree(self):
        w = self.init()
        with self.assertRaises(rg.Refused):
            rg.build_plan(w, "beos", "r")
        with self.assertRaisesRegex(rg.Refused, "img-one.sh"):
            rg.build_plan(rg.World("t", env=self.env, tree=os.path.join(self.t, "none")), "linux", "r")

    def test_dry_run_prints_and_runs_nothing(self):
        w = self.init()
        before = rg.real_state(os.path.join(self.real, "images"))
        rc, out, err = self.cli("build", "haiku", "--label", "t", "--tree", self.tree, "--dry-run", "--run", "dry1")
        self.assertEqual(rc, 0, out + err)
        self.assertIn(f"BKO_IMG_DIR={w.images}", out)
        self.assertIn("BUILD_VM_PORT=2475", out)
        self.assertIn("WEAR_TAG=rg1:dry1:haiku", out)
        self.assertIn("command: " + self.cmp + " --reserve", out)
        self.assertFalse(os.path.exists(os.path.join(w.images, "haiku")))
        self.assertFalse(os.listdir(self.ram))
        self.assertEqual(rg.diff_state(before, rg.real_state(os.path.join(self.real, "images"))), [])


class Build(Base):
    @unittest.skipUnless(LINUX, "rm --one-file-system: GNU rm only (rg's builds run on the Linux hosts)")
    def test_build_lands_in_the_grind_and_the_real_set_is_unchanged(self):
        w = self.init()
        rc, out, err = self.cli("build", "linux", "--label", "t", "--tree", self.tree, "--run", "b1",
                                "--builder-wait", "0", extra={"RG_TEST_RESERVE": os.path.join(self.t, "res")})
        self.assertEqual(rc, 0, out + err)
        self.assertIn("real images unchanged", out)
        d = os.path.join(w.images, "linux")
        with open(os.path.join(d, "env.txt")) as f:
            env = dict(l.rstrip("\n").split("=", 1) for l in f if "=" in l)
        self.assertEqual(env["BKO_IMG_DIR"], w.images)
        self.assertEqual(env["T2_HOST_ROOT"], w.t2_host_root)
        with open(os.path.join(self.t, "res")) as f:
            self.assertEqual(f.read().split(), ["1.0", "10", "WEAR_TAG=rg1:b1:linux"])
        with open(os.path.join(w.out, "builds.jsonl")) as f:
            rec = json.loads(f.read().splitlines()[-1])
        self.assertEqual((rec["platform"], rec["done_exit"], rec["real_unchanged"]), ("linux", "0", True))
        self.assertEqual(rec["sha256"]["test"], sha("test linux\n"))
        self.assertFalse(os.listdir(self.ram))   # (its RAM dir gone)
        # a refresh from that set
        rc, out, err = self.cli("build", "linux", "--refresh", "--label", "t", "--tree", self.tree, "--run", "b2",
                                extra={"RG_TEST_RESERVE": os.path.join(self.t, "res")})
        self.assertEqual(rc, 0, out + err)
        with open(os.path.join(d, "args.txt")) as f:
            self.assertEqual(f.read().split(), ["--refresh-from", sha("test linux\n"), "linux"])

    def test_a_build_that_touches_the_real_set_is_caught(self):
        self.init()
        spoil = os.path.join(self.real, "images", "linux", "test", "backotter-live-linux-real-amd64.img")
        rc, out, err = self.cli("build", "linux", "--label", "t", "--tree", self.tree, "--run", "b3",
                                extra={"RG_TEST_RESERVE": os.path.join(self.t, "res"), "RG_TEST_TOUCH_REAL": spoil})
        self.assertEqual(rc, 7, out + err)
        self.assertIn("THE REAL IMAGES CHANGED", err)
        self.assertIn("linux/test/backotter-live-linux-real-amd64.img", err)

    def test_a_host_without_the_builder_refuses_at_once(self):
        """FreeBSD's builder is kept on two hosts; on the others vms/freebsd15-builder dangles."""
        w = self.init()
        self.assertIsNone(rg.builder_missing(w, "freebsd", w.stick))
        b = os.path.join(self.real, "vms", "freebsd15-builder")
        shutil.rmtree(b)
        os.symlink(os.path.join(self.t, "imgbuild", "vms", "freebsd15-builder"), b)
        for more in ([], ["--dry-run"]):
            rc, out, err = self.cli("build", "freebsd", "--label", "t", "--tree", self.tree, "--run", "b4", *more,
                                    extra={"RG_TEST_RESERVE": os.path.join(self.t, "res")})
            self.assertEqual(rc, 2, out + err)
            self.assertIn("has no freebsd15-builder", err)
            self.assertIn("testvm/pick-host --guest freebsd15-builder", err)
        self.assertFalse(os.path.exists(os.path.join(self.t, "res")))   # (never in cmp-run.sh's line)
        self.assertFalse(os.listdir(self.ram))
        for p in ("linux", "haiku", "netbsd"):     # (the other platforms build there as before)
            self.assertIsNone(rg.builder_missing(w, p, w.stick), p)

    def test_not_initialised(self):
        rc, _, err = self.cli("build", "linux", "--label", "t", "--tree", self.tree)
        self.assertEqual(rc, 2)
        self.assertIn("world init", err)


class Seed(Base):
    @unittest.skipUnless(LINUX, "cp --reflink: GNU cp only (rg's builds run on the Linux hosts)")
    def test_seed_copies_checks_and_leaves_the_real_set(self):
        w = self.init()
        im = os.path.join(self.real, "images")
        before = rg.real_state(im, hash_plats=("haiku",))
        rc, out, err = self.cli("seed", "haiku", "--label", "t", "--tree", self.tree)
        self.assertEqual(rc, 0, out + err)
        self.assertEqual(rg.diff_state(before, rg.real_state(im, hash_plats=("haiku",))), [])
        self.assertEqual(rg.grind_parent(w, "haiku"), sha("real test haiku"))
        self.assertEqual(self.cli("seed", "haiku", "--label", "t", "--tree", self.tree)[0], 2)   # (a set there)
        rc, out, err = self.cli("seed", "haiku", "--label", "t", "--tree", self.tree, "--replace")
        self.assertEqual(rc, 0, out + err)
        self.assertEqual(len([n for n in os.listdir(os.path.join(w.images, "haiku")) if n.startswith("prev-")]), 1)

    def test_seed_refuses_an_unfinished_real_set(self):
        self.init()
        write(os.path.join(self.real, "images", "linux", "done.exit"), "1\n")
        rc, _, err = self.cli("seed", "linux", "--label", "t", "--tree", self.tree)
        self.assertEqual(rc, 2)
        self.assertIn("done.exit", err)


class WorldInit(Base):
    def test_holt_bin_from_a_commit(self):
        code, commit = "c" * 64, "a" * 40
        for p in rg.PLATS:
            write(os.path.join(self.hr, "holt-bin", code, rg.holt_rel(p)), f"bko-holt {p}")
        w = self.world()
        rc, out, err = self.cli("world", "init", "--label", "t", "--tree", self.tree, "--commit", commit,
                                "--holt-code", code)
        self.assertEqual(rc, 0, out + err)
        for p in rg.PLATS:
            with open(os.path.join(w.holt_bin, p, "COMMIT")) as f:
                self.assertEqual(f.read().strip(), commit)
        with open(os.path.join(w.holt_bin, "env.txt")) as f:
            self.assertEqual(f.read().strip(), f"BKO_IMG_DIR={w.images}")
        self.assertEqual(os.listdir(os.path.join(self.real, "holt-bin")), [])   # (the real set untouched)

    def test_holt_code_missing_platform(self):
        code = "d" * 64
        write(os.path.join(self.hr, "holt-bin", code, "bko-holt"), "linux only")
        rc, _, err = self.cli("world", "init", "--label", "t", "--tree", self.tree, "--commit", "a" * 40,
                              "--holt-code", code)
        self.assertEqual(rc, 2)
        self.assertIn("lacks freebsd/bko-holt", err)

    def test_status(self):
        self.init()
        rc, out, err = self.cli("status", "--label", "t", "--tree", self.tree, "--json")
        self.assertEqual(rc, 0, err)
        s = json.loads(out)
        self.assertEqual(s["guard"], "ok")
        self.assertTrue(all(v["ok"] for v in s["links"].values()))

    def test_xcopy_dry_run_names_the_dest_grind_dirs(self):
        self.init()
        rc, out, err = self.cli("xcopy", "linux", "--to", "m@nowhere.local", "--label", "t", "--tree", self.tree,
                                "--dry-run")
        self.assertEqual(rc, 0, out + err)
        self.assertIn("BKO_DEST_IMAGES=backotter-work/rg-t/images", out)
        self.assertIn("BKO_DEST_HOLT_BIN=backotter-work/rg-t/holt-bin", out)
        self.assertIn("would run:", out)


class T2World(Base):
    def test_ledger_seed_is_a_one_way_union(self):
        real = self.mk(self.t, "realmac", "ledger")
        rows = {"mac.jsonl": [{"id": "mac-1", "origin": "o1"}, {"id": "mac-2", "origin": "o2"}],
                "chopin.jsonl": [{"id": "chopin-1", "origin": "o3"}, {"id": "mac-1", "origin": "o1"}],
                "chopin.lost.jsonl": [{"id": "chopin-0", "origin": "o0"}]}
        for n, rs in rows.items():
            write(os.path.join(real, n), "".join(json.dumps(r) + "\n" for r in rs) + '{"id": "torn"')
        led = os.path.join(self.t, "iso", "ledger", "mac.jsonl")
        before = {n: os.stat(os.path.join(real, n)).st_mtime_ns for n in rows}
        added, seen = rg.seed_ledger(os.path.dirname(real), led)
        self.assertEqual((added, seen), (4, 5))
        with open(led) as f:
            ids = [json.loads(l)["id"] for l in f]
        self.assertEqual(ids, ["mac-1", "mac-2", "chopin-1", "chopin-0"])
        with open(os.path.join(real, "mac.jsonl"), "a") as f:
            f.write("\n" + json.dumps({"id": "mac-3", "origin": "o4"}) + "\n")
        before["mac.jsonl"] = os.stat(os.path.join(real, "mac.jsonl")).st_mtime_ns
        self.assertEqual(rg.seed_ledger(os.path.dirname(real), led)[0], 1)
        self.assertEqual({n: os.stat(os.path.join(real, n)).st_mtime_ns for n in rows}, before)

    def test_t2_env_and_guard(self):
        rc, out, err = self.cli("t2", "env", "--label", "t", "--notes", os.path.join(self.t, "notes"))
        self.assertEqual(rc, 0, err)
        self.assertIn("export T2_HOST_ROOT=/bkoscratch/rg-t/t2", out)
        self.assertIn("export T2_IMAGES=/home/m/backotter-work/rg-t/images", out)
        with self.assertRaises(rg.Refused):
            rg.guard_t2({"T2_MAC_ROOT": "/x", "T2_HOST_ROOT": "/bkoscratch/test2/sub", "T2_IMAGES": "/y"})
        with self.assertRaises(rg.Refused):
            rg.guard_t2({"T2_MAC_ROOT": "/x", "T2_HOST_ROOT": "/z", "T2_IMAGES": "/home/m/backotter-work/images"})


class Misc(unittest.TestCase):
    def test_strip_host(self):
        self.assertEqual(rg.strip_host(["--host", "chopin", "build", "linux"]), ["build", "linux"])
        self.assertEqual(rg.strip_host(["--host=chopin", "status"]), ["status"])

    def test_remote_tool(self):
        self.assertEqual(rg.remote_tool("~/backotter-work/rg1-wt"), "$HOME/backotter-work/rg1-wt/testvm/rescuegrind/rg")
        self.assertEqual(rg.remote_tool(None), "$HOME/backotter-work/testvm/rescuegrind/rg")

    def test_builder_of_reads_the_platform_confs(self):
        s = os.path.join(REPO, "stick")
        self.assertIsNone(rg.builder_of(s, "linux"))
        self.assertEqual(rg.builder_of(s, "freebsd"), ("freebsd15-builder", 2400, "running", None))
        self.assertEqual(rg.builder_of(s, "netbsd")[1:], (2410, "snapshot", "BKO_NETBSD_PORT"))
        for p in ("haiku", "illumos", "openbsd", "dragonfly"):
            vm, port, mode, penv = rg.builder_of(s, p)
            self.assertEqual((mode, penv), ("snapshot", "BUILD_VM_PORT"))
            self.assertNotEqual(port, rg.GRIND_PORTS[p])

    def test_twostick_from_the_real_img_one(self):
        s = os.path.join(REPO, "stick")
        self.assertEqual(rg.twostick_modes(s, "linux"), 2)
        self.assertEqual(rg.twostick_modes(s, "haiku"), 0)


if __name__ == "__main__":
    unittest.main()
