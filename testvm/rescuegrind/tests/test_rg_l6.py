"""rg l6 (RescueGrind1's L6, image hygiene; build step RG1-2): the lines typed on the image's
console, run here by sh with stand-in binaries; the dump they type back, unpacked and read by a
stand-in stock restic; the checks off the image files (sums, size budget, the tree listings'
binaries, the input digests, refresh-check); and the whole `rg l6` with a stand-in cmp-run.sh
and boot-test.py, the planted bin swap that manifest:bins must catch included.  Nothing boots."""
import hashlib
import importlib.machinery
import importlib.util
import json
import os
import shutil
import subprocess
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_rg   # noqa: E402 (the grind-world fixture: fake real dirs, tree and cmp-run.sh)
from test_rg import rg, write, REPO   # noqa: E402

_bl = importlib.machinery.SourceFileLoader("boot_test_real", os.path.join(REPO, "stick", "boot-test.py"))
_bs = importlib.util.spec_from_loader("boot_test_real", _bl)
boot_test = importlib.util.module_from_spec(_bs)
_bl.exec_module(boot_test)

# Stand-ins for the image's tools: version, self-update (refused, unless RG_TEST_SELF_UPDATE),
# init and backup of a directory repository (a copy of src/hello.txt, and its path).
FAKE_TOOL = r'''#!/bin/sh
case $1 in
version) echo "restic 0.20.0+backotter.4 compiled with go1.26 on linux/amd64"; exit 0 ;;
--version) echo "rustic ${RG_TEST_RUSTIC_VERSION:-0.12.0+backotter.7}"; exit 0 ;;
self-update)
  [ -n "$RG_TEST_SELF_UPDATE" ] && { echo "updated"; exit 0; }
  case $0 in
  *restic-bko) echo 'unknown command "self-update" for "restic"' >&2 ;;
  *) echo 'error: This version of rustic was built without the "self-update" feature. Please use your system package manager.' >&2 ;;
  esac
  exit 1 ;;
esac
[ "$1" = -r ] || exit 2
repo=$2; shift 2
while case $1 in --*|-q) true ;; *) false ;; esac; do shift; done
cmd=$1; shift
case $cmd in
init) mkdir -p "$repo/data/00" "$repo/keys" "$repo/snapshots" && echo config >"$repo/config" ;;
backup) for a; do case $a in -*) ;; *) src=$a ;; esac; done
        cp "$src/hello.txt" "$repo/data/00/blob" && echo "$src/hello.txt" >"$repo/snapshots/path" ;;
*) exit 2 ;;
esac
'''

# A stand-in for stock restic: reads what FAKE_TOOL wrote.
FAKE_STOCK = r'''#!/usr/bin/env python3
import json, os, shutil, sys
a = sys.argv[1:]
if a == ["version"]:
    print(os.environ.get("RG_TEST_STOCK_VERSION", "restic 0.18.0 compiled with go1.24.4 on linux/amd64"))
    sys.exit(0)
repo = a[a.index("-r") + 1]
rest = [x for x in a if x not in ("-r", repo, "--no-cache")]
if os.environ.get("RESTIC_PASSWORD") != "bko-l6-test" or not os.path.isfile(os.path.join(repo, "config")):
    print("Fatal: unable to open repository", file=sys.stderr)
    sys.exit(1)
path = open(os.path.join(repo, "snapshots", "path")).read().strip()
if rest[0] == "check":
    print("no errors were found")
elif rest[0] == "ls":
    print(json.dumps({"struct_type": "snapshot"}))
    print(json.dumps({"struct_type": "node", "type": "file", "path": path}))
elif rest[0] == "restore":
    t = os.path.join(rest[rest.index("--target") + 1], path.lstrip("/"))
    os.makedirs(os.path.dirname(t), exist_ok=True)
    shutil.copy(os.path.join(repo, "data", "00", "blob"), t)
    os.chmod(os.path.dirname(t), 0o555)   # (as restic restores Haiku's read-only /boot/system)
'''

