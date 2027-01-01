"""BB13's tests (docs/design/bko-backup.md, decision 4, open question 2): bko-backup's bundle.
testvm/holttest1d/build-holt.sh's HOLT_CRATE=backup; stick/img-refresh-backup.sh's backup-bin set and
stick/img-refresh-holt.sh's linux-arm64; stick/backup-tarball.sh's release tarballs; promote-bins.sh
with backup-bin; img_round_facts.py's backup and img_round.py's backup_check; and that bko-backup's
crate is in neither t2's holt CODE nor its watched paths.

No host, no VM, nothing built.  Run from the worktree: python3 -m unittest discover testvm/test2/tests.
"""

import fcntl
import fnmatch
import hashlib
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
BUILD_HOLT = os.path.join(WT, "testvm", "holttest1d", "build-holt.sh")
sys.path.insert(0, T2)
sys.path.insert(0, HERE)

import test_img_inputs as TI  # noqa: E402
import test_img_round as TR  # noqa: E402
import test_round_dist as RD  # noqa: E402
from t2lib import carry, keys  # noqa: E402

R = TR.R
BASH = shutil.which("bash")
LINUX = sys.platform.startswith("linux") and shutil.which("flock")
B40, H40 = "b" * 40, "a" * 40
UNROLL_FIX = "-C llvm-args=-unroll-runtime=false"   # (Rust issue 164297: docs/rust-fault-164297.md)
RUSTIC = "c" * 40 + " (local)\nrustic_core " + "d" * 40 + " (local)\n"
LICENCES = "rustic " + RUSTIC.replace(" (local)", "") + "rust 1.95.0\nlicences: MIT ISC\n\na made-up library 1.0.0 (MIT): 1\n"


def build_note(data, commit=B40, version="0.1.0", flag=" " + UNROLL_FIX):
    """build-holt.sh's NAME.build beside a binary of the bytes DATA."""
    return f"sha256 {sha(data)}\ncommit {commit}\nversion {version}\nrust unknown{flag}\n"

THREE = ("bko-backup", "bko-holt", "rustic-bko")
GET = os.path.join(STICK, "backotter-get.sh")
ELF = {"linux": b"\x7fELF\x02\x01\x01" + b"\0" * 9 + b"\x03\0\x3e\0",
       "linux-arm64": b"\x7fELF\x02\x01\x01" + b"\0" * 9 + b"\x03\0\xb7\0"}
# What the refresh asks each program for (searched for in one this host can't run).
WORDS = {"bko-backup": "", "bko-holt": '"ssh_key","repo_file"', "rustic-bko": "--add-file --read-data-packs-from"}


def rd(path, mode="r"):
    with open(path, mode) as f:
        return f.read()


def wr(path, data, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())
    if mode is not None:
        os.chmod(path, mode)


def sha(data):
    return hashlib.sha256(data if isinstance(data, bytes) else data.encode()).hexdigest()


def program(name, plat, words=None, tag=""):
    return ELF[plat] + f"\n{name} {plat} {tag} {WORDS[name] if words is None else words}\n".encode()


class BuildHolt(unittest.TestCase):
    """build-holt.sh HOLT_CRATE=backup: Linux's alone, a repo-shaped tree, never into a pinned set."""

    def setUp(self):
        self.d = os.path.realpath(tempfile.mkdtemp(prefix="t2-bb13-build-"))
        self.addCleanup(shutil.rmtree, self.d, True)

    def run_bh(self, *args, **env):
        e = dict(os.environ, HOLT_CRATE="backup", HOLT_SRC=WT, HOLT_OUT=os.path.join(self.d, "out"),
                 HOLT_LOGS=os.path.join(self.d, "logs"), TMPDIR=self.d)
        e.pop("T2_HOST_ROOT", None)
        e.update(env)
        return subprocess.run([BASH, BUILD_HOLT] + list(args), capture_output=True, text=True, env=e, timeout=60)

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_linux_only(self):
        for args in (("freebsd",), ("--where", "r1", "netbsd"), ("--reserved", "r1", "haiku")):
            with self.subTest(args=args):
                r = self.run_bh(*args)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn("PLATFORM: linux or linux-arm64 (HOLT_CRATE=backup)", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.d, "out")))

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_a_tree_without_what_it_includes(self):
        src = os.path.join(self.d, "src")
        for f in ("backup/Cargo.toml", "holt/Cargo.toml"):
            wr(os.path.join(src, f), "")
        r = self.run_bh("linux", HOLT_SRC=src)
        self.assertEqual(r.returncode, 1)
        self.assertIn("no " + src + "/stick/config-partition/settings.json", r.stderr)

    def fake_build(self, plat, crate, commit, src=None, readelf="nothing dynamic"):
        """PLAT's build by a cargo that writes a program answering --version, readelf saying READELF of it."""
        rel = {"backup": "backup-target", "holt": "holt-target"}[crate]
        t = {"linux": "x86_64", "linux-arm64": "aarch64"}[plat] + "-unknown-linux-gnu"
        name = {"backup": "bko-backup", "holt": "bko-holt"}[crate]
        b, src = os.path.join(self.d, "bin"), src or os.path.join(self.d, "tree")
        wr(os.path.join(b, "cargo"), f"#!/bin/sh\necho \"$RUSTFLAGS\" >'{self.d}/rustflags'\nmkdir -p '{self.d}/{rel}/{t}/release'\n"
           f"printf '#!/bin/sh\\necho {name} 1.2.3\\n' >'{self.d}/{rel}/{t}/release/{name}'\n"
           f"chmod 755 '{self.d}/{rel}/{t}/release/{name}'\n", 0o755)
        wr(os.path.join(b, "readelf"), f"#!/bin/sh\necho '{readelf}'\n", 0o755)
        wr(os.path.join(b, "uname"), "#!/bin/sh\n[ \"$1\" = -n ] && exec /usr/bin/uname -n\n"
           f"echo {'aarch64' if plat == 'linux-arm64' else 'x86_64'}\n", 0o755)
        for f in ("backup/Cargo.toml", "holt/Cargo.toml", "holt/Cargo.lock", "holt/LICENSE", "holt/src/x.rs",
                  "holt/tests/x.rs", "stick/config-partition/settings.json"):
            wr(os.path.join(src, f), "")
        if commit is not None:
            wr(os.path.join(src, "COMMIT"), commit)
        return self.run_bh(plat, HOLT_CRATE=crate, HOLT_SRC=src if crate == "backup" else os.path.join(src, "holt"),
                           CARGO=os.path.join(b, "cargo"), PATH=b + os.pathsep + os.environ["PATH"])

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_the_build_note(self):
        """bko-backup.build, and linux-arm64's bko-holt.build: the binary's sum, the tree's own COMMIT
        (git archive --add-virtual-file writes it with no newline) and the version."""
        for plat, crate, name in (("linux", "backup", "bko-backup"), ("linux-arm64", "holt", "bko-holt")):
            with self.subTest(plat=plat, crate=crate):
                r = self.fake_build(plat, crate, B40)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                out = os.path.join(self.d, "out")
                self.assertEqual(rd(os.path.join(out, name + ".build")),
                                 build_note(rd(os.path.join(out, name), "rb"), version="1.2.3"))
                self.assertEqual(rd(os.path.join(self.d, "rustflags")), f"-C target-feature=+crt-static {UNROLL_FIX}\n")

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_a_bko_holt_that_is_not_static_does_not_land(self):
        for plat in ("linux", "linux-arm64"):
            for says, why in (("INTERP 0x01", "asks for a program interpreter"), ("0x01 (NEEDED) [libc.so.6]", "needs shared libraries")):
                with self.subTest(plat=plat, says=says):
                    r = self.fake_build(plat, "holt", B40, readelf=says)
                    self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                    self.assertIn(why + ": not static", r.stderr)
                    self.assertEqual(os.listdir(os.path.join(self.d, "out")), [])

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_no_readelf_no_build(self):
        """Said before cargo starts, for bko-holt and bko-rescue as for bko-backup."""
        b = os.path.join(self.d, "few")          # every tool of this PATH but readelf
        os.makedirs(b)
        for p in reversed(os.environ["PATH"].split(os.pathsep)):
            for n in os.listdir(p) if os.path.isdir(p) else ():
                if n != "readelf":
                    if os.path.lexists(os.path.join(b, n)):
                        os.unlink(os.path.join(b, n))
                    os.symlink(os.path.join(p, n), os.path.join(b, n))
        for crate in ("holt", "rescue", "backup"):
            with self.subTest(crate=crate):
                r = self.run_bh("linux", HOLT_CRATE=crate, HOLT_SRC=os.path.join(WT, "holt") if crate == "holt" else WT,
                                CARGO="/bin/false", PATH=b)
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn("build-holt: linux: no readelf (binutils), for bko-" + crate + "'s static check", r.stderr)

    @unittest.skipUnless(LINUX, "needs GNU realpath")
    def test_a_tree_of_no_commit_says_none(self):
        r = self.fake_build("linux", "backup", None)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("no refresh script takes this binary", r.stderr)
        self.assertIn("\ncommit none\n", rd(os.path.join(self.d, "out", "bko-backup.build")))

    def test_a_bad_crate(self):
        r = self.run_bh("linux", HOLT_CRATE="stick")
        self.assertEqual(r.returncode, 2)
        self.assertIn("HOLT_CRATE=stick: holt, rescue, backup or mondo", r.stderr)

    def test_the_tree_holds_every_file_the_crate_includes(self):
        """bko-backup's include_str! outside backup/ and holt/ come from stick/config-partition/,
        which the build's tree takes; the crate depends on ../holt alone."""
        out = set()
        for dp, _, fns in os.walk(os.path.join(WT, "backup", "src")):
            for n in fns:
                for m in re.findall(r'include_(?:str|bytes)!\("([^"]+)"\)', rd(os.path.join(dp, n))) if n.endswith(".rs") else ():
                    out.add(os.path.relpath(os.path.normpath(os.path.join(dp, m)), WT))
        self.assertTrue(out)
        self.assertEqual([p for p in out if not p.startswith(("backup/", "holt/", "stick/config-partition/"))], [])
        deps = re.search(r"(?ms)^\[dependencies\]\n(.*?)^\[", rd(os.path.join(WT, "backup", "Cargo.toml"))).group(1)
        self.assertEqual(deps.split("\n")[0], 'bko-holt = { path = "../holt" }')
        self.assertIn("stick/config-partition)", rd(BUILD_HOLT))

    def test_built_as_bko_holt_is(self):
        """The same release profile, and the same +crt-static."""
        prof = [re.search(r"(?ms)^\[profile\.release\]\n((?:\w[^\n]*\n)+)", rd(os.path.join(WT, c, "Cargo.toml"))).group(1)
                for c in ("holt", "backup")]
        self.assertEqual(sorted(prof[0].split("\n")), sorted(prof[1].split("\n")))
        self.assertIn("lto = true", prof[1])
        self.assertEqual(rd(BUILD_HOLT).count('RUSTFLAGS="-C target-feature=+crt-static $UNROLL_FIX"'), 2)


