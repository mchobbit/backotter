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
THREE = ("bko-backup", "bko-holt", "rustic-bko")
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

    def test_a_bad_crate(self):
        r = self.run_bh("linux", HOLT_CRATE="stick")
        self.assertEqual(r.returncode, 2)
        self.assertIn("HOLT_CRATE=stick: holt, rescue or backup", r.stderr)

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
        self.assertEqual(rd(BUILD_HOLT).count('RUSTFLAGS="-C target-feature=+crt-static"'), 2)


class Untouched(unittest.TestCase):
    """bko-backup lives outside holt/ so that its commits make no HoltTest2 cell due (decision 2)."""

    PATHS = ["backup/src/main.rs", "backup/Cargo.toml", "backup/Cargo.lock", "backup/tests/run_whole.rs"]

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
            wr(os.path.join(self.src, p, "bko-backup"), program("bko-backup", p), 0o755)
            wr(os.path.join(self.src, p, "bko-backup.version"), "0.1.0\n")
            wr(os.path.join(self.w, "holt-bin", p, "bko-holt"), program("bko-holt", p), 0o755)
            wr(os.path.join(self.w, "holt-bin", p, "COMMIT"), H40 + "\n")
            wr(os.path.join(self.w, "bko-bin", p, "rustic-bko"), program("rustic-bko", p), 0o755)
            wr(os.path.join(self.w, "bko-bin", p, "rustic-commit"), "cafe (local)\n")
        self.seal()
        os.makedirs(os.path.join(self.w, "images"))
        # (No program here is run: this host is of neither architecture.)
        self.bin = os.path.join(self.t, "bin")
        wr(os.path.join(self.bin, "uname"), "#!/bin/sh\necho sparc64\n", 0o755)

    def seal(self):
        wr(os.path.join(self.w, "holt-bin", "SHA256SUMS"), "".join(
            f"{sha(rd(os.path.join(self.w, 'holt-bin', p, 'bko-holt'), 'rb'))}  {p}/bko-holt\n" for p in self.PLATS))
        # (build-round.sh's form: ./linux/NAME at the top, and linux-arm64's own.)
        x = {p: sha(rd(os.path.join(self.w, "bko-bin", p, "rustic-bko"), "rb")) for p in self.PLATS}
        wr(os.path.join(self.w, "bko-bin", "SHA256SUMS"), f"{x['linux']}  ./linux/rustic-bko\n")
        wr(os.path.join(self.w, "bko-bin", "linux-arm64", "SHA256SUMS"), f"{x['linux-arm64']}  ./rustic-bko\n")

    def env(self, **over):
        e = dict(os.environ, BKO_WORK=self.w, BACKUP_BUILD=self.src, PATH=self.bin + os.pathsep + os.environ["PATH"])
        for k in ("BACKUP_BIN", "HOLT_BIN", "BKO_BIN", "BKO_IMG_DIR", "T2_HOST_ROOT", "SOURCE_DATE_EPOCH"):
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
            self.assertEqual(sorted(os.listdir(d)), sorted(THREE + ("COMMIT", "HOLT_COMMIT", "VERSION", "rustic-commit")))
            self.assertEqual([rd(os.path.join(d, n)) for n in ("COMMIT", "HOLT_COMMIT", "VERSION", "rustic-commit")],
                             [B40 + "\n", H40 + "\n", "0.1.0\n", "cafe (local)\n"])
            for n in THREE:
                self.assertEqual(rd(os.path.join(d, n), "rb"), program(n, p))
                self.assertEqual(os.stat(os.path.join(d, n)).st_mode & 0o777, 0o755)
                lines.append(f"{sha(program(n, p))}  {a}/{n}\n")
        self.assertEqual(rd(os.path.join(self.kb, "SHA256SUMS")), "".join(lines))
        # Never inside holt-bin, which is as it was.
        self.assertEqual(sorted(os.listdir(os.path.join(self.w, "holt-bin"))), ["SHA256SUMS", "linux", "linux-arm64"])

    def test_one_architecture_keeps_the_others_lines(self):
        self.assertEqual(self.refresh().returncode, 0)
        wr(os.path.join(self.src, "linux", "bko-backup"), program("bko-backup", "linux", tag="new"), 0o755)
        r = self.refresh("linux", commit="c" * 40)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(rd(os.path.join(self.kb, "linux-amd64", "COMMIT")), "c" * 40 + "\n")
        self.assertEqual(rd(os.path.join(self.kb, "linux-arm64", "COMMIT")), B40 + "\n")
        s = rd(os.path.join(self.kb, "SHA256SUMS"))
        self.assertEqual(s.count("\n"), 6)
        self.assertIn(sha(program("bko-backup", "linux", tag="new")) + "  linux-amd64/bko-backup\n", s)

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
        os.remove(os.path.join(self.src, "linux", "bko-backup.version"))
        self.refused(self.refresh("linux"), "not a version")


