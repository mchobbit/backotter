#!/usr/bin/env python3
"""bko-mondo in the Linux image (docs/design/mondo-unpack.md, "In the rescue image"):

    python3 -m unittest testvm/test2/tests/test_mondo_bin.py

It goes with bko-holt from one commit, all the way: build-holt.sh's HOLT_CRATE=mondo and its
bko-mondo.build, img-refresh-holt.sh, promote-bins.sh, img-xcopy.sh, the layer's check and record,
img_inputs.py's refresh and provenance checks, the round's plan and img-publish.  Everything runs
in temporary directories, with stubs; nothing here reads mondo/ itself, whose changes make no test
cell due."""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True
import test_backup_bin as TB   # noqa: E402  (BuildHolt's and RefreshHoltArm64's worlds)
import test_img as TX          # noqa: E402  (XcopyHolt's)
import test_img_inputs as TI   # noqa: E402  (the fixture world)
import test_img_publish as TP  # noqa: E402
import test_img_refresh as TF  # noqa: E402  (img-one.sh linux with stubs)
import test_img_round as TR    # noqa: E402  (the planner's)
import test_round_dist as RD   # noqa: E402  (promote-bins.sh's)

II, R = TI.II, TR.R
rd, wr, sha, build_note = TB.rd, TB.wr, TB.sha, TB.build_note
BASH, LINUX, STICK, WT = TB.BASH, TB.LINUX, TB.STICK, TB.WT
H40, B40 = TB.H40, TB.B40
OTHERS = ("freebsd", "netbsd", "openbsd", "dragonfly", "illumos", "haiku")


def borrow(cls):
    """CLS's own tests run where it is: only its world is used here."""
    return {n: None for n in dir(cls) if n.startswith("test_")}


@unittest.skipUnless(LINUX, "needs GNU realpath")
class Build(unittest.TestCase):
    """build-holt.sh HOLT_CRATE=mondo."""
    setUp, run_bh = TB.BuildHolt.setUp, TB.BuildHolt.run_bh

    def tree(self, commit):
        src = os.path.join(self.d, "tree")
        for f in ("LICENSE", "mondo/Cargo.toml", "mondo/src/main.rs", "holt/src/json.rs", "holt/src/mounts.rs"):
            wr(os.path.join(src, f), "")
        if commit:
            wr(os.path.join(src, "COMMIT"), commit)
        return src

    def build(self, plat="linux", commit=B40, dynamic=""):
        b, t = os.path.join(self.d, "bin"), {"linux": "x86_64", "linux-arm64": "aarch64"}[plat] + "-unknown-linux-gnu"
        rel = f"{self.d}/mondo-target/{t}/release"
        wr(os.path.join(b, "cargo"), f"#!/bin/sh\npwd >'{self.d}/built-in'\nmkdir -p '{rel}'\n"
           f"printf '#!/bin/sh\\necho bko-mondo 1.2.3\\n' >'{rel}/bko-mondo'\nchmod 755 '{rel}/bko-mondo'\n", 0o755)
        wr(os.path.join(b, "readelf"), f"#!/bin/sh\necho '{dynamic or 'nothing dynamic'}'\n", 0o755)
        wr(os.path.join(b, "uname"), "#!/bin/sh\n[ \"$1\" = -n ] && exec /usr/bin/uname -n\n"
           f"echo {'aarch64' if plat == 'linux-arm64' else 'x86_64'}\n", 0o755)
        return self.run_bh(plat, HOLT_CRATE="mondo", HOLT_SRC=self.tree(commit), CARGO=os.path.join(b, "cargo"),
                           PATH=b + os.pathsep + os.environ["PATH"])

    def test_linux_only(self):
        for p in ("freebsd", "haiku"):
            r = self.run_bh(p, HOLT_CRATE="mondo")
            self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
            self.assertIn("PLATFORM: linux or linux-arm64 (HOLT_CRATE=mondo)", r.stderr)

    def test_the_build_note_for_either_architecture(self):
        for plat in ("linux", "linux-arm64"):
            with self.subTest(plat=plat):
                r = self.build(plat)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                out = os.path.join(self.d, "out", "bko-mondo")
                self.assertEqual(rd(out + ".build"), build_note(rd(out, "rb"), version="1.2.3"))

    def test_a_program_that_is_not_static_is_refused(self):
        r = self.build(dynamic="0x01 (NEEDED) Shared library: [libc.so.6]")
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.d, "out", "bko-mondo")))

    def test_a_tree_without_what_it_includes(self):
        src = self.tree(B40)
        os.remove(os.path.join(src, "holt/src/json.rs"))
        r = self.run_bh("linux", HOLT_CRATE="mondo", HOLT_SRC=src)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("/holt/src/json.rs", r.stderr)