class Untouched(unittest.TestCase):
    """bko-backup lives outside holt/ so that its commits make no HoltTest2 cell due (decision 2)."""

    PATHS = ["backup/src/main.rs", "backup/Cargo.toml", "backup/Cargo.lock", "backup/tests/run_whole.rs",
             "stick/backup-package.sh", "stick/backup-package-install.sh", "stick/backup-package-remove.sh",
             "stick/backup-package-licence.txt", "stick/licences.py", "stick/licences-rustic.txt", "stick/licences-other.txt"]

    def test_not_in_holts_code(self):
        self.assertEqual(carry.holt_code_paths(self.PATHS + ["holt/src/main.rs"]), ["holt/src/main.rs"])
        self.assertEqual(keys.holt_code_paths(self.PATHS + ["holt/src/main.rs"]), ["holt/src/main.rs"])

    def test_in_no_familys_watched_paths(self):
        pol = json.loads(rd(os.path.join(T2, "classes.json")))
        watch = next(v["watch"] for v in [pol] + [x for x in pol.values() if isinstance(x, dict)] if "watch" in v)
        for fam, globs in watch.items():
            for p in self.PATHS + ["stick/img-refresh-backup.sh", "stick/backup-tarball.sh"]:
                self.assertFalse([g for g in globs if fnmatch.fnmatch(p, g)], f"{fam}: {p}")


class SetCase(unittest.TestCase):
    """A host's holt-bin, bko-bin and bko-backup builds, both architectures'."""

    PLATS = ("linux", "linux-arm64")

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-bb13-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w = os.path.join(self.t, "w")
        self.src = os.path.join(self.t, "build")
        self.kb = os.path.join(self.w, "backup-bin")
        for p in self.PLATS:
            self.built(p)
            wr(os.path.join(self.w, "holt-bin", p, "bko-holt"), program("bko-holt", p), 0o755)
            wr(os.path.join(self.w, "holt-bin", p, "COMMIT"), H40 + "\n")
            wr(os.path.join(self.w, "bko-bin", p, "rustic-bko"), program("rustic-bko", p), 0o755)
            wr(os.path.join(self.w, "bko-bin", p, "rustic-commit"), RUSTIC)
        self.seal()
        os.makedirs(os.path.join(self.w, "images"))
        # (No program here is run: this host is of neither architecture.)
        self.bin = os.path.join(self.t, "bin")
        wr(os.path.join(self.bin, "uname"), "#!/bin/sh\necho sparc64\n", 0o755)
        self.licences = os.path.join(self.t, "licences-rustic.txt")
        wr(self.licences, LICENCES)

    def built(self, p, commit=B40, tag=""):
        """build-holt.sh's bko-backup for P, of COMMIT."""
        wr(os.path.join(self.src, p, "bko-backup"), program("bko-backup", p, tag=tag), 0o755)
        wr(os.path.join(self.src, p, "bko-backup.build"), build_note(program("bko-backup", p, tag=tag), commit))

    def seal(self):
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "".join(
            f"{sha(rd(os.path.join(self.w, 'holt-bin', p, 'bko-holt'), 'rb'))}  {p}/bko-holt\n" for p in self.PLATS))
        # (build-round.sh's form: ./linux/NAME at the top, and linux-arm64's own.)
        x = {p: sha(rd(os.path.join(self.w, "bko-bin", p, "rustic-bko"), "rb")) for p in self.PLATS}
        wr(os.path.join(self.w, "bko-bin", "SHA256SUMS"), f"{x['linux']}  ./linux/rustic-bko\n")
        wr(os.path.join(self.w, "bko-bin", "linux-arm64", "SHA256SUMS"), f"{x['linux-arm64']}  ./rustic-bko\n")

    def env(self, **over):
        e = dict(os.environ, BKO_WORK=self.w, BACKUP_BUILD=self.src, PATH=self.bin + os.pathsep + os.environ["PATH"],
                 LICENCES_RUSTIC=self.licences, PACKAGE_GPL3=os.path.join(os.path.dirname(STICK), "LICENSE"))
        for k in ("BACKUP_BIN", "HOLT_BIN", "BKO_BIN", "BKO_IMG_DIR", "T2_HOST_ROOT", "SOURCE_DATE_EPOCH", "BKO_ALLOW_NO_UNROLL_FIX"):
            e.pop(k, None)
        e.update(over)
        return e

    def refresh(self, *plats, commit=B40, **over):
        return subprocess.run([BASH, os.path.join(STICK, "img-refresh-backup.sh"), commit] + list(plats),
                              env=self.env(**over), capture_output=True, text=True, timeout=120)

    def refused(self, r, *texts):
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        for t in texts:
            self.assertIn(t, r.stderr)
        self.assertFalse(os.path.exists(self.kb))