@unittest.skipUnless(LINUX, "needs flock, GNU tar and sha256sum")
class Tarball(SetCase):
    NAME = "backotter-backup-0.1.0-linux-%s"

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
                self.assertEqual(sorted(ms), sorted([top, f"{top}/SHA256SUMS", f"{top}/linux-{a}"]
                                                    + [f"{top}/linux-{a}/{n}" for n in THREE]))
                self.assertEqual({(m.uid, m.gid, m.mtime) for m in ms.values()}, {(0, 0, 1767225600)})
                self.assertEqual({ms[f"{top}/linux-{a}/{n}"].mode for n in THREE}, {0o755})
                self.assertEqual(ms[f"{top}/SHA256SUMS"].mode, 0o644)
                # The set's form, which setup's install.rs reads one folder up; only this ARCH's lines.
                self.assertEqual(t.extractfile(f"{top}/SHA256SUMS").read().decode(),
                                 "".join(f"{sha(program(n, p))}  linux-{a}/{n}\n" for n in THREE))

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
        wr(os.path.join(self.src, "linux", "bko-backup"), program("bko-backup", "linux", tag="new"), 0o755)
        self.assertEqual(self.refresh("linux").returncode, 0)
        r = self.tarball()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("is there with other bytes", r.stderr)
        self.assertEqual(rd(p, "rb"), a)
        self.assertEqual(self.tarball("--replace").returncode, 0)
        self.assertNotEqual(rd(p, "rb"), a)
        self.assertEqual(subprocess.run(["sha256sum", "-c", "--quiet", "SHA256SUMS"], cwd=self.out).returncode, 0)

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
        for rel in ("bko-holt", "linux-arm64/bko-holt", "netbsd/bko-holt"):
            wr(os.path.join(self.hr, "holt-bin", self.CODE, rel), rel + "\n", 0o755)

    def run_it(self, *plats):
        return subprocess.run([BASH, os.path.join(STICK, "img-refresh-holt.sh"), H40, self.CODE] + list(plats),
                              env=dict(os.environ, BKO_WORK=self.w, T2_HOST_ROOT=self.hr), capture_output=True, text=True)

    def test_named(self):
        r = self.run_it("linux", "linux-arm64")
        self.assertEqual(r.returncode, 0, r.stderr)
        d = os.path.join(self.w, "holt-bin")
        self.assertEqual(rd(os.path.join(d, "SHA256SUMS")),
                         f"{sha('bko-holt' + chr(10))}  linux/bko-holt\n{sha('linux-arm64/bko-holt' + chr(10))}  linux-arm64/bko-holt\n")
        self.assertEqual(rd(os.path.join(d, "linux-arm64", "SHA256SUMS")),
                         f"{sha(H40 + chr(10))}  ./COMMIT\n{sha('linux-arm64/bko-holt' + chr(10))}  ./bko-holt\n")
        self.assertEqual(sorted(os.listdir(os.path.join(d, "linux"))), ["COMMIT", "bko-holt"])
        # A later refresh of the others keeps its line.
        self.assertEqual(self.run_it("netbsd").returncode, 0)
        self.assertIn("  linux-arm64/bko-holt\n", rd(os.path.join(d, "SHA256SUMS")))

    def test_not_by_default(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 2)
        self.assertIn("/freebsd/bko-holt", r.stderr)
        for p in ("dragonfly", "freebsd", "openbsd", "illumos", "haiku"):
            wr(os.path.join(self.hr, "holt-bin", self.CODE, p, "bko-holt"), p, 0o755)
        self.assertEqual(self.run_it().returncode, 0)
        self.assertFalse(os.path.exists(os.path.join(self.w, "holt-bin", "linux-arm64")))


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
        self.seal()
        for h in ("cage", "bigfoot"):
            os.makedirs(os.path.join(self.w.home(h), W, "images"))

    def seal(self, names=THREE):
        self.w.put("chopin", f"{self.kb}/SHA256SUMS", "".join(
            f"{sha(self.w.read('chopin', f'{self.kb}/{a}/{n}'))}  {a}/{n}\n"
            for a in ("linux-amd64", "linux-arm64") for n in names))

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
        self.assertIn("cage backup-bin: 11 of 11 files copied from chopin, all 11 checked by sha256", r.stdout)
        self.assertEqual(self.w.files("cage", self.kb), self.w.files("chopin", self.kb))
        self.assertIn("cage backup-bin: up to date (11 files)", self.pb("--sets", "backup-bin", "cage").stdout)

    def test_an_arm64_host_gets_its_bundle_alone(self):
        r = self.pb("--sets", "backup-bin", "bigfoot")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual({k.split("/")[0] for k in self.w.files("bigfoot", self.kb)}, {"linux-arm64"})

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

    def test_an_arm64_bundle_the_source_cant_compare_is_said(self):
        shutil.rmtree(os.path.join(self.w.home("chopin"), W, "holt-bin", "linux-arm64"))
        r = self.pb("--sets", "backup-bin", "cage")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("linux-arm64/bko-holt: not compared, this host has no holt-bin/linux-arm64/bko-holt", r.stderr)
        os.unlink(os.path.join(self.w.home("chopin"), W, "bko-bin", "linux", "rustic-bko"))
        r = self.pb("--sets", "backup-bin", "cage")
        self.assertEqual(r.returncode, 1)
        self.assertIn("no bko-bin/linux/rustic-bko to check", r.stderr)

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
    return {"commit": commit, "holt_commit": holt_commit, "files": files}