class Refresh(TB.RefreshHoltArm64):
    """img-refresh-holt.sh linux: the two together, of COMMIT, or nothing written."""
    locals().update(borrow(TB.RefreshHoltArm64))

    def setUp(self):
        super().setUp()
        self.hb = os.path.join(self.w, "holt-bin")
        self.f = os.path.join(self.mb, "linux", "bko-mondo")

    def ok(self, *plats):
        r = self.run_it(*plats)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    def refused(self, say):
        r = self.run_it("linux")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(say, r.stderr)

    def test_missing_or_another_commits_or_another_file(self):
        os.remove(self.f + ".build")
        self.refused("with its bko-mondo.build: the Linux image carries bko-mondo")
        self.mondo("linux", B40)
        self.refused(f"was built from commit {B40}, not {H40[:12]} (bko-mondo.build)")
        self.mondo("linux")
        wr(self.f, "another\n", 0o755)
        self.refused("bko-mondo.build says")
        os.remove(self.f)
        self.refused("HOLT_CRATE=mondo build-holt.sh linux")
        self.assertFalse(os.path.exists(self.hb))

    def test_a_refresh_never_leaves_the_older_one(self):
        self.ok("linux")
        # The next bko-holt without a bko-mondo of its commit: refused, and the pair there stays.
        was = {n: rd(os.path.join(self.hb, "linux", n)) for n in os.listdir(os.path.join(self.hb, "linux"))}
        self.mondo("linux", B40)
        self.refused("was built from commit")
        self.assertEqual({n: rd(os.path.join(self.hb, "linux", n)) for n in was}, was)
        # And with one, both are the new ones.
        wr(self.f, "newer\n", 0o755)
        wr(self.f + ".build", build_note("newer\n", H40))
        r = self.ok("linux")
        self.assertIn("linux: bko-holt and bko-mondo of cccccccccccc, commit " + H40[:7], r.stdout)
        self.assertEqual(rd(os.path.join(self.hb, "linux", "bko-mondo")), "newer\n")
        self.assertIn(sha("newer\n") + "  linux/bko-mondo\n", rd(os.path.join(self.hb, "SHA256SUMS")))

    def test_another_platforms_refresh_keeps_it_and_takes_none(self):
        self.ok("linux")
        shutil.rmtree(self.mb)
        self.ok("netbsd")
        self.assertEqual(os.listdir(os.path.join(self.hb, "netbsd")).count("bko-mondo"), 0)
        self.assertIn("  linux/bko-mondo\n", rd(os.path.join(self.hb, "SHA256SUMS")))
        self.assertIn("SHA256SUMS: 2 platforms", self.ok("netbsd").stdout)

    def test_the_sums_are_in_the_order_that_xcopy_writes(self):
        self.ok("linux", "linux-arm64", "netbsd")
        self.assertEqual([x.split()[1] for x in rd(os.path.join(self.hb, "SHA256SUMS")).splitlines()],
                         ["linux/bko-holt", "linux/bko-mondo", "linux-arm64/bko-holt", "linux-arm64/bko-mondo",
                          "netbsd/bko-holt"])