@unittest.skipUnless(LINUX, "needs flock, GNU stat and sha256sum")
class Refresh(SetCase):
    def test_both_architectures(self):
        r = self.refresh()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(sorted(os.listdir(self.kb)), ["SHA256SUMS", "linux-amd64", "linux-arm64"])
        lines = []
        for a, p in (("linux-amd64", "linux"), ("linux-arm64", "linux-arm64")):
            d = os.path.join(self.kb, a)
            self.assertEqual(sorted(os.listdir(d)), sorted(THREE + ("COMMIT", "HOLT_COMMIT", "VERSION", "rustic-commit")
                                                           + (("SHA256SUMS",) if p == "linux-arm64" else ())))
            self.assertEqual([rd(os.path.join(d, n)) for n in ("COMMIT", "HOLT_COMMIT", "VERSION", "rustic-commit")],
                             [B40 + "\n", H40 + "\n", "0.1.0\n", RUSTIC])
            for n in THREE:
                self.assertEqual(rd(os.path.join(d, n), "rb"), program(n, p))
                self.assertEqual(os.stat(os.path.join(d, n)).st_mode & 0o777, 0o755)
                lines.append(f"{sha(program(n, p))}  {a}/{n}\n")
        self.assertEqual(rd(os.path.join(self.kb, "SHA256SUMS")), "".join(lines))
        # An arm64 host's share stands alone: its own sums, names plain (setup's find reads them).
        self.assertEqual(rd(os.path.join(self.kb, "linux-arm64", "SHA256SUMS")),
                         "".join(f"{sha(program(n, 'linux-arm64'))}  {n}\n" for n in THREE))
        self.assertNotIn("note:", r.stderr)
        # Never inside holt-bin, which is as it was.
        self.assertEqual(sorted(os.listdir(os.path.join(self.w, "holt-bin"))), ["SHA256SUMS", "linux", "linux-arm64"])

    def test_a_build_without_the_flag_of_164297_refuses(self):
        data, note = program("bko-backup", "linux"), os.path.join(self.src, "linux", "bko-backup.build")
        for text in (build_note(data, flag=""), "".join(build_note(data).splitlines(True)[:3])):   # (no rust line: an older script's)
            wr(note, text)
            self.refused(self.refresh(), "linux/bko-backup's record names no -unroll-runtime=false", "Rust issue 164297")
        r = self.refresh(BKO_ALLOW_NO_UNROLL_FIX="1")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("linux/bko-backup is without the flag against Rust issue 164297: taken anyway", r.stderr)

    def test_one_architecture_keeps_the_others_lines(self):
        self.assertEqual(self.refresh().returncode, 0)
        self.built("linux", "c" * 40, "new")
        r = self.refresh("linux", commit="c" * 40)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("two rounds' bundles in one set", r.stderr)
        self.assertIn("isn't one round's bundle yet", r.stderr)
        self.assertEqual(rd(os.path.join(self.kb, "linux-amd64", "COMMIT")), "c" * 40 + "\n")
        self.assertEqual(rd(os.path.join(self.kb, "linux-arm64", "COMMIT")), B40 + "\n")
        s = rd(os.path.join(self.kb, "SHA256SUMS"))
        self.assertEqual(s.count("\n"), 6)
        self.assertIn(sha(program("bko-backup", "linux", tag="new")) + "  linux-amd64/bko-backup\n", s)

    def test_the_other_architecture_is_checked_not_sealed_anew(self):
        self.assertEqual(self.refresh().returncode, 0)
        sums = rd(os.path.join(self.kb, "SHA256SUMS"))
        bad = os.path.join(self.kb, "linux-arm64", "bko-backup")
        wr(bad, program("bko-backup", "linux-arm64", tag="damaged"), 0o755)
        r = self.refresh("linux")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("linux-arm64, which this run leaves as it is, doesn't check", r.stderr)
        self.assertEqual(rd(os.path.join(self.kb, "SHA256SUMS")), sums)
        # A line lost, or no sums at all (a refresh cut short): neither is sealed.
        wr(bad, program("bko-backup", "linux-arm64"), 0o755)
        wr(os.path.join(self.kb, "SHA256SUMS"), "".join(x for x in sums.splitlines(True) if "arm64/bko-backup" not in x))
        self.assertEqual(self.refresh("linux").returncode, 2)
        os.remove(os.path.join(self.kb, "SHA256SUMS"))
        self.assertEqual(self.refresh("linux").returncode, 2)
        self.assertFalse(os.path.exists(os.path.join(self.kb, "SHA256SUMS")))
        # Both refreshed: whole again.
        self.assertEqual(self.refresh().returncode, 0)
        self.assertEqual(rd(os.path.join(self.kb, "SHA256SUMS")), sums)

    def test_a_failed_platform_leaves_the_set_unsealed(self):
        self.assertEqual(self.refresh().returncode, 0)
        # (cp fails for linux-arm64's alone.)
        wr(os.path.join(self.bin, "cp"), "#!/bin/sh\ncase \"$*\" in *linux-arm64/bko-backup*) exit 1 ;; esac\n"
           f"exec {shutil.which('cp')} \"$@\"\n", 0o755)
        r = self.refresh()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("linux-arm64: not refreshed", r.stderr)
        self.assertIn("has no SHA256SUMS now", r.stderr)
        self.assertFalse(os.path.exists(os.path.join(self.kb, "SHA256SUMS")))
        self.assertTrue(os.path.exists(os.path.join(self.kb, "linux-arm64", "bko-backup")))

    def test_a_build_of_another_commit_refuses(self):
        self.built("linux-arm64", "e" * 40)
        self.refused(self.refresh(), "linux-arm64/bko-backup was built from commit " + "e" * 40)
        self.built("linux-arm64", "none")
        self.refused(self.refresh(), "was built from commit none")
        self.built("linux-arm64")
        wr(os.path.join(self.src, "linux-arm64", "bko-backup"), program("bko-backup", "linux-arm64", tag="older"), 0o755)
        self.refused(self.refresh(), "bko-backup.build says")
        os.remove(os.path.join(self.src, "linux-arm64", "bko-backup.build"))
        self.refused(self.refresh(), "bko-backup.build (build-holt.sh")

    def test_two_rounds_sources_refuse(self):
        wr(os.path.join(self.w, "holt-bin", "linux-arm64", "COMMIT"), "e" * 40 + "\n")
        self.refused(self.refresh(), "refresh both from one commit")
        wr(os.path.join(self.w, "holt-bin", "linux-arm64", "COMMIT"), H40 + "\n")
        wr(os.path.join(self.w, "bko-bin", "linux-arm64", "rustic-commit"), RUSTIC.replace("d", "e"))
        self.refused(self.refresh(), "bko-bin is two rounds'")

    def test_a_missing_source_refuses(self):
        os.remove(os.path.join(self.w, "holt-bin", "linux-arm64", "bko-holt"))
        self.refused(self.refresh(), "holt-bin/linux-arm64/bko-holt")
        self.assertEqual(self.refresh("linux").returncode, 0)

    def test_the_sets_sums_are_checked(self):
        wr(os.path.join(self.w, "bko-bin", "linux-arm64", "rustic-bko"), program("rustic-bko", "linux-arm64", tag="other"), 0o755)
        self.refused(self.refresh(), "bko-bin/linux-arm64/rustic-bko is", "its SHA256SUMS says")
        os.remove(os.path.join(self.w, "holt-bin", "SHA256SUMS"))
        self.refused(self.refresh("linux"), "has no line in")

    def test_no_holt_commit_refuses(self):
        os.remove(os.path.join(self.w, "holt-bin", "linux", "COMMIT"))
        self.refused(self.refresh("linux"), "holt-bin/linux has no COMMIT")

    def test_too_old_a_bko_holt_or_rustic_bko_refuses(self):
        wr(os.path.join(self.w, "holt-bin", "linux", "bko-holt"), program("bko-holt", "linux", '"ssh_key"'), 0o755)
        self.seal()
        self.refused(self.refresh(), "lists no repo_file", "ea96aaaa")
        self.assertEqual(self.refresh("linux-arm64").returncode, 0)
        shutil.rmtree(self.kb)
        wr(os.path.join(self.w, "bko-bin", "linux-arm64", "rustic-bko"),
           program("rustic-bko", "linux-arm64", "--add-file --read-data-new"), 0o755)
        self.seal()
        self.refused(self.refresh("linux-arm64"), "no check --read-data-packs-from", "0.12.0+backotter.10")

    def test_the_wrong_machine_refuses(self):
        wr(os.path.join(self.src, "linux-arm64", "bko-backup"), program("bko-backup", "linux"), 0o755)
        wr(os.path.join(self.src, "linux-arm64", "bko-backup.build"), build_note(program("bko-backup", "linux")))
        self.refused(self.refresh("linux-arm64"), "isn't a 64-bit ELF of linux-arm64's machine")

    def test_a_program_of_this_machine_is_run(self):
        wr(os.path.join(self.bin, "uname"), "#!/bin/sh\necho x86_64\n", 0o755)
        # (An ELF header and no program: it can't answer, so it isn't taken for one that can.)
        self.refused(self.refresh("linux"), "lists no repo_file")

    def test_a_round_holding_the_host_refuses_the_real_set_alone(self):
        stage = os.path.join(self.t, "stage")
        with open(os.path.join(self.w, "images", ".round.lock"), "w") as f:
            f.write("r8 mac 1\n")
            f.flush()
            fcntl.flock(f, fcntl.LOCK_EX)
            self.refused(self.refresh(), "image round r8 mac 1 holds this host")
            r = self.refresh(BACKUP_BIN=stage)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"(a staging set, {stage})", r.stdout)
        self.assertTrue(os.path.exists(os.path.join(stage, "SHA256SUMS")))

    def test_never_inside_another_set(self):
        for d in ("holt-bin", "holt-bin/backup", "bko-bin/linux"):
            with self.subTest(d=d):
                self.refused(self.refresh(BACKUP_BIN=os.path.join(self.w, d)), "backup-bin is a set of its own")
        os.symlink(os.path.join(self.w, "holt-bin"), os.path.join(self.t, "link"))
        self.refused(self.refresh(BACKUP_BIN=os.path.join(self.t, "link", "x")), "backup-bin is a set of its own")

    def test_a_tests_root_never_writes_the_real_set(self):
        self.refused(self.refresh(T2_HOST_ROOT=os.path.join(self.t, "hr"), BACKUP_BIN="/home/m/backotter-work/backup-bin"),
                     "is the real set")

    def test_a_refresh_cut_shorts_leftovers_go(self):
        for n in (".linux-amd64.new.1", ".linux-arm64.old.2"):
            wr(os.path.join(self.kb, n, "bko-backup"), "x")
        self.assertEqual(self.refresh().returncode, 0)
        self.assertEqual(sorted(os.listdir(self.kb)), ["SHA256SUMS", "linux-amd64", "linux-arm64"])

    def test_bad_usage(self):
        self.refused(self.refresh(commit="abc"), "COMMIT: 40 hex")
        self.refused(self.refresh("freebsd"), "PLATFORM: one of linux linux-arm64")
        wr(os.path.join(self.src, "linux", "bko-backup.build"), build_note(program("bko-backup", "linux"), version="x"))
        self.refused(self.refresh("linux"), "bko-backup.build's version is 'x'")