# A stand-in for stick/boot-test.py: types (runs under sh) the harness's PLAT/checks.sh after
# boot-test.py's own check function, with the stand-in tools first on PATH; writes the serial
# log, and a manifest of those tools' sha256 (RG_TEST_FAKE_BINS).
FAKE_BOOT_TEST = r'''#!/usr/bin/env python3
import hashlib, json, os, subprocess, sys
HERE = os.path.dirname(os.path.abspath(__file__))
a = sys.argv[1:]
plat, log, man = (a[a.index(k) + 1] for k in ("--platform", "--log", "--manifest"))
bins = os.environ["RG_TEST_FAKE_BINS"]
with open(os.path.join(HERE, plat, "checks.sh")) as f:
    script = os.environ["RG_TEST_CHECK_FUNCTION"] + f.read()
env = dict(os.environ, PATH=bins + ":" + os.environ["PATH"])
p = subprocess.run(["sh"], input=script, capture_output=True, text=True, env=env)
with open(log, "w") as f:
    f.write(p.stdout)
with open(man, "w") as f:
    json.dump({"image_id": "fake", **{"bin:" + n: hashlib.sha256(open(os.path.join(bins, n), "rb").read()).hexdigest()
                                      for n in sorted(os.listdir(bins))}}, f)
print("fake boot-test: checks typed")
'''