class BackupCheck(unittest.TestCase):
    """img_round.py's backup_check: the reference's backup-bin is this round's bundle."""

    def check(self, backup, sums="k" * 64, anc=lambda a, b: True):
        return R.backup_check({"backup": backup, "sets": {"backup-bin": sums}}, "chopin", anc)

    def test_one_rounds_bundle_passes(self):
        self.assertEqual(self.check({"linux-amd64": bundle(), "linux-arm64": bundle(holt_commit=B40)}), ([], []))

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

    def test_a_set_that_names_none_is_a_warning(self):
        bad, warn = self.check({"linux-arm64": bundle(bko_holt={"set": None})})
        self.assertEqual(bad, [])
        self.assertIn("linux-arm64/bko-holt can't be compared: chopin's holt-bin names no bko-holt", warn[0])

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
        g, rows = self.world({"linux-amd64": bundle()})
        p = self.plan(g, rows)
        self.assertIsNone(p["refused"])
        self.assertEqual(p["warnings"], [])
        self.assertIn(", backup-bin kkkkkkkkkkkk; ", R.render(p)[0])

    def test_a_wrong_one_refuses_the_plan(self):
        g, rows = self.world({"linux-amd64": bundle(bko_holt={"set": "0" * 64})})
        self.assertIn("chopin's backup-bin isn't this round's bundle (bko-backup.md, BB13): linux-amd64/bko-holt",
                      self.plan(g, rows)["refused"])

    def test_a_builders_other_one_is_a_warning(self):
        g, rows = self.world({"linux-amd64": bundle()})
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
        sums = "".join(f"{sha(t)}  linux-amd64/{n}\n" for n, t in
                       (("bko-backup", "backup\n"), ("bko-holt", "holt linux\n"), ("rustic-bko", "rustic linux\n")))
        wr(os.path.join(kb, "SHA256SUMS"), sums)
        wr(os.path.join(w, "holt-bin", "SHA256SUMS"), f"{sha('holt linux' + chr(10))}  linux/bko-holt\n")
        wr(os.path.join(w, "bko-bin", "SHA256SUMS"), f"{sha('rustic linux' + chr(10))}  ./linux/rustic-bko\n")
        f = self.run_facts(w)
        self.assertEqual(f["sets"]["backup-bin"], sha(sums))
        b = f["backup"]["linux-amd64"]
        self.assertEqual((sorted(f["backup"]), b["commit"], b["holt_commit"]), (["linux-amd64"], B40, H40))
        x = sha("holt linux\n")
        self.assertEqual(b["files"]["bko-holt"], {"sha": x, "line": x, "set": x})
        self.assertEqual(b["files"]["bko-backup"], {"sha": sha("backup\n"), "line": sha("backup\n"), "set": None})
        self.assertEqual(R.backup_check(f, "chopin", lambda a, b: True), ([], []))


if __name__ == "__main__":
    unittest.main()