@unittest.skipUnless(LINUX, "needs flock, GNU tar and sha256sum")
class Tarball(SetCase):
    NAME = "backotter-backup-0.1.0-linux-%s"
    FROM = ("COMMIT", "HOLT_COMMIT", "rustic-commit", "VERSION")

    def setUp(self):
        super().setUp()
        self.assertEqual(self.refresh().returncode, 0)
        self.out = os.path.join(self.t, "rel")

    def tarball(self, *args, **over):
        return subprocess.run([BASH, os.path.join(STICK, "backup-tarball.sh"), "--out", self.out] + list(args),
                              env=self.env(**over), capture_output=True, text=True, timeout=120)

    def test_one_tarball_an_architecture(self):
        r = self.tarball()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        names = [self.NAME % a + ".tar" for a in ("amd64", "arm64")]
        self.assertEqual(sorted(os.listdir(self.out)), ["SHA256SUMS"] + names)
        self.assertEqual(rd(os.path.join(self.out, "SHA256SUMS")),
                         "".join(f"{sha(rd(os.path.join(self.out, n), 'rb'))}  {n}\n" for n in names))
        for a, p in (("amd64", "linux"), ("arm64", "linux-arm64")):
            top = self.NAME % a
            with tarfile.open(os.path.join(self.out, top + ".tar")) as t:
                ms = {m.name: m for m in t.getmembers()}
                self.assertEqual(sorted(ms), sorted([top, f"{top}/SHA256SUMS", f"{top}/LICENCES.txt", f"{top}/linux-{a}"]
                                                    + [f"{top}/linux-{a}/{n}" for n in (*THREE, "backotter-get", *self.FROM)]))
                self.assertEqual({(m.uid, m.gid, m.mtime) for m in ms.values()}, {(0, 0, 1767225600)})
                self.assertEqual({ms[f"{top}/linux-{a}/{n}"].mode for n in (*THREE, "backotter-get")}, {0o755})
                self.assertEqual([ms[f"{top}/{n}"].mode for n in ("SHA256SUMS", "LICENCES.txt")], [0o644] * 2)
                text = t.extractfile(f"{top}/LICENCES.txt").read()
                self.assertEqual(text.decode(), "".join(rd(os.path.join(STICK, n)) for n in ("backup-package-licence.txt", "licences-other.txt"))
                                 + LICENCES + rd(os.path.join(os.path.dirname(STICK), "LICENSE")))
                # The set's form, which setup's install.rs reads one folder up; only this ARCH's lines,
                # then the script, which isn't in the set, what the three were built from, and the licences.
                src = (B40 + "\n", H40 + "\n", RUSTIC.replace(" (local)", ""), "0.1.0\n")
                self.assertEqual(t.extractfile(f"{top}/SHA256SUMS").read().decode(),
                                 "".join(f"{sha(program(n, p))}  linux-{a}/{n}\n" for n in THREE)
                                 + f"{sha(rd(GET, 'rb'))}  linux-{a}/backotter-get\n"
                                 + "".join(f"{sha(x)}  linux-{a}/{n}\n" for n, x in zip(self.FROM, src)) + f"{sha(text)}  LICENCES.txt\n")
                self.assertEqual(t.extractfile(f"{top}/linux-{a}/backotter-get").read(), rd(GET, "rb"))
                self.assertEqual([t.extractfile(f"{top}/linux-{a}/{n}").read().decode() for n in self.FROM], list(src))

    def test_the_same_set_gives_the_same_bytes(self):
        self.assertEqual(self.tarball("amd64").returncode, 0)
        p = os.path.join(self.out, self.NAME % "amd64" + ".tar")
        a = rd(p, "rb")
        os.utime(os.path.join(self.kb, "linux-amd64", "bko-holt"), (1, 1))
        self.assertEqual(self.tarball("amd64").returncode, 0)
        self.assertEqual(rd(p, "rb"), a)

    def test_a_name_keeps_its_bytes(self):
        self.assertEqual(self.tarball().returncode, 0)
        p = os.path.join(self.out, self.NAME % "amd64" + ".tar")
        a = rd(p, "rb")
        self.built("linux", tag="new")
        self.assertEqual(self.refresh("linux").returncode, 0)
        sums = rd(os.path.join(self.out, "SHA256SUMS"))
        r = self.tarball()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("is there with other bytes", r.stderr)
        self.assertEqual(rd(p, "rb"), a)
        self.assertEqual(rd(os.path.join(self.out, "SHA256SUMS")), sums)
        self.assertEqual(self.tarball("--replace").returncode, 0)
        self.assertNotEqual(rd(p, "rb"), a)
        self.assertEqual(subprocess.run(["sha256sum", "-c", "--quiet", "SHA256SUMS"], cwd=self.out).returncode, 0)

    def test_a_published_tarball_gets_no_new_sum(self):
        self.assertEqual(self.tarball().returncode, 0)
        arm, sums = os.path.join(self.out, self.NAME % "arm64" + ".tar"), os.path.join(self.out, "SHA256SUMS")
        good, lines = rd(arm, "rb"), rd(sums)
        wr(arm, good + b"x")
        for args in (("amd64",), ("arm64",), ()):
            with self.subTest(args=args):
                r = self.tarball(*args)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn("damaged or replaced", r.stderr)
                self.assertEqual(rd(sums), lines)
        # --replace makes that one again; another's damage still refuses.
        self.assertIn("damaged or replaced", self.tarball("--replace", "amd64").stderr)
        self.assertEqual(self.tarball("--replace", "arm64").returncode, 0)
        self.assertEqual((rd(arm, "rb"), rd(sums)), (good, lines))
        # Gone, or with no line.
        os.rename(arm, arm + ".away")
        self.assertIn("is in its SHA256SUMS and not there", self.tarball("amd64").stderr)
        os.rename(arm + ".away", arm)
        wr(sums, "".join(x for x in lines.splitlines(True) if "arm64" not in x))
        self.assertIn("has no line in", self.tarball("amd64").stderr)
        # (Its own bytes made again, a run cut short before its line: the line comes.)
        self.assertEqual(self.tarball("arm64").returncode, 0)
        self.assertEqual(rd(sums), lines)
        self.assertEqual(sorted(os.listdir(self.out)), ["SHA256SUMS"] + [self.NAME % a + ".tar" for a in ("amd64", "arm64")])

    def test_only_the_rounds_own_bundle_is_released(self):
        hb = os.path.join(self.w, "holt-bin", "linux", "bko-holt")
        was = rd(hb, "rb")
        wr(hb, was + b"later", 0o755)
        r = self.tarball()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("linux-amd64/bko-holt isn't", r.stderr)
        os.remove(hb)
        self.assertIn("the set it came from was replaced", self.tarball().stderr)
        wr(hb, was, 0o755)
        wr(os.path.join(self.kb, "linux-arm64", "COMMIT"), "e" * 40 + "\n")
        self.assertIn("two rounds' bundles in one set", self.tarball("amd64").stderr)
        self.assertFalse(os.path.exists(self.out))

    def test_a_staging_sets_tarballs_say_so(self):
        stage = os.path.join(self.t, "stage")
        self.assertEqual(self.refresh(BACKUP_BIN=stage).returncode, 0)
        wr(os.path.join(self.w, "holt-bin", "linux", "bko-holt"), "later", 0o755)   # (not compared)
        r = self.tarball("--set", stage)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(sorted(os.listdir(self.out)),
                         ["SHA256SUMS"] + [f"backotter-backup-0.1.0-staging-linux-{a}.tar" for a in ("amd64", "arm64")])
        r = subprocess.run([BASH, os.path.join(STICK, "backup-tarball.sh"), "--set", stage], env=self.env(),
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 2)
        self.assertIn("say --out DIR", r.stderr)
        self.assertIn("is the releases' folder",
                      self.tarball("--set", stage, "--out", os.path.join(self.w, "backup-release")).stderr)

    def test_too_old_a_program_isnt_released(self):
        d = os.path.join(self.kb, "linux-amd64")
        for n, words, say in (("bko-holt", '"ssh_key"', "has no repo_file"), ("rustic-bko", "--add-file", "--read-data-packs-from")):
            with self.subTest(n=n):
                old = program(n, "linux", words)
                wr(os.path.join(d, n), old, 0o755)
                wr(os.path.join(self.w, "holt-bin" if n == "bko-holt" else "bko-bin", "linux", n), old, 0o755)
                s = rd(os.path.join(self.kb, "SHA256SUMS")).splitlines()
                wr(os.path.join(self.kb, "SHA256SUMS"), "".join(
                    (f"{sha(old)}  linux-amd64/{n}" if x.endswith(f"linux-amd64/{n}") else x) + "\n" for x in s))
                self.assertIn(say, self.tarball().stderr)
                self.setUp()
                d = os.path.join(self.kb, "linux-amd64")

    def test_licences_of_another_rustic_bko(self):
        for text in (None, "", LICENCES.replace("c" * 40, "e" * 40), LICENCES.replace("d" * 40, "e" * 40), "\n" + LICENCES):
            with self.subTest(text=text):
                os.remove(self.licences) if text is None else wr(self.licences, text)
                r = self.tarball()
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn(f"{self.licences} isn't of this set's rustic-bko.", r.stderr)
                self.assertIn(f"  stick/licences.py make --rustic REPO --rev {'c' * 40} --out stick/licences-rustic.txt\n", r.stderr)
                self.assertFalse(os.path.exists(self.out))

    def test_another_gpl(self):
        for p in (self.licences, self.t + "/none"):
            r = self.tarball(PACKAGE_GPL3=p)
            self.assertEqual((r.returncode, "isn't the GPL's text" in r.stderr), (2, True), r.stderr)

    def test_an_unsealed_or_changed_set_refuses(self):
        wr(os.path.join(self.kb, "linux-arm64", "bko-holt"), "x", 0o755)
        r = self.tarball()
        self.assertEqual(r.returncode, 2)
        self.assertIn("SHA256SUMS doesn't check", r.stderr)
        os.remove(os.path.join(self.kb, "SHA256SUMS"))
        r = self.tarball()
        self.assertEqual(r.returncode, 2)
        self.assertIn("has no SHA256SUMS", r.stderr)
        self.assertFalse(os.path.exists(self.out))

    def test_the_script_it_takes(self):
        """backotter-get.sh beside backup-tarball.sh: a changed one is other bytes for a name; one that
        holds a release's list, that sh can't read, or that isn't there makes no tarball."""
        d = os.path.join(self.t, "stick")
        os.mkdir(d)
        for n in ("backup-tarball.sh", "backup-package.sh", "backup-set.sh", "backup-package-licence.txt", "licences-other.txt"):
            shutil.copy(os.path.join(STICK, n), d)
        begin, end = "# RELEASE LINES: begin (x)\nrelease_lines() {\n    cat <<'END_RELEASE'\n", "END_RELEASE\n}\n# RELEASE LINES: end\n"

        def tarball(script, *args):
            p = os.path.join(d, "backotter-get.sh")
            if script is None:
                os.remove(p)
            else:
                wr(p, script)
            return subprocess.run([BASH, os.path.join(d, "backup-tarball.sh"), "--out", self.out, *args], env=self.env(),
                                  capture_output=True, text=True, timeout=120)
        for script, say in (("#!/bin/sh\n" + begin + "release 1 0.3.0 2027-01-15T10:00:00Z\n" + end, "nothing in it"),
                            ("#!/bin/sh\n" + (begin + end) * 2, "one block of release lines"), ("#!/bin/sh\n", "one block of release lines"),
                            ("#!/bin/sh\n" + begin + end + "if\n", "sh can't read"), (None, "no backotter-get.sh beside")):
            with self.subTest(say=say, script=script):
                r = tarball(script, "amd64")
                self.assertEqual((r.returncode, say in r.stderr), (2, True), r.stdout + r.stderr)
                self.assertFalse(os.path.exists(self.out))
        good = "#!/bin/sh\n" + begin + end
        for script, args, rc in ((good, (), 0), (good + "# newer\n", (), 2), (good + "# newer\n", ("--replace",), 0)):
            r = tarball(script, *args, "amd64")
            self.assertEqual(r.returncode, rc, r.stdout + r.stderr)

    def test_bad_usage(self):
        self.assertIn("ARCH: amd64 or arm64", self.tarball("riscv64").stderr)
        self.assertIn("no " + self.t + "/none", self.tarball("--set", self.t + "/none").stderr)