@unittest.skipUnless(LINUX, "needs flock and bash 4")
class Xcopy(TX.XcopyHolt):
    """img-xcopy.sh linux: DEST's bko-mondo is the image's, or none."""
    locals().update(borrow(TX.XcopyHolt))

    def setUp(self):
        super().setUp()
        for d in (os.path.join(self.w, "images"), os.path.join(self.w, "holt-bin"), self.dh,
                  os.path.join(self.dest, "w", "images")):
            os.rename(os.path.join(d, "netbsd"), os.path.join(d, "linux"))
        self.pv = os.path.join(self.w, "images", "linux", "provenance.json")
        wr(self.pv, json.dumps({"bins": {"bko-mondo": sha("new mondo\n")}}))
        self.here, self.there = os.path.join(self.w, "holt-bin", "linux"), os.path.join(self.dh, "linux")
        TI.mondo_files(self.here, self.NEW, "new mondo\n")
        TI.mondo_files(self.there, self.OLD, "old mondo\n")

    def run_it(self, **env):
        e = dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=os.path.join(self.t, "state"),
                 BKO_DEST_IMAGES="w/images", PATH=self.stubs + ":" + os.environ["PATH"])
        return subprocess.run([BASH, os.path.join(STICK, "img-xcopy.sh"), "dest", "linux"], env=dict(e, **env),
                              capture_output=True, text=True)

    def test_the_images_goes_along(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"with bko-mondo {sha('new mondo' + chr(10))[:12]}", r.stdout)
        self.assertEqual(sorted(os.listdir(self.there)), ["COMMIT", "bko-holt", "bko-mondo", "bko-mondo.build"])
        for n in os.listdir(self.there):
            self.assertEqual(rd(os.path.join(self.there, n)), rd(os.path.join(self.here, n)), n)
        self.assertEqual([x.split()[1] for x in rd(os.path.join(self.dh, "SHA256SUMS")).splitlines()],
                         ["freebsd/bko-holt", "linux/bko-holt", "linux/bko-mondo"])

    def test_an_image_from_before_it_leaves_none(self):
        wr(self.pv, json.dumps({"bins": {}}))
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("with no bko-mondo (the image has none)", r.stdout)
        self.assertEqual(sorted(os.listdir(self.there)), ["COMMIT", "bko-holt"])
        self.assertNotIn("bko-mondo", rd(os.path.join(self.dh, "SHA256SUMS")))

    def test_another_one_here_is_not_sent(self):
        for text, commit in (("third\n", self.NEW), ("new mondo\n", self.OLD)):
            with self.subTest(text=text):
                TI.mondo_files(self.here, commit, text)
                r = self.run_it()
                self.assertEqual(r.returncode, 1, r.stderr)
                self.assertIn("or its bko-mondo.build isn't of commit bbbbbbb", r.stderr)
                self.assertEqual(rd(os.path.join(self.there, "bko-mondo")), "old mondo\n")
                self.assertEqual(rd(os.path.join(self.there, "COMMIT")), self.OLD + "\n")

    def test_a_copy_torn_on_the_way_is_refused(self):
        wr(os.path.join(self.stubs, "rsync"), f"""#!/bin/bash
{shutil.which("rsync")} "$@" || exit
case "$*" in *bko-mondo.xcopy*) for f in {self.there}/.bko-mondo.xcopy.*; do echo torn >"$f"; done;; esac
""", 0o755)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("its copy of bko-mondo there is", r.stderr)
        self.assertEqual(rd(os.path.join(self.there, "bko-holt")), "old holt\n")
        self.assertEqual(sorted(os.listdir(self.there)), ["COMMIT", "bko-holt", "bko-mondo", "bko-mondo.build"])