def sha_file(p):
    with open(p, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def fake_bins(d, restic=True, holt="holt"):
    os.makedirs(d, exist_ok=True)
    for n in (["restic-bko"] if restic else []) + ["rustic-bko"]:
        write(os.path.join(d, n), FAKE_TOOL, 0o755)
    write(os.path.join(d, "bko-holt"), f"#!/bin/sh\necho bko-holt {holt}\n", 0o755)
    write(os.path.join(d, "bko-rescue"), f"#!/bin/sh\necho bko-rescue {holt}\n", 0o755)   # (every image has one)
    return d


def typed_log(t, plat, restic=True, extra_env=None):
    """The serial log a guest would print for L6's lines (sh here, the stand-in tools)."""
    bins = fake_bins(os.path.join(t, f"bins-{plat}"), restic)
    tmp = os.path.join(t, "guest-tmp")
    os.makedirs(tmp, exist_ok=True)
    env = dict(os.environ, PATH=bins + ":" + os.environ["PATH"], TMPDIR=tmp, **(extra_env or {}))
    p = subprocess.run(["sh"], input=boot_test.CHECK_FUNCTION + rg.l6_guest_lines(plat, restic), env=env,
                       capture_output=True, text=True, timeout=60)
    return p.stdout.encode()


class GuestLines(unittest.TestCase):
    def test_shape(self):
        for p in rg.PLATS:
            restic = p != "haiku"
            text = rg.l6_guest_lines(p, restic)
            for ln in text.splitlines():
                self.assertLess(len(ln), 300, ln)   # (one line a check, as the typed checks are kept)
                if ln.startswith("check "):
                    self.assertEqual(ln.count("'"), 2, ln)   # (CMD goes through sh -c: no quote inside)
            self.assertEqual("restic-bko -r" in text, restic, p)
            self.assertNotIn("BKO-L6X", text)   # (the mark is computed: a typed line never shows it)
        self.assertTrue(rg.has_restic(REPO, "linux"))
        self.assertFalse(rg.has_restic(REPO, "haiku"))

    def test_harness_is_the_tree_but_checks_sh(self):
        import tempfile
        t = tempfile.mkdtemp(prefix="rg-l6-")
        try:
            for p in ("linux", "haiku"):
                d = os.path.join(t, p)
                bt = rg.l6_harness(os.path.join(REPO, "stick"), p, d, rg.has_restic(REPO, p))
                self.assertTrue(os.path.islink(bt))
                self.assertTrue(os.path.islink(os.path.join(d, "zoo_guard.py")))
                self.assertTrue(os.path.islink(os.path.join(d, p, "manifest.sh")))
                cs = os.path.join(d, p, "checks.sh")
                self.assertFalse(os.path.islink(cs))
                with open(os.path.join(REPO, "stick", p, "checks.sh")) as f:
                    orig = f.read()
                with open(cs) as f:
                    got = f.read()
                self.assertTrue(got.startswith(orig.rstrip("\n") + "\n"))
                # boot-test.py, loaded from the harness, types the platform's checks and L6's
                ld = importlib.machinery.SourceFileLoader(f"bt_{p}", bt)
                m = importlib.util.module_from_spec(importlib.util.spec_from_loader(f"bt_{p}", ld))
                ld.exec_module(m)
                typed = m.check_script(p, "usb")
                self.assertIn("check l6-pack ", typed)
                self.assertIn("check l6-version-rustic ", typed)
                self.assertEqual("check l6-repo-restic " in typed, p != "haiku")
            with open(os.path.join(REPO, "stick", "linux", "checks.sh")) as f:   # (the tree untouched)
                self.assertNotIn("l6-", f.read())
        finally:
            shutil.rmtree(t)


class Judge(test_rg.Base):
    def tearDown(self):
        rg.rm_ram_dir(self.t)
        super().tearDown()

    def stock(self):
        p = os.path.join(self.t, "stock-restic")
        write(p, FAKE_STOCK, 0o755)
        return p

    def judge(self, plat="linux", restic=True, extra_env=None, log=None):
        log = typed_log(self.t, plat, restic, extra_env) if log is None else log
        work = os.path.join(self.t, "work")
        rg.rm_ram_dir(work)   # (a restore's read-only dirs in it)
        os.makedirs(work)
        return rg.judge_boot(log, 0, plat, restic, self.stock(), work), log

    @unittest.skipUnless(test_rg.LINUX, "rm --one-file-system: GNU rm only (rg's builds run on the Linux hosts)")
    def test_all_pass_and_the_repos_come_through(self):
        for plat, restic in (("linux", True), ("haiku", False)):
            res, log = self.judge(plat, restic)
            for c in ("boot", "versions", "self-update", "stock-restic"):
                self.assertEqual(res[c][0], "PASS", (plat, c, res[c]))
            self.assertIn("+backotter.", res["versions"][1])
            self.assertIn("rustic-bko's repo: ok", res["stock-restic"][1])
            self.assertEqual("restic-bko's repo: ok" in res["stock-restic"][1], restic)
            data, why = rg.parse_dump(log)
            self.assertIsNone(why)
            self.assertEqual(data[:2], b"\x1f\x8b")

    def test_self_update_there_fails(self):
        res, _ = self.judge(extra_env={"RG_TEST_SELF_UPDATE": "1"})
        self.assertEqual(res["self-update"][0], "FAIL")
        self.assertIn("selfupdate-restic: FAIL", res["self-update"][1])

    def test_version_without_backotter_fails(self):
        res, _ = self.judge(extra_env={"RG_TEST_RUSTIC_VERSION": "0.12.0"})
        self.assertEqual(res["versions"][0], "FAIL")

    def test_a_backotter_restic_is_no_stock_restic(self):
        os.environ["RG_TEST_STOCK_VERSION"] = "restic 0.20.0+backotter.4 compiled"
        try:
            res, _ = self.judge()
        finally:
            del os.environ["RG_TEST_STOCK_VERSION"]
        self.assertEqual(res["stock-restic"][0], "HARNESS")
        self.assertIn("not stock restic", res["stock-restic"][1])

    @unittest.skipUnless(test_rg.LINUX, "rm --one-file-system: GNU rm only (rg's builds run on the Linux hosts)")
    def test_a_cut_dump_is_a_harness_problem(self):
        log = typed_log(self.t, "linux")
        cut = log[:log.index(b"BKO-L6X ") + 40] + b"\n"
        res, _ = self.judge(log=cut)
        self.assertEqual(res["stock-restic"][0], "HARNESS")
        lines = log.splitlines(keepends=True)
        dropped = b"".join(ln for i, ln in enumerate(lines) if not (ln.startswith(b"BKO-L6X ") and i % 3 == 0))
        res, _ = self.judge(log=dropped)
        self.assertEqual(res["stock-restic"][0], "HARNESS")   # (bytes lost: the size says so)

    def test_bsd_od_columns(self):
        # The BSDs' od pads its columns with several spaces; a prompt may come before the first line.
        log = typed_log(self.t, "linux")
        bsd = b"".join((b"root@backotter:/ # " if i == 0 else b"") + b"BKO-L6X       " + b"  ".join(ln[8:].split()) + b"\r\n"
                       for i, ln in enumerate(x for x in log.splitlines() if x.startswith(b"BKO-L6X ")))
        other = b"".join(ln + b"\n" for ln in log.splitlines() if not ln.startswith(b"BKO-L6X "))
        self.assertEqual(rg.parse_dump(other + bsd)[0], rg.parse_dump(log)[0])
        res, _ = self.judge(log=other + bsd)
        self.assertEqual(res["stock-restic"][0], "PASS", res["stock-restic"])

    def test_no_boot(self):
        res, _ = self.judge(log=b"SeaBIOS\nno bootable device\n")
        self.assertEqual(res["boot"][0], "FAIL")
        self.assertEqual(res["stock-restic"][0], "SKIP")

    def test_a_product_check_failing_is_said(self):
        log = typed_log(self.t, "linux") + b"BKO-CHECK marker FAIL md5sum mismatch\r\n"
        res, _ = self.judge(log=log)
        self.assertEqual(res["product-checks"][0], "FAIL")
        self.assertIn("marker", res["product-checks"][1])

    def test_safe_untar(self):
        import io
        import tarfile
        import gzip

        def tgz(add):
            b = io.BytesIO()
            with tarfile.open(fileobj=b, mode="w") as tf:
                add(tf)
            return gzip.compress(b.getvalue())

        def evil(tf):
            ti = tarfile.TarInfo("../x")
            ti.size = 1
            tf.addfile(ti, io.BytesIO(b"x"))

        def link(tf):
            ti = tarfile.TarInfo("repo/l")
            ti.type, ti.linkname = tarfile.SYMTYPE, "/etc/passwd"
            tf.addfile(ti)
        d = os.path.join(self.t, "u")
        self.assertIn("refused", rg.safe_untar(tgz(evil), d))
        self.assertIn("refused", rg.safe_untar(tgz(link), d))
        self.assertFalse(os.path.exists(os.path.join(self.t, "x")))
        self.assertIsNotNone(rg.safe_untar(b"not gzip", d))


class SetBase(test_rg.Base):
    def setUp(self):
        super().setUp()
        for f in ("stick/img_inputs.py", "stick/img-swap.tsv"):
            os.makedirs(os.path.dirname(os.path.join(self.tree, f)), exist_ok=True)
            shutil.copy(os.path.join(REPO, f), os.path.join(self.tree, f))
        os.makedirs(os.path.join(self.tree, "testvm"), exist_ok=True)
        for n in ("test2", "hosts.json"):   # (t2lib reads the host table beside it)
            os.symlink(os.path.join(REPO, "testvm", n), os.path.join(self.tree, "testvm", n))

    def make_set(self, d, plat="haiku", bins=None, mode="full"):
        """A set with images, SHA256SUMS, provenance, bko-bin.sha256 and os-tree.txt listings."""
        bins = bins or {"rustic-bko": "a" * 64, "bko-holt": "b" * 64, "bko-rescue": "c" * 64}
        sums = {}
        for k, sub in (("release", ""), ("test", "test")):
            img = os.path.join(d, sub, f"backotter-live-{plat}-x-amd64.img")
            write(img, f"{k} image")
            sums[k] = rg.sha256_file(img)
            write(os.path.join(d, sub, "SHA256SUMS"), f"{sums[k]}  {os.path.basename(img)}\n")
            tree = {"haiku": "bfs"}.get(plat, "root")
            pre = "/system/non-packaged/bin/" if plat == "haiku" else "/usr/local/bin/"
            write(os.path.join(d, sub, "os-tree.txt"), "".join(
                f"{tree}\t{pre}{n}\tf\t0755\t0:0\t9\t{h}\t-\n" for n, h in sorted(bins.items())))
        write(os.path.join(d, "bko-bin.sha256"), "".join(f"{h}  ./{n}\n" for n, h in bins.items()))
        write(os.path.join(d, "done.exit"), "0\n")
        write(os.path.join(d, "provenance.json"), json.dumps(
            {"mode": mode, "release": {"sha256": sums["release"]}, "test": {"sha256": sums["test"]},
             "base": {"digest": "B"}, "bins": {"digest": "N"}, "tests": {"digest": "T"},
             "parent": {"test_sha256": "c" * 64} if mode == "refresh" else None}))
        return d


class Offline(SetBase):
    def test_sums(self):
        d = self.make_set(os.path.join(self.t, "set"))
        imgs = rg.set_images(d)
        self.assertEqual(rg.check_sums(d, imgs)[0][0], "PASS")
        write(imgs["test"], "another test image")
        v = rg.check_sums(d, imgs)[0]
        self.assertEqual(v[0], "FAIL")
        self.assertIn("test:", v[1])

    def test_size_budget(self):
        b = rg.read_budget()
        self.assertEqual(sorted(b), sorted(rg.PLATS))   # (every platform has one)
        d = self.make_set(os.path.join(self.t, "set"))
        imgs = rg.set_images(d)
        self.assertEqual(rg.check_size("haiku", imgs, b)[0], "PASS")
        self.assertEqual(rg.check_size("haiku", imgs, {"haiku": 1e-6})[0], "FAIL")
        self.assertEqual(rg.check_size("haiku", imgs, {})[0], "FAIL")

    def test_release_bins(self):
        d = self.make_set(os.path.join(self.t, "set"))
        rec = {"rustic-bko": "a" * 64, "bko-holt": "b" * 64, "bko-rescue": "c" * 64}
        self.assertEqual(rg.check_release_bins(d, "haiku", self.tree, rec)[0], "PASS")
        v = rg.check_release_bins(d, "haiku", self.tree, dict(rec, **{"bko-holt": "e" * 64}))
        self.assertEqual(v[0], "FAIL")
        self.assertIn("release: bko-holt is bbbbbbbbbbbb", v[1])
        self.assertEqual(rg.check_release_bins(d, "haiku", self.tree, {})[0], "FAIL")
        # Every image carries bko-rescue (2026-12-14): one without it fails.
        d2 = self.make_set(os.path.join(self.t, "set2"), bins={"rustic-bko": "a" * 64, "bko-holt": "b" * 64})
        v = rg.check_release_bins(d2, "haiku", self.tree, {"rustic-bko": "a" * 64, "bko-holt": "b" * 64})
        self.assertEqual(v[0], "FAIL")
        self.assertIn("no bfs:/system/non-packaged/bin/bko-rescue", v[1])

    def test_inputs(self):
        w = self.init()
        d = self.make_set(os.path.join(w.images, "haiku"))
        now = {"base": {"digest": "B", "inputs": {}}, "bins": {"digest": "N"}, "tests": {"digest": "T"}}

        def fake(out):
            return lambda argv, **kw: subprocess.CompletedProcess(argv, 0, json.dumps(out), "")
        self.assertEqual(rg.check_inputs(w, d, "haiku", "grind", run=fake(now))[0], "PASS")
        moved = {"base": {"digest": "B2", "inputs": {"stick": {"stick/haiku/build.sh": "x"}}},
                 "bins": {"digest": "N2", "bko-holt": "f" * 64}, "tests": {"digest": "T"}}
        v = rg.check_inputs(w, d, "haiku", "grind", run=fake(moved))
        self.assertEqual(v[0], "FAIL")
        self.assertIn("stick/haiku/build.sh", v[1])
        self.assertIn("bko-holt", v[1])
        self.assertEqual(rg.check_inputs(w, d, "haiku", "real", run=fake(moved))[0], "STALE")
        env = rg.digest_env(w, "grind")
        self.assertEqual((env["BKO_HOLT_BIN"], env["BKO_DIGEST_CACHE"]), (w.holt_bin, w.digest_cache))
        env = rg.digest_env(w, "real")
        self.assertEqual(env["BKO_HOLT_BIN"], os.path.join(self.real, "holt-bin"))
        self.assertEqual(env["BKO_DIGEST_CACHE"], w.digest_cache)   # (never the real cache)

    def test_refresh_check(self):
        w = self.init()
        d = self.make_set(os.path.join(w.images, "haiku"))
        self.assertEqual(rg.check_refresh(w, d, "haiku")[0], "SKIP")
        d = self.make_set(os.path.join(self.t, "r"), mode="refresh")
        self.assertEqual(rg.check_refresh(w, d, "haiku")[0], "FAIL")
        write(os.path.join(d, "refresh-check.txt"), "release: 9 entries as the parent's\n")
        v = rg.check_refresh(w, d, "haiku")
        self.assertEqual(v[0], "PASS")
        self.assertIn("the build's own", v[1])

    def test_planted_swap_fails_manifest_bins(self):
        img = rg.t2lib_mod("img")
        rec = {"rustic-bko": "a" * 64, "bko-holt": "b" * 64}
        self.assertEqual(img.check_manifest_bins({"bin:rustic-bko": "a" * 64, "bin:bko-holt": "b" * 64}, rec)[0], "PASS")
        need, fails = img.check_manifest_bins({"bin:rustic-bko": "a" * 64, "bin:bko-holt": "e" * 64}, rec)
        self.assertEqual(need, "FAIL")
        self.assertIn("bko-holt", fails[0])

    def test_set_guard(self):
        w = self.init()
        with self.assertRaisesRegex(rg.Refused, "inside the grind world"):
            rg.l6_set(w, "haiku", "set", os.path.join(self.t, "elsewhere"))
        with self.assertRaisesRegex(rg.Refused, "inside the grind world"):
            rg.l6_set(w, "haiku", "set", os.path.join(self.real, "images", "haiku"))
        self.assertEqual(rg.l6_set(w, "haiku", "real"), os.path.join(self.real, "images", "haiku"))
        self.assertEqual(rg.l6_set(w, "haiku", "set", os.path.join(w.root, "l6-plant", "haiku")),
                         os.path.join(w.root, "l6-plant", "haiku"))
        with self.assertRaises(rg.Refused):
            rg.l6_set(w, "beos", "grind")


class Run(SetBase):
    """The whole `rg l6`, in-process, with a stand-in cmp-run.sh and boot-test.py."""

    def setUp(self):
        super().setUp()
        write(os.path.join(self.tree, "stick", "boot-test.py"), FAKE_BOOT_TEST, 0o755)
        for p in ("linux", "haiku"):
            write(os.path.join(self.tree, "stick", p, "checks.sh"), "# checks\ncheck kernel 'uname -s'\n")
            write(os.path.join(self.tree, "stick", p, "manifest.sh"), "mf kernel 'uname -s'\n")
        self.bins = fake_bins(os.path.join(self.t, "image-bins"), restic=False, holt="grind")
        self.stock = os.path.join(self.t, "stock-restic")
        write(self.stock, FAKE_STOCK, 0o755)
        self.saved = dict(os.environ)
        os.environ.update(self.env, RG_TEST_FAKE_BINS=self.bins, RG_TEST_CHECK_FUNCTION=boot_test.CHECK_FUNCTION,
                          RG_TEST_RESERVE=os.path.join(self.t, "res"))
        self.real_inputs = rg.check_inputs
        rg.check_inputs = lambda w, d, p, s: ["PASS", "(stand-in)"]

    def tearDown(self):
        rg.rm_ram_dir(self.t)
        rg.check_inputs = self.real_inputs
        os.environ.clear()
        os.environ.update(self.saved)
        super().tearDown()

    def recorded(self):
        return {n: sha_file(os.path.join(self.bins, n)) for n in ("rustic-bko", "bko-holt", "bko-rescue")}

    def l6(self, w, run, source="grind", setdir=None):
        said = []
        plan = rg.l6_plan(w, "haiku", run, source, setdir, stock=self.stock)
        rc = rg.do_l6(w, plan, out=said.append)
        with open(os.path.join(plan["out"], "result.json")) as f:
            return rc, json.load(f), "\n".join(said)

    @unittest.skipUnless(test_rg.LINUX, "rm --one-file-system: GNU rm only (rg's builds run on the Linux hosts)")
    def test_pass_then_a_planted_swap_fails_manifest_bins(self):
        w = self.init()
        self.make_set(os.path.join(w.images, "haiku"), bins=self.recorded())
        rc, res, said = self.l6(w, "r1")
        self.assertEqual((rc, res["verdict"]), (0, "PASS"), said)
        self.assertEqual(res["checks"]["manifest:bins"][0], "PASS")
        self.assertEqual(res["checks"]["stock-restic"][0], "PASS", res["checks"]["stock-restic"])
        self.assertTrue(res["real_unchanged"])
        with open(os.path.join(self.t, "res")) as f:
            d, m, tag = f.read().split()
        self.assertEqual((m, tag), ("4.5", "WEAR_TAG=rg1:r1:l6.haiku"))
        self.assertFalse(os.listdir(self.ram))   # (its RAM dir gone)
        out = os.path.join(w.out, "l6", "r1", "haiku")
        for n in ("serial.log", "manifest.json", "boot-result.json", "typed-checks.sh", "l6.tgz"):
            self.assertTrue(os.path.isfile(os.path.join(out, n)), n)
        with self.assertRaisesRegex(rg.Refused, "name another --run"):
            self.l6(w, "r1")
        # The planted swap, in a copy inside the grind world: the set's record names another bko-holt
        # than the one its test image carries (as if the image were swapped under it).
        plant = os.path.join(w.root, "l6-plant", "haiku")
        self.make_set(plant, bins=dict(self.recorded(), **{"bko-holt": "e" * 64}))
        rc, res, said = self.l6(w, "r2", "set", plant)
        self.assertEqual((rc, res["verdict"]), (1, "FAIL"))
        self.assertEqual(res["checks"]["manifest:bins"][0], "FAIL")
        self.assertIn("bko-holt", res["checks"]["manifest:bins"][1])
        self.assertEqual(res["checks"]["stock-restic"][0], "PASS")

    def test_real_set_is_read_only_and_no_boot(self):
        w = self.init()
        shutil.rmtree(os.path.join(self.real, "images", "haiku"))   # (the fixture's: one .img each, as a build makes)
        self.make_set(os.path.join(self.real, "images", "haiku"), bins=self.recorded())
        before = rg.real_state(w.real_images, hash_plats=rg.PLATS)
        said = []
        plan = rg.l6_plan(w, "haiku", "r3", "real", stock=self.stock)
        self.assertEqual(rg.do_l6(w, plan, no_boot=True, out=said.append), 0, "\n".join(said))
        self.assertEqual(rg.diff_state(before, rg.real_state(w.real_images, hash_plats=rg.PLATS)), [])
        self.assertIn("SKIP    stock-restic", "\n".join(said))

    def test_dry_run_runs_nothing(self):
        w = self.init()
        self.make_set(os.path.join(w.images, "haiku"), bins=self.recorded())
        said = []
        plan = rg.l6_plan(w, "haiku", "r4", stock=self.stock)
        self.assertEqual(rg.do_l6(w, plan, dry=True, out=said.append), 0)
        self.assertFalse(os.path.exists(plan["out"]))
        self.assertIn("--reserve", "\n".join(said))


if __name__ == "__main__":
    unittest.main()