@unittest.skipUnless(LINUX, "needs flock, GNU stat and sha256sum")
class RefreshHoltArm64(unittest.TestCase):
    """img-refresh-holt.sh linux-arm64: only when named, a line in the set's SHA256SUMS and one of
    its own; the default stays the images' seven."""

    CODE = "c" * 64

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-bb13-holt-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.w, self.hr = os.path.join(self.t, "w"), os.path.join(self.t, "hr")
        self.src = os.path.join(self.hr, "holt-bin", self.CODE)
        wr(os.path.join(self.src, "linux-arm64", "bko-holt"), "linux-arm64/bko-holt\n", 0o755)
        # HoltTest2's builds, with its notes on them.
        self.builds = []
        self.built("bko-holt", "netbsd/bko-holt")
        self.note = os.path.join(self.src, "linux-arm64", "bko-holt.build")
        wr(self.note, build_note("linux-arm64/bko-holt\n", H40))
        # bko-mondo's builds, which either Linux folder takes along.
        self.mb = os.path.join(self.t, "mondo")
        for p in ("linux", "linux-arm64"):
            self.mondo(p)

    def mondo(self, p, commit=H40):
        wr(os.path.join(self.mb, p, "bko-mondo"), f"{p}/bko-mondo\n", 0o755)
        wr(os.path.join(self.mb, p, "bko-mondo.build"), build_note(f"{p}/bko-mondo\n", commit))

    def built(self, *rels):
        self.builds += rels
        for rel in rels:
            wr(os.path.join(self.src, rel), rel + "\n", 0o755)
        wr(os.path.join(self.src, "SHA256SUMS"), "".join(f"{sha(rel + chr(10))}  {rel}\n" for rel in self.builds))
        wr(os.path.join(self.src, "BUILD-INFO"), f"bko-holt code {self.CODE} (holt {H40[:7]}), HoltTest2's builds\n" +
           "".join(f"sha256 {sha(rel + chr(10))} {rel} rustc 1.95.0 {UNROLL_FIX} host x\n" for rel in self.builds))

    def run_it(self, *plats):
        return subprocess.run([BASH, os.path.join(STICK, "img-refresh-holt.sh"), H40, self.CODE] + list(plats),
                              env=dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=self.hr, MONDO_BUILD=self.mb),
                              capture_output=True, text=True)

    def test_named(self):
        r = self.run_it("linux", "linux-arm64")
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.w, "holt-bin")
        self.assertEqual(rd(os.path.join(d, "SHA256SUMS")),
                         "".join(f"{sha((n if (p, n) == ('linux', 'bko-holt') else f'{p}/{n}') + chr(10))}  {p}/{n}\n"
                                 for p in ("linux", "linux-arm64") for n in ("bko-holt", "bko-mondo")))
        self.assertEqual(rd(os.path.join(d, "linux-arm64", "SHA256SUMS")),
                         f"{sha(H40 + chr(10))}  ./COMMIT\n{sha('linux-arm64/bko-holt' + chr(10))}  ./bko-holt\n"
                         f"{sha('linux-arm64/bko-mondo' + chr(10))}  ./bko-mondo\n"
                         f"{sha(rd(os.path.join(d, 'linux-arm64', 'holt-mondo')))}  ./holt-mondo\n")
        self.assertEqual(rd(os.path.join(d, "linux-arm64", "holt-mondo")),
                         f"commit {H40}\n{sha('linux-arm64/bko-holt' + chr(10))}  /usr/local/bin/bko-holt\n"
                         f"{sha('linux-arm64/bko-mondo' + chr(10))}  /usr/local/bin/bko-mondo\n")
        self.assertEqual(sorted(os.listdir(os.path.join(d, "linux"))), ["COMMIT", "bko-holt", "bko-mondo", "holt-mondo"])
        # A later refresh of the others keeps its line.
        self.assertEqual(self.run_it("netbsd").returncode, 0)
        self.assertIn("  linux-arm64/bko-holt\n", rd(os.path.join(d, "SHA256SUMS")))

    def test_a_binary_of_unknown_source_refuses(self):
        for note, say in ((None, "bko-holt.build: HoltTest2 doesn't build linux-arm64's"),
                          (build_note("another", H40), "bko-holt.build says"),
                          (build_note("linux-arm64/bko-holt\n", B40), "was built from commit " + B40),
                          (build_note("linux-arm64/bko-holt\n", H40, flag=""), "names no -unroll-runtime=false")):
            with self.subTest(say=say):
                os.remove(self.note) if note is None else wr(self.note, note)
                r = self.run_it("linux", "linux-arm64")
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn(say, r.stderr)
                self.assertFalse(os.path.exists(os.path.join(self.w, "holt-bin")))

    def test_not_by_default(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 2)
        self.assertIn("/freebsd/bko-holt", r.stderr)
        self.built(*(f"{p}/bko-holt" for p in ("dragonfly", "freebsd", "openbsd", "illumos", "haiku")))
        self.assertEqual(self.run_it().returncode, 0)
        self.assertFalse(os.path.exists(os.path.join(self.w, "holt-bin", "linux-arm64")))

    def test_alone_it_needs_none_of_holttest2s_notes(self):
        for n in ("SHA256SUMS", "BUILD-INFO"):
            os.remove(os.path.join(self.src, n))
        r = self.run_it("linux-arm64")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(sorted(os.listdir(os.path.join(self.w, "holt-bin"))), ["SHA256SUMS", "linux-arm64"])
        r = self.run_it("linux", "linux-arm64")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("nothing to check the builds against", r.stderr)