class Promote(RD.PromoteBins):
    """promote-bins.sh: holt-bin only with a bko-mondo of its commit, or with none."""
    locals().update(borrow(RD.PromoteBins))
    H = "backotter-work/holt-bin"

    def setUp(self):
        super().setUp()
        TI.mondo_files(os.path.join(self.w.home("chopin"), self.H, "linux"), "c" * 40)
        self.seal()

    def seal(self):
        d = os.path.join(self.w.home("chopin"), self.H)
        self.w.put("chopin", self.H + "/SHA256SUMS", "".join(
            f"{sha(rd(os.path.join(d, 'linux', n)))}  linux/{n}\n" for n in ("bko-holt", "bko-mondo")
            if os.path.exists(os.path.join(d, "linux", n))))

    def go(self):
        return self.pb("--sets", "holt-bin", "cage")

    def test_the_pair_goes(self):
        r = self.go()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("note:", r.stdout)
        self.assertEqual(self.w.files("cage", self.H), self.w.files("chopin", self.H))

    def test_one_of_another_commit_or_unsealed_goes_nowhere(self):
        for case in ("commit", "sum", "sums"):
            with self.subTest(case=case):
                d = os.path.join(self.w.home("chopin"), self.H, "linux")
                TI.mondo_files(d, "d" * 40 if case == "commit" else "c" * 40)
                if case == "sum":
                    self.w.put("chopin", self.H + "/linux/bko-mondo", "other\n", 0o755)
                self.seal()
                if case == "sums":
                    t = rd(os.path.join(d, "..", "SHA256SUMS"))
                    self.w.put("chopin", self.H + "/SHA256SUMS", t.splitlines()[0] + "\n")
                r = self.go()
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn("bko-mondo doesn't go with its bko-holt (above): promoted nowhere", r.stdout)
                self.assertIsNone(self.w.read("cage", self.H + "/linux/bko-holt"))

    def test_a_source_from_before_it_takes_the_targets_away(self):
        self.assertEqual(self.go().returncode, 0)
        d = os.path.join(self.w.home("chopin"), self.H, "linux")
        os.remove(os.path.join(d, "bko-mondo"))
        os.remove(os.path.join(d, "bko-mondo.build"))
        self.w.put("chopin", self.H + "/linux/bko-holt", "another holt\n", 0o755)
        self.seal()
        r = self.go()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("has no bko-mondo, so no Linux image can be built from it", r.stdout)
        self.assertEqual(self.w.read("cage", self.H + "/linux/bko-holt"), "another holt\n")
        self.assertIsNone(self.w.read("cage", self.H + "/linux/bko-mondo"))
        self.assertIsNone(self.w.read("cage", self.H + "/linux/bko-mondo.build"))