@unittest.skipUnless(LINUX and RD.REAL_RSYNC, "needs flock, GNU cp and rsync")
class BinInstall(unittest.TestCase):
    """stick/bko-bin-install.sh: a round's bin as bko-bin, under the image builds' locks."""

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-bb13-bin-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.r, self.bb = os.path.join(self.t, "roundrel19", "bin"), os.path.join(self.t, "bko-bin")
        os.makedirs(os.path.join(self.t, "images"))
        self.fill(self.r, "new", ("linux", "netbsd"))
        self.fill(self.r, "new", ("linux-arm64",), own=True)
        wr(os.path.join(self.r, "build-chopin.tsv"), "x\n")
        self.fill(self.bb, "old", ("linux", "haiku"))
        wr(os.path.join(self.bb, "BUILD-INFO"), "bko-bin set from round rel18\n")
        self.prev = os.path.join(self.t, "bko-bin.prev-" + subprocess.run(
            ["date", "+%Y%m%d"], capture_output=True, text=True).stdout.strip())

    @staticmethod
    def fill(d, tag, plats, own=False):
        sums = {}
        for p in plats:
            for n in ("restic-bko", "rustic-bko", "rustic-commit"):
                text = f"{n} {p} {tag}\n" + (UNROLL_FIX + "\n" if n == "rustic-commit" else "")
                wr(os.path.join(d, p, n), text, 0o755)
                sums[f"./{n}" if own else f"./{p}/{n}"] = sha(text)
        wr(os.path.join(d, plats[0], "SHA256SUMS") if own else os.path.join(d, "SHA256SUMS"),
           "".join(f"{s}  {n}\n" for n, s in sorted(sums.items())))

    def tree(self, d):
        return {os.path.relpath(os.path.join(p, f), d): rd(os.path.join(p, f)) for p, _, fs in os.walk(d) for f in fs}

    def install(self, *args):
        return subprocess.run([BASH, os.path.join(STICK, "bko-bin-install.sh")] + list(args or ("rel19",)),
                              env=dict(os.environ, BKO_WORK=self.t), capture_output=True, text=True, timeout=120)

    def refused(self, *texts):
        was = self.tree(self.bb)
        r = self.install()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        for t in texts:
            self.assertIn(t, r.stderr)
        self.assertEqual(self.tree(self.bb), was)
        self.assertEqual([n for n in os.listdir(self.t) if n.startswith((".bko-bin", "bko-bin.prev"))
                          and n != os.path.basename(self.prev)], [])

    def test_installed_and_the_old_one_kept(self):
        old = self.tree(self.bb)
        r = self.install()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        new, want = self.tree(self.bb), self.tree(self.r)
        self.assertRegex(new.pop("BUILD-INFO"), r"^bko-bin set from round rel19, assembled \d{4}-\d\d-\d\d on ")
        want.pop("build-chopin.tsv")
        self.assertEqual(new, want)   # (haiku, which the round hasn't, is gone)
        self.assertEqual(self.tree(self.prev), old)
        self.assertEqual(sorted(os.listdir(self.t)), sorted(["bko-bin", os.path.basename(self.prev), "images", "roundrel19"]))

    def test_a_second_one_that_day_refuses(self):
        self.assertEqual(self.install().returncode, 0)
        self.refused("is there: move it away first")
        self.assertFalse(os.path.exists(os.path.join(self.prev, "bko-bin")))

    def test_an_image_build_or_a_round_refuses(self):
        for lock, say in ((".lock-netbsd", "a build of netbsd is under way"), (".lock-haiku", "a build of haiku"),
                          (".lock-linux-arm64", "a build of linux-arm64"), (".round.lock", "image round r8 mac holds this host")):
            with self.subTest(lock=lock), open(os.path.join(self.t, "images", lock), "w") as f:
                f.write("r8 mac\n")
                f.flush()
                fcntl.flock(f, fcntl.LOCK_EX)
                self.refused(say)

    def test_a_round_that_isnt_whole_refuses(self):
        p = os.path.join(self.r, "linux-arm64", "rustic-bko")
        was = rd(p)
        wr(p, "damaged\n")
        self.refused("doesn't check", "isn't a whole round")
        wr(p, was)
        wr(os.path.join(self.r, "openbsd", "rustic-bko"), "x\n")
        self.refused("no SHA256SUMS in", "names openbsd/rustic-bko")
        shutil.rmtree(os.path.join(self.t, "roundrel19"))
        self.refused("no " + self.r)

    def test_usage(self):
        self.assertEqual(self.install("../x").returncode, 2)
        self.assertEqual(self.install("a", "b").returncode, 2)


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class BinInstallProfile(unittest.TestCase):
    """stick/bko-bin-install.sh and the profile that each rustic-bko.digest names, as
    build-round.sh writes it.  On a host with no bko-bin and no images/ yet: no flock or GNU cp."""

    # (the host-side builds' lines go on after the profile: a blank, or cargo's settings)
    RELEASE = {"linux": "profile release ", "linux-arm64": "profile release ", "dragonfly": "profile release ",
               "freebsd": "profile release", "illumos": "profile release", "omnios": "profile release", "haiku": "profile release"}
    CARGO_FAST = "profile fast CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16"

    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="t2-bin-profile-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def install(self, env=None, nofix=(), **lines):
        """A round of RELEASE's platforms, LINES' ones with another profile line, installed.  NOFIX's were
        built before the flag against Rust issue 164297."""
        r, sums = os.path.join(self.t, "roundrel19", "bin"), ""
        for p, line in dict(self.RELEASE, **lines).items():
            for n, text in (("restic-bko", "x"), ("rustic-bko", "y"), ("restic-bko.digest", "go version go1.26.10 linux/amd64\n"),
                            ("rustic-bko.digest", f"rustic-bko {p}, native\nsources 1 2\n{line}\ndigest 3\n"),
                            ("rustic-commit", RUSTIC + "rustc 1.95.0 " + ("" if p in nofix else UNROLL_FIX) + "\n")):
                wr(os.path.join(r, p, n), text)
                sums += f"{sha(text)}  ./{p}/{n}\n"
        wr(os.path.join(r, "SHA256SUMS"), sums)
        e = {k: v for k, v in os.environ.items() if k not in ("BKO_ALLOW_FAST_PROFILE", "BKO_ALLOW_NO_UNROLL_FIX")}
        return subprocess.run([BASH, os.path.join(STICK, "bko-bin-install.sh"), "rel19"],
                              env=dict(e, BKO_WORK=self.t, **(env or {})), capture_output=True, text=True, timeout=120)

    def test_a_release_round_is_taken(self):
        r = self.install()
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        self.assertEqual(sorted(p for p in os.listdir(os.path.join(self.t, "bko-bin")) if p.islower()), sorted(self.RELEASE))

    def test_a_fast_one_is_refused_with_its_platforms(self):
        for lines, names in (({"freebsd": "profile fast", "haiku": "profile fast"}, "freebsd haiku"),
                             ({"linux": self.CARGO_FAST}, "linux")):
            with self.subTest(names=names):
                r = self.install(**lines)
                self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
                self.assertIn(f"a rustic-bko of the fast profile for {names}: build the round again", r.stderr)
                self.assertEqual(os.listdir(self.t), ["roundrel19"])

    def test_the_users_override(self):
        r = self.install({"BKO_ALLOW_FAST_PROFILE": "1"}, haiku="profile fast")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("WARNING: a rustic-bko of the fast profile for haiku: taken anyway", r.stderr)
        self.assertTrue(os.path.exists(os.path.join(self.t, "bko-bin", "haiku", "rustic-bko")))

    def test_one_without_the_flag_of_164297_is_refused(self):
        r = self.install(nofix=("freebsd", "linux-arm64"))
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("names no -unroll-runtime=false for freebsd linux-arm64: Rust issue 164297", r.stderr)
        self.assertEqual(os.listdir(self.t), ["roundrel19"])
        # Going back to a round from before the flag: the user's override.
        r = self.install({"BKO_ALLOW_NO_UNROLL_FIX": "1"}, nofix=self.RELEASE)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("WARNING: a rustic-bko without the flag against Rust issue 164297 for dragonfly freebsd", r.stderr)


class BundleCheck(unittest.TestCase):
    """testvm/backup-bundle-check.sh's refusals (its run needs a KVM host and a guest)."""

    def test_usage(self):
        d = os.path.realpath(tempfile.mkdtemp(prefix="t2-bb13-bc-"))
        self.addCleanup(shutil.rmtree, d, True)
        wr(os.path.join(d, "bin", "uname"), "#!/bin/sh\necho x86_64\n", 0o755)
        arm, amd = (os.path.join(d, f"backotter-backup-0.1.0-linux-{a}.tar") for a in ("arm64", "amd64"))
        for p in (arm, amd):
            wr(p, "")
        for args, say in (((), "usage:"), (("r1", "debian13", d + "/none.tar"), "no " + d + "/none.tar"),
                          (("r1", "debian13", arm), "isn't backotter-backup-VERSION-linux-amd64.tar"),
                          (("r1", "debian13", amd), "no guest debian13")):
            with self.subTest(args=args):
                r = subprocess.run([BASH, os.path.join(WT, "testvm", "backup-bundle-check.sh")] + list(args),
                                   env=dict(os.environ, BKO_WORK=d, PATH=os.path.join(d, "bin") + os.pathsep + os.environ["PATH"]),
                                   capture_output=True, text=True)
                self.assertEqual(r.returncode, 2)
                self.assertIn(say, r.stderr)
        self.assertFalse(os.path.exists(os.path.join(d, "bundle-check")))