class Layer(unittest.TestCase):
    """build-backotter-layer.sh's check_bin_files, and the record that it leaves."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-mondo-layer-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.text = rd(os.path.join(STICK, "build-backotter-layer.sh"))

    def part(self, a, b):
        return self.text[self.text.index(a):self.text.index(b)]

    def run_sh(self, bin_os, machine, body):
        s = ('die() { echo "$*" >&2; exit 1; }\n' f'elf_machine() {{ echo {machine}; }}\n'
             "ARCHIVERS=(restic-bko rustic-bko)\n"
             f"BKO_BIN={self.t}/bb BKO_HOLT_BIN={self.t}/hb BKO_RESCUE_BIN={self.t}/rb BIN_OS={bin_os} "
             f"ELF_MACHINE={machine} BKO_ARCH=x OUT={self.t}\n" + body)
        return subprocess.run([BASH, "-c", s], capture_output=True, text=True)

    @unittest.skipUnless(BASH, "no bash")
    def test_missing_or_another_commits(self):
        check = self.part("check_bin_files() {", "\ncheck_bin_files\n") + "\ncheck_bin_files; echo $MONDO_COMMIT\n"
        for bin_os, machine in (("linux", "3e00"), ("linux-arm64", "b700")):
            d = os.path.join(self.t, "hb", bin_os)
            for p, n in (("bb", "restic-bko"), ("bb", "rustic-bko"), ("hb", "bko-holt"), ("rb", "bko-rescue")):
                wr(os.path.join(self.t, p, bin_os, n), "x\n", 0o755)

            def refused(say):
                r = self.run_sh(bin_os, machine, check)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn(say, r.stderr)
            with self.subTest(bin_os=bin_os):
                refused("bko-mondo with its bko-mondo.build: the Linux image carries bko-mondo")
                TI.mondo_files(d, H40)
                refused("has no COMMIT")
                wr(os.path.join(d, "COMMIT"), B40 + "\n")
                refused(f"bko-mondo is of commit {H40}, bko-holt beside it of {B40}")
                wr(os.path.join(d, "COMMIT"), H40 + "\n")
                wr(os.path.join(d, "bko-mondo"), "older\n", 0o755)
                refused("is not the one its bko-mondo.build names")
                TI.mondo_files(d, H40)
                r = self.run_sh(bin_os, machine, check)
                self.assertEqual((r.returncode, r.stdout), (0, H40 + "\n"), r.stderr)

    @unittest.skipUnless(BASH, "no bash")
    def test_the_record_is_what_the_images_check_reads(self):
        """holt_mondo's record, read by checks.sh's own bko-mondo line and manifest.sh's (their paths
        turned to this directory): ok, and FAIL when either program or the commit isn't the record's."""
        root = os.path.join(self.t, "root")
        for n in ("bko-holt", "bko-mondo"):
            wr(os.path.join(root, "usr/local/bin", n), f"#!/bin/sh\necho {n} 0.1.0\n", 0o755)
        r = self.run_sh("linux", "3e00", f"MONDO_COMMIT={H40}\n" + self.part("holt_mondo() {", "# Run in the image's root")
                        + f"holt_mondo {root}\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], "commit " + H40)
        self.assertEqual(len(r.stdout.splitlines()), 3)
        rec = os.path.join(root, "usr/lib/backotter/holt-mondo")
        wr(rec, r.stdout.replace("  /usr/local", f"  {root}/usr/local"))
        lines = [x.replace("/usr/lib/backotter/", root + "/usr/lib/backotter/").replace("/usr/local/bin/", root + "/usr/local/bin/")
                 for f in ("checks.sh", "manifest.sh") for x in rd(os.path.join(STICK, "linux", f)).splitlines()
                 if x.startswith(("check bko-mondo ", "mf mondo "))]
        self.assertEqual(len(lines), 2)

        def run():
            s = ('check() { n=$1; shift; if o=$(sh -c "$*" 2>&1); then echo "ok $o"; else echo "FAIL $o"; fi; }\n'
                 'mf() { shift; sh -c "$*"; }\n' + "\n".join(lines) + "\n")
            return subprocess.run([BASH, "-c", s], capture_output=True, text=True,
                                  env=dict(os.environ, PATH=root + "/usr/local/bin:" + os.environ["PATH"])).stdout.splitlines()
        out = run()
        self.assertEqual(out[0], f"ok bko-mondo 0.1.0, with bko-holt from commit {H40}")
        self.assertEqual(out[1], f"{H40} {II.sha256_file(root + '/usr/local/bin/bko-mondo')}")
        for n in ("bko-holt", "bko-mondo"):
            f = os.path.join(root, "usr/local/bin", n)
            was = rd(f)
            wr(f, was + "# another\n", 0o755)
            self.assertTrue(run()[0].startswith("FAIL"), n)
            wr(f, was, 0o755)
        self.assertTrue(run()[0].startswith("ok"))
        wr(rec, rd(rec).replace(H40, "none"))
        self.assertTrue(run()[0].startswith("FAIL"))
        os.remove(rec)
        self.assertTrue(run()[0].startswith("FAIL"))

    def test_the_programs_are_installed_run_and_checked(self):
        self.assertRegex(self.text, r"(?m)^ARCHIVE_PACKAGES=\([^)]*\bbzip2 lzop\b[^)]*\)$")
        run = self.part("check_bins_run() {", "# The dump schemas")
        for x in ("in_root bko-mondo --version", "for a in bzip2 lzop", '== "$(cat "$root/$HOLT_MONDO")"'):
            self.assertIn(x, run)
        checks = rd(os.path.join(STICK, "linux", "checks.sh"))
        for n in ("bko-mondo", "unpackers"):
            self.assertEqual(sum(x.startswith(f"check {n} ") for x in checks.splitlines()), 1, n)

    def test_the_manifest_has_no_key_that_needs_what_isnt_there(self):
        """bin: wants a line in bko-bin.sha256, and tool: and pkg: make the storage panel due."""
        keys = [x.split()[1] for x in rd(os.path.join(STICK, "linux", "manifest.sh")).splitlines() if x.startswith("mf ")]
        self.assertEqual((keys.count("mondo"), keys.count("unpackers")), (1, 1))
        self.assertFalse([k for k in keys if ":" in k and k.split(":")[1] in ("bko-mondo", "bzip2", "lzop")])

    def test_no_other_platforms_files_name_it(self):
        for p in OTHERS:
            for d, _, fs in os.walk(os.path.join(STICK, p)):
                for f in fs:
                    self.assertNotIn(b"bko-mondo", rd(os.path.join(d, f), "rb"), f)
        for f in ("img-one.sh", "make-img-bsd.sh", "marker.py"):
            self.assertNotIn("bko-mondo", rd(os.path.join(STICK, f)), f)


class Inputs(TI.EnvCase):
    """img_inputs.py: Linux's alone; a refresh and a provenance only of the pair."""

    def setUp(self):
        super().setUp()
        self.w = TI.make_world(self.t)
        self.use(self.w)
        self.hb = os.path.join(self.w, "holt-bin", "linux")

    def test_linuxs_alone(self):
        self.assertEqual(II.bins_of("linux")["bko-mondo"], sha("mondo linux\n"))
        before = {p: II.digest(p) for p in II.PLATFORMS}
        TI.mondo_files(self.hb, text="another\n")
        after = {p: II.digest(p) for p in II.PLATFORMS}
        self.assertNotEqual(after["linux"]["bins"]["digest"], before["linux"]["bins"]["digest"])
        self.assertEqual(after["linux"]["base"], before["linux"]["base"])
        for p in OTHERS:
            self.assertEqual(after[p], before[p], p)
            self.assertNotIn("bko-mondo", after[p]["bins"])
            self.assertFalse([r for r in II.swap_rows(p) if "mondo" in r["path"]], p)

    def test_the_pair(self):
        self.assertEqual(II.mondo_pair(), ("cd" * 20, None))
        TI.mondo_files(self.hb, "ef" * 20)
        self.assertIn(f"is of commit {'ef' * 20}, bko-holt beside it of {'cd' * 20}", II.mondo_pair()[1])
        TI.mondo_files(self.hb)
        os.remove(os.path.join(self.hb, "COMMIT"))
        self.assertIn("bko-holt beside it of None", II.mondo_pair()[1])
        wr(os.path.join(self.hb, "bko-mondo"), "older\n")
        self.assertIn("is not the one its bko-mondo.build names", II.mondo_pair()[1])
        os.remove(os.path.join(self.hb, "bko-mondo.build"))
        self.assertIn("bko-mondo.build", II.mondo_pair()[1])
        os.remove(os.path.join(self.hb, "bko-mondo"))
        self.assertIn("which the Linux image carries", II.mondo_pair()[1])