W = "backotter-work"


@unittest.skipUnless(RD.REAL_RSYNC, "no rsync here")
class Promote(unittest.TestCase):
    """testvm/promote-bins.sh with backup-bin."""

    def setUp(self):
        self.w = RD.World()
        self.addCleanup(self.w.close)
        self.kb = f"{W}/backup-bin"
        for a, p in (("linux-amd64", "linux"), ("linux-arm64", "linux-arm64")):
            self.w.put("chopin", f"{W}/holt-bin/{p}/bko-holt", f"bko-holt {p}\n", 0o755)
            self.w.put("chopin", f"{W}/bko-bin/{p}/rustic-bko", f"rustic-bko {p}\n", 0o755)
            for n in THREE:
                self.w.put("chopin", f"{self.kb}/{a}/{n}", f"{n} {p}\n", 0o755)
            self.w.put("chopin", f"{self.kb}/{a}/COMMIT", B40 + "\n")
            self.w.put("chopin", f"{self.kb}/{a}/HOLT_COMMIT", H40 + "\n")
            self.w.put("chopin", f"{self.kb}/{a}/rustic-commit", RUSTIC)
            self.w.put("chopin", f"{self.kb}/{a}/VERSION", "0.1.0\n")
        self.seal()
        for h in ("cage", "bigfoot"):
            os.makedirs(os.path.join(self.w.home(h), W, "images"))

    def seal(self, names=THREE):
        self.w.put("chopin", f"{self.kb}/SHA256SUMS", "".join(
            f"{sha(self.w.read('chopin', f'{self.kb}/{a}/{n}'))}  {a}/{n}\n"
            for a in ("linux-amd64", "linux-arm64") for n in names))
        self.w.put("chopin", f"{self.kb}/linux-arm64/SHA256SUMS", "".join(
            f"{sha(self.w.read('chopin', f'{self.kb}/linux-arm64/{n}'))}  {n}\n" for n in names))

    def pb(self, *args):
        return self.w.run([RD.PROMOTE] + list(args))

    def nowhere(self, r, *texts):
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        for t in texts:
            self.assertIn(t, r.stdout + r.stderr)
        self.assertIn("FAILED: backup-bin@chopin", r.stdout)
        self.assertFalse(os.path.exists(os.path.join(self.w.home("cage"), self.kb)))

    def test_promote_then_up_to_date(self):
        r = self.pb("--sets", "backup-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("cage backup-bin: 16 of 16 files copied from chopin, all 16 checked by sha256", r.stdout)
        self.assertEqual(self.w.files("cage", self.kb), self.w.files("chopin", self.kb))
        self.assertIn("cage backup-bin: up to date (16 files)", self.pb("--sets", "backup-bin", "cage").stdout)

    def test_an_arm64_host_gets_its_bundle_alone(self):
        r = self.pb("--sets", "backup-bin", "bigfoot")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual({k.split("/")[0] for k in self.w.files("bigfoot", self.kb)}, {"linux-arm64"})
        # Its own sums went with it, the names plain, as setup reads them there.
        self.assertEqual(self.w.read("bigfoot", f"{self.kb}/linux-arm64/SHA256SUMS"),
                         self.w.read("chopin", f"{self.kb}/linux-arm64/SHA256SUMS"))

    def test_none_is_said_and_fails_only_when_named(self):
        shutil.rmtree(os.path.join(self.w.home("chopin"), self.kb))
        r = self.pb("cage")
        self.assertIn("backup-bin: NOT PROMOTED: none on chopin", r.stdout)
        self.assertNotIn("backup-bin@chopin", r.stdout)
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "backup-bin: FAILED: none on chopin")

    def test_an_unsealed_set_goes_nowhere(self):
        self.seal(names=THREE[:2])
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "names bko-backup bko-holt for linux-amd64, not")
        os.unlink(os.path.join(self.w.home("chopin"), self.kb, "SHA256SUMS"))
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "no SHA256SUMS (a refresh cut short")
        self.seal()
        os.unlink(os.path.join(self.w.home("chopin"), self.kb, "linux-arm64", "HOLT_COMMIT"))
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "linux-arm64 has no HOLT_COMMIT")

    def test_a_changed_file_goes_nowhere(self):
        self.w.put("chopin", f"{self.kb}/linux-amd64/bko-backup", "changed\n", 0o755)
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "a SHA256SUMS in chopin:backotter-work/backup-bin doesn't check")

    def test_another_rounds_bundle_goes_nowhere(self):
        self.w.put("chopin", f"{W}/holt-bin/linux/bko-holt", "a later one\n", 0o755)
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "bko-holt isn't holt-bin/linux/bko-holt's (another round's")
        self.w.put("chopin", f"{W}/holt-bin/linux/bko-holt", "bko-holt linux\n", 0o755)
        self.w.put("chopin", f"{W}/bko-bin/linux-arm64/rustic-bko", "a later one\n", 0o755)
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "rustic-bko isn't bko-bin/linux-arm64/rustic-bko's")

    def test_a_bundle_the_source_cant_compare_goes_nowhere(self):
        """No counterpart: the holt-bin or bko-bin it came from was replaced since, by one without it."""
        for f in ("holt-bin/linux-arm64/bko-holt", "bko-bin/linux-arm64/rustic-bko", "bko-bin/linux/rustic-bko"):
            with self.subTest(f=f):
                p = os.path.join(self.w.home("chopin"), W, f)
                os.rename(p, p + ".away")
                self.nowhere(self.pb("--sets", "backup-bin", "cage"), f"no {f} to check", "was replaced since")
                os.rename(p + ".away", p)

    def test_two_rounds_architectures_go_nowhere(self):
        for n, was, other in (("COMMIT", B40 + "\n", "e" * 40 + "\n"), ("HOLT_COMMIT", H40 + "\n", "e" * 40 + "\n"),
                              ("rustic-commit", RUSTIC, "e" * 40 + "\n"), ("VERSION", "0.1.0\n", "0.1.1\n")):
            with self.subTest(n=n):
                self.w.put("chopin", f"{self.kb}/linux-arm64/{n}", other)
                self.nowhere(self.pb("--sets", "backup-bin", "cage"), f"linux-amd64's {n} is ", "two rounds' bundles in one set")
                self.w.put("chopin", f"{self.kb}/linux-arm64/{n}", was)

    def test_one_architecture_alone_is_said(self):
        shutil.rmtree(os.path.join(self.w.home("chopin"), self.kb, "linux-arm64"))
        self.w.put("chopin", f"{self.kb}/SHA256SUMS", "".join(
            x for x in self.w.read("chopin", f"{self.kb}/SHA256SUMS").splitlines(True) if "arm64" not in x))
        r = self.pb("--sets", "backup-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("note: backup-bin has linux-amd64 alone", r.stderr)

    def test_the_arm64_folders_own_sums_must_be_the_sets(self):
        self.w.put("chopin", f"{self.kb}/linux-arm64/SHA256SUMS", "")
        self.nowhere(self.pb("--sets", "backup-bin", "cage"), "linux-arm64/SHA256SUMS isn't")

    def test_a_round_refuses_it_and_an_image_build_doesnt(self):
        self.w.flag("lock-held")   # (an image build's lock: no build reads backup-bin)
        self.assertEqual(self.pb("--sets", "backup-bin", "cage").returncode, 0)
        shutil.rmtree(os.path.join(self.w.home("cage"), self.kb))
        self.w.flag("lock-held", False)
        self.w.put("cage", f"{W}/images/.round.lock", "r9 (img-round.sh from mac, since now, pid 1)\n")
        self.w.flag("round-held")
        r = self.pb("--sets", "backup-bin", "cage")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("cage backup-bin: REFUSED: image round r9", r.stdout)


def bundle(commit=B40, holt_commit=H40, **over):
    """A bundle's facts, each program its set's; OVER: {NAME with _ for -: {field: value}}."""
    files = {n: {"sha": n[0] * 64, "line": n[0] * 64, "set": None if n == "bko-backup" else n[0] * 64} for n in THREE}
    for n, d in over.items():
        files[n.replace("_", "-")].update(d)
    return {"commit": commit, "holt_commit": holt_commit, "rustic": "c" * 40, "version": "0.1.0", "files": files}


BOTH = "linux-amd64", "linux-arm64"


class BackupCheck(unittest.TestCase):
    """img_round.py's backup_check: the reference's backup-bin is this round's bundle."""

    def check(self, backup, sums="k" * 64, anc=lambda a, b: True):
        return R.backup_check({"backup": backup, "sets": {"backup-bin": sums}}, "chopin", anc)

    def test_one_rounds_bundle_passes(self):
        self.assertEqual(self.check({a: bundle() for a in BOTH}), ([], []))

    def test_two_rounds_architectures_refuse(self):
        for key, name in (("commit", "COMMIT"), ("holt_commit", "HOLT_COMMIT"), ("rustic", "rustic-commit"),
                          ("version", "VERSION")):
            with self.subTest(name=name):
                bad, _ = self.check({"linux-amd64": bundle(), "linux-arm64": dict(bundle(), **{key: "e" * 40})})
                self.assertEqual(len(bad), 1)
                self.assertIn(f"two rounds' bundles in one set, {name} ", bad[0])
        self.assertIn("linux-arm64 has no rustic-commit",
                      self.check({"linux-amd64": bundle(), "linux-arm64": dict(bundle(), rustic=None)})[0][0])

    def test_one_architecture_alone_is_a_warning(self):
        bad, warn = self.check({"linux-amd64": bundle()})
        self.assertEqual(bad, [])
        self.assertIn("backup-bin on chopin has no linux-arm64", warn[0])

    def test_none_is_a_warning_and_older_facts_say_nothing(self):
        bad, warn = self.check({}, sums=None)
        self.assertEqual(bad, [])
        self.assertIn("chopin has no backup-bin", warn[0])
        self.assertEqual(R.backup_check({"sets": {}}, "chopin"), ([], []))

    def test_unsealed_refuses(self):
        self.assertIn("no SHA256SUMS (a refresh cut short)", self.check({"linux-amd64": bundle()}, sums=None)[0][0])
        self.assertIn("linux-amd64/bko-backup is not its SHA256SUMS line",
                      self.check({"linux-amd64": bundle(bko_backup={"sha": "0" * 64})})[0][0])
        self.assertIn("linux-amd64/rustic-bko is not there",
                      self.check({"linux-amd64": bundle(rustic_bko={"sha": None})})[0][0])
        self.assertIn("linux-amd64 has no COMMIT", self.check({"linux-amd64": bundle(commit=None)})[0][0])

    def test_another_rounds_program_refuses(self):
        self.assertIn("linux-amd64/bko-holt bbbbbbbbbbbb is not holt-bin's 000000000000",
                      self.check({"linux-amd64": bundle(bko_holt={"set": "0" * 64})})[0][0])
        self.assertIn("linux-arm64/rustic-bko rrrrrrrrrrrr is not bko-bin's 000000000000",
                      self.check({"linux-arm64": bundle(rustic_bko={"set": "0" * 64})})[0][0])

    def test_a_set_that_names_none_refuses(self):
        for a, n in ((a, n) for a in BOTH for n in ("bko-holt", "rustic-bko")):
            bad, _ = self.check(dict({x: bundle() for x in BOTH}, **{a: bundle(**{n.replace("-", "_"): {"set": None}})}))
            self.assertEqual(len(bad), 1)
            self.assertIn(f"{a}/{n} can't be compared: chopin's {'holt' if n == 'bko-holt' else 'bko'}-bin names no {n}", bad[0])

    def test_commits(self):
        bad, _ = self.check({"linux-amd64": bundle()}, anc=lambda a, b: False)
        self.assertIn("is neither bko-backup's bbbbbbb nor an ancestor of it", bad[0])
        bad, _ = self.check({"linux-amd64": bundle()}, anc=lambda a, b: a != "ea96aaaa")
        self.assertIn("bko-holt's commit aaaaaaa predates ea96aaaa", bad[0])
        bad, _ = self.check({"linux-amd64": bundle()}, anc=lambda a, b: "fatal: no")
        self.assertIn("can't tell whether aaaaaaa is an ancestor of bbbbbbb: fatal: no", bad[0])
        # The same commit still needs the floor.
        bad, _ = self.check({"linux-amd64": bundle(holt_commit=B40)}, anc=lambda a, b: False)
        self.assertIn("predates ea96aaaa", bad[0])

    def test_the_floor_gave_bko_holt_repo_file(self):
        for f, _ in R.BACKUP_HOLT_FLOORS:
            r = subprocess.run(["git", "-C", WT, "show", f"{f}:holt/src/load/jsonout.rs"], capture_output=True, text=True)
            if r.returncode:
                self.skipTest(f"{f} not in this repository")
            self.assertIn('"repo_file",', r.stdout)
            r = subprocess.run(["git", "-C", WT, "show", f"{f}^:holt/src/load/jsonout.rs"], capture_output=True, text=True)
            self.assertNotIn('"repo_file",', r.stdout)


class Plan(unittest.TestCase):
    def world(self, backup, sums="k" * 64):
        g, rows, _ = TR.fresh_world()
        for h in g:
            g[h]["facts"]["backup"] = backup
            g[h]["facts"]["sets"]["backup-bin"] = sums
        return g, rows

    def plan(self, g, rows):
        return R.plan_round(g, TR.BUILDERS, "chopin", rows, TR.OPTS, TR.TODAY, TR.TABLE, ancestor=lambda a, b: True)

    def test_planned_with_it(self):
        g, rows = self.world({a: bundle() for a in BOTH})
        p = self.plan(g, rows)
        self.assertIsNone(p["refused"])
        self.assertEqual(p["warnings"], [])
        self.assertIn(", backup-bin kkkkkkkkkkkk; ", R.render(p)[0])

    def test_a_wrong_one_refuses_the_plan(self):
        g, rows = self.world({"linux-amd64": bundle(bko_holt={"set": "0" * 64})})
        self.assertIn("chopin's backup-bin isn't this round's bundle (bko-backup.md, BB13): linux-amd64/bko-holt",
                      self.plan(g, rows)["refused"])

    def test_a_builders_other_one_is_a_warning(self):
        g, rows = self.world({a: bundle() for a in BOTH})
        g["cage"]["facts"]["sets"]["backup-bin"] = None
        p = self.plan(g, rows)
        self.assertIsNone(p["refused"])
        self.assertIn("backup-bin on cage is not chopin's", p["warnings"][0])

    def test_none_is_said(self):
        g, rows = self.world({}, sums=None)
        p = self.plan(g, rows)
        self.assertIsNone(p["refused"])
        self.assertIn("  warning: chopin has no backup-bin", "\n".join(R.render(p)))


class Facts(TI.EnvCase):
    """img_round_facts.py's backup, off a set as img-refresh-backup.sh writes it."""

    def run_facts(self, w):
        r = subprocess.run([sys.executable, os.path.join(w, "stick", "img_round_facts.py")],
                           env=dict(os.environ, BKO_IMG_DIR=os.path.join(self.t, "images")),
                           capture_output=True, text=True, timeout=120)
        self.assertEqual(r.returncode, 0, r.stderr)
        return R.parse_facts(r.stdout)["facts"]

    def test_facts(self):
        w = TI.make_world(os.path.join(self.t, "a"))
        self.use(w)
        f = self.run_facts(w)
        self.assertEqual((f["backup"], f["sets"]["backup-bin"]), ({}, None))
        kb = os.path.join(w, "backup-bin")
        for n, t in (("bko-backup", "backup\n"), ("bko-holt", "holt linux\n"), ("rustic-bko", "rustic linux\n")):
            wr(os.path.join(kb, "linux-amd64", n), t, 0o755)
        wr(os.path.join(kb, "linux-amd64", "COMMIT"), B40 + "\n")
        wr(os.path.join(kb, "linux-amd64", "HOLT_COMMIT"), H40 + "\n")
        wr(os.path.join(kb, "linux-amd64", "rustic-commit"), RUSTIC)
        wr(os.path.join(kb, "linux-amd64", "VERSION"), "0.1.0\n")
        sums = "".join(f"{sha(t)}  linux-amd64/{n}\n" for n, t in
                       (("bko-backup", "backup\n"), ("bko-holt", "holt linux\n"), ("rustic-bko", "rustic linux\n")))
        wr(os.path.join(kb, "SHA256SUMS"), sums)
        wr(os.path.join(w, "holt-bin", "SHA256SUMS"), f"{sha('holt linux' + chr(10))}  linux/bko-holt\n")
        wr(os.path.join(w, "bko-bin", "SHA256SUMS"), f"{sha('rustic linux' + chr(10))}  ./linux/rustic-bko\n")
        f = self.run_facts(w)
        self.assertEqual(f["sets"]["backup-bin"], sha(sums))
        b = f["backup"]["linux-amd64"]
        self.assertEqual((sorted(f["backup"]), b["commit"], b["holt_commit"]), (["linux-amd64"], B40, H40))
        self.assertEqual((b["rustic"], b["version"]), ("c" * 40 + " " + "d" * 40, "0.1.0"))
        x = sha("holt linux\n")
        self.assertEqual(b["files"]["bko-holt"], {"sha": x, "line": x, "set": x})
        self.assertEqual(b["files"]["bko-backup"], {"sha": sha("backup\n"), "line": sha("backup\n"), "set": None})
        bad, warn = R.backup_check(f, "chopin", lambda a, b: True)
        self.assertEqual((bad, len(warn)), ([], 1))
        self.assertIn("has no linux-arm64", warn[0])


if __name__ == "__main__":
    unittest.main()