class ImgOne(TF.Linux):
    """img-one.sh linux, whose own text names no bko-mondo: the build and the refresh still stop."""
    locals().update(borrow(TF.Linux))

    def hb(self, *p):
        return os.path.join(self.w, "holt-bin", "linux", *p)

    def test_the_provenance_records_it(self):
        b = self.full()["bins"]
        self.assertEqual((b["bko-mondo"], b["mondo_commit"], b["holt_commit"]), (sha("mondo linux\n"), "cd" * 20, "cd" * 20))

    def test_an_image_of_two_commits_gets_no_provenance(self):
        """The layer's check_bin_files stops such a build (Layer, above; the stub layer here checks
        nothing).  Past it, the image would have no provenance: no round, refresh or img-publish takes it."""
        TI.mondo_files(self.hb(), "ef" * 20)
        r = self.run_one("linux")
        res = rd(self.d("result.txt"))
        self.assertIn("provenance: FAILED", res)
        self.assertIn(f"is of commit {'ef' * 20}, bko-holt beside it of {'cd' * 20}", res + r.stderr)
        self.assertFalse(os.path.exists(self.d("provenance.json")))

    def test_a_refresh_with_the_older_one_stops_before_anything_moves(self):
        self.full()
        wr(self.hb("bko-holt"), "new holt\n", 0o755)
        wr(self.hb("COMMIT"), "ef" * 20 + "\n")
        self.refused_before_the_move("--refresh-from", self.d(), "linux",
                                     why=f"bko-mondo is of commit {'cd' * 20}, bko-holt beside it of {'ef' * 20}")
        TI.mondo_files(self.hb(), "ef" * 20, "new mondo\n")
        r = self.run_one("--refresh-from", self.d(), "linux")
        self.assertEqual(r.returncode, 0, r.stderr + rd(self.d("result.txt")))
        self.assertEqual((self.prov()["bins"]["bko-mondo"], self.prov()["bins"]["mondo_commit"]), (sha("new mondo\n"), "ef" * 20))


class Round(unittest.TestCase):
    """The round's facts and plan, and img-publish."""

    def plan(self, full=(), **over):
        g, rows, _ = TR.fresh_world()
        for h in g:
            g[h]["facts"]["commits"]["linux"].update(over)
        return R.plan_round(g, TR.BUILDERS, "chopin", rows, dict(TR.OPTS, full=set(full)), TR.TODAY, TR.TABLE,
                            ancestor=lambda a, b: True)

    def test_a_linux_build_wants_the_pair(self):
        self.assertIsNone(self.plan(full=["linux"])["refused"])
        for over, say in (({"mondo": B40}, f"holt-bin's bko-mondo is of commit {B40[:12]}, its bko-holt of cccccccccccc"),
                          ({"mondo": None}, "is of commit none"),
                          ({"mondo_bin": False}, "holt-bin has no bko-mondo")):
            with self.subTest(over=over):
                p = self.plan(full=["linux"], **over)
                self.assertTrue(p["refused"].startswith("bko-mondo doesn't go with bko-holt (mondo-unpack.md): linux: "), p["refused"])
                self.assertIn(say, p["refused"])
                # A round that builds no Linux image has no use for it.
                self.assertIsNone(self.plan(full=["netbsd"], **over)["refused"])

    def test_facts(self):
        t = os.path.realpath(tempfile.mkdtemp(prefix="t2-mondo-facts-"))
        self.addCleanup(shutil.rmtree, t, True)
        w = TI.make_world(t)
        env = dict(os.environ, BKO_WORK=w, S=os.path.join(w, "stick"), BKO_IMG_DIR=os.path.join(t, "images"),
                   BKO_DIGEST_CACHE=os.path.join(t, "cache.json"), T2_HOST_ROOT=os.path.join(t, "hr"))
        r = subprocess.run([sys.executable, os.path.join(w, "stick", "img_round_facts.py")], env=env, capture_output=True,
                           text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        f = R.parse_facts(r.stdout)["facts"]
        self.assertEqual((f["commits"]["linux"]["mondo"], f["commits"]["linux"]["mondo_bin"]), ("cd" * 20, True))
        self.assertEqual(f["bin_sizes"]["linux"]["bko-mondo"], len("mondo linux\n"))
        for p in OTHERS:
            self.assertNotIn("mondo_bin", f["commits"][p])
            self.assertNotIn("bko-mondo", f["bin_sizes"][p])


class Publish(TP.Rules):
    """img_publish.py: a Linux image without the pair isn't published."""
    locals().update(borrow(TP.Rules))

    def test_without_the_pair(self):
        for bins, say in (({"bko-mondo": None}, "its provenance records none"),
                          ({"mondo_commit": B40}, "its provenance records commit bbbbbbb, bko-holt's ccccccc"),
                          ({"mondo_commit": None}, "its provenance records commit None")):
            g, rows, _ = TP.publish_world()
            for h in ("cinqcent", "copland"):
                g[h]["facts"]["images"]["linux"]["provenance"]["bins"].update(bins)
            with self.subTest(bins=bins):
                with self.assertRaises(TP.P.Refused) as c:
                    self.choose(g, rows)
                self.assertIn("linux (cinqcent: no bko-mondo of bko-holt's commit in it (" + say, str(c.exception))
                self.assertNotIn("netbsd (", str(c.exception))


if __name__ == "__main__":
    unittest.main()
