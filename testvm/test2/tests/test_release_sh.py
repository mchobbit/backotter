"""stick/release.sh (docs/design/distribution.md, "Built (DI6)"): whole releases, in a small world of its own.

The world is a clone with a bare `origin`, a set of small programs, an image set and throwaway keys.  cargo and
backup-tarball.sh are stand-ins; the packages are real ones, and so are gpg's and minisign's signatures.  Nothing
asks GitHub: git is told to take `origin` for it.

Needs Linux, gpg and release.sh's tools, rpmbuild and minisign among them (Chopin): skipped elsewhere.
"""

import glob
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

import test_release_manifest as RM  # noqa: E402
import test_release_script as RS  # noqa: E402
from test_release_manifest import REPO, rd, sha, wr  # noqa: E402

TOOLS = ("git", "python3", "minisign", "gpgv", "dpkg-deb", "rpmbuild", "rpm", "rpmkeys", "rpm2cpio", "cpio", "rsync")
READY = sys.platform.startswith("linux") and os.getuid() != 0 and all(map(shutil.which, (*TOOLS, "flock", "gpg")))
COPIED = ("stick/release.sh", "stick/release_manifest.py", "stick/release_script.py", "stick/release_repo.py", "stick/release_gpg.py",
          "stick/backup-set.sh", "stick/img_round.py", "stick/deal-units.py", "stick/backotter.sources", "stick/backotter.repo",
          "testvm/pick-host", "testvm/hosts.sh", "testvm/hosts.json", "testvm/test2/t2lib/hosts.py")
ARCH = {"amd64": "x86_64", "arm64": "aarch64"}
THIS = "arm64" if os.uname().machine == "aarch64" else "amd64"
GITHUB = "https://github.com/mchobbit/backotter.git"
# (Rust issue 164297: docs/rust-fault-164297.md)
FLAG = "-C llvm-args=-unroll-runtime=false"
RUSTC = "rustc 1.95.0 (59807616e 2026-04-14)"
NAME = "BackOtter packages"
TARBALL = """#!/usr/bin/env bash
# A stand-in for backup-tarball.sh: the files that the test made, with their sums.
echo "$*" >>"$BKO_WORK/tarball.args"
[[ "$1 $2 $3" == "--kinds tar,deb,rpm --out" ]] || exit 2
[[ ! -e $BKO_WORK/tarball.fails ]] || { echo "the set is wrong" >&2; exit 2; }
[[ ! -e $BKO_WORK/meanwhile ]] || . "$BKO_WORK/meanwhile"
out=$4; shift 4; mkdir "$out"
for a; do cp "$BKO_WORK/made/$a"/* "$out/"; done
cd "$out" && sha256sum -- * >../sums && mv ../sums SHA256SUMS
"""
CARGO = """#!/bin/sh
[ "$1" != --version ] || { cat "$HOME/version"; exit; }
{ pwd; echo "$*"; env; } >"$HOME/cargo.ran"
cat tests.txt "$HOME/cargo.out"
exit "$(cat "$HOME/cargo.exit")"
"""
GOOD_LOG = "test a ... ok\n\ntest result: ok. 5 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"
K = None        # the keys, the packages and the two worlds that the tests copy


def run(*cmd, **kw):
    r = subprocess.run(cmd, capture_output=True, text=True, timeout=300, **kw)
    if r.returncode:
        raise AssertionError(f"{cmd}: {r.returncode}\n{r.stdout}{r.stderr}")
    return r.stdout


def gpg(who, *args):
    return run("gpg", "--batch", "--yes", "--quiet", "-u", NAME, "--digest-algo", "SHA512", *args, env={**os.environ, "GNUPGHOME": f"{K}/{who}"})


def git(where, *args):
    return run("git", "-C", where, "-c", "user.name=test", "-c", "user.email=test@invalid", *args,
               env={**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null"}).strip()


def release_keys(*names):
    return "# TEST ONLY\n" + "".join(f"{w} {rd(f'{K}/{n}.pub').decode().splitlines()[1]}\n" for w, n in zip(("main", "spare"), names))


def setUpModule():
    global K
    if not READY:
        return
    K = tempfile.mkdtemp(prefix="bko-rel.", dir="/tmp")     # (gpg-agent's socket needs a short path)
    unittest.addModuleCleanup(away)
    for k in ("main", "spare", "third", "stranger"):
        run("minisign", "-G", "-W", "-p", f"{K}/{k}.pub", "-s", f"{K}/{k}.key")
    for k in ("old", "new", "strange"):
        os.mkdir(f"{K}/{k}", 0o700)
        gpg(k, "--passphrase", "", "--quick-generate-key", NAME, "rsa4096", "sign", "never")
        wr(f"{K}/{k}.asc", gpg(k, "--armor", "--export", NAME))
    wr(f"{K}/both.asc", rd(f"{K}/new.asc") + rd(f"{K}/old.asc"))
    w = World(f"{K}/fresh")
    w.build()
    shutil.copytree(w.t, f"{K}/after", symlinks=True)
    World(f"{K}/after").whole("0.3.0")


def away():
    for k in filter(os.path.isdir, (f"{K}/{k}" for k in ("old", "new", "strange"))):
        run("gpgconf", "--kill", "all", env={**os.environ, "GNUPGHOME": k})
    shutil.rmtree(K)


def packages(version, arch, key):
    """The three files of one architecture, made once: a tarball, and a real .deb and .rpm with the programs and the key."""
    d = f"{K}/packages/{version}-{arch}-{key}"
    if os.path.isdir(d):
        return d
    progs = RM.programs(arch, keys=release_keys("main", "spare"), tag=version)
    tree, work = d + ".tree", d + ".work"
    for n, b in progs.items():
        wr(f"{tree}/usr/libexec/backotter/{n}", b)
    wr(f"{tree}/usr/share/backotter/backotter-packages.asc", rd(f"{K}/{key}.asc"))
    top = f"backotter-backup-{version}-linux-{arch}"
    wr(f"{work}/out/{top}.tar", RM.tar(top, {f"linux-{arch}/{n}": b for n, b in progs.items()}))
    wr(f"{work}/spec", f"""%global debug_package %{{nil}}
%global __os_install_post %{{nil}}
%global _binary_payload w6.xzdio
Name: backotter
Version: {version}
Release: 1
Summary: test
License: GPL-3.0-or-later
AutoReqProv: no
%description
test
%install
cp -a {tree}/usr %{{buildroot}}/
%files
/usr/libexec/backotter
/usr/share/backotter
""")
    run("rpmbuild", "-bb", "--quiet", "--target", f"{ARCH[arch]}-linux", "--define", f"_topdir {work}/rpm", "--define", f"_dbpath {work}/db",
        f"{work}/spec", env={**os.environ, "HOME": work})
    n = f"backotter-{version}-1.{ARCH[arch]}.rpm"
    os.rename(f"{work}/rpm/RPMS/{ARCH[arch]}/{n}", f"{work}/out/{n}")
    wr(f"{tree}/DEBIAN/control", f"Package: backotter\nVersion: {version}\nArchitecture: {arch}\nMaintainer: test <test@invalid>\nDescription: test\n test\n")
    run("dpkg-deb", "--root-owner-group", "-Zxz", "--build", tree, f"{work}/out/backotter_{version}_{arch}.deb")
    os.rename(f"{work}/out", d)
    shutil.rmtree(tree)
    shutil.rmtree(work)
    return d


class World:
    def __init__(self, t):
        self.t, self.tree, self.work, self.rel, self.pub = t, f"{t}/tree", f"{t}/work", f"{t}/rel", f"{t}/pub"
        if os.path.isdir(self.tree):
            for was in git(self.tree, "config", "--name-only", "--get-regexp", "^url").split("\n"):   # (it is a copy)
                git(self.tree, "config", "--unset", was)
            git(self.tree, "config", f"url.{t}/origin.insteadOf", GITHUB)

    def build(self):
        """The commits: before the floor; the floor; the files (the set's, later's parent); later (HEAD, main)."""
        os.makedirs(self.tree)
        git(self.tree, "init", "-q", "-b", "main")
        for name in ("before", "floor"):
            wr(f"{self.tree}/README", name)
            self.commit(name)
        for f in COPIED:
            wr(f"{self.tree}/{f}", rd(f"{REPO}/{f}"))
            shutil.copymode(f"{REPO}/{f}", f"{self.tree}/{f}")
        p = f"{self.tree}/stick/img_round.py"
        text, n = re.subn(r'(BACKUP_HOLT_FLOORS = \(\n    \(")[0-9a-f]+', rf"\g<1>{self.at('floor')}", rd(p).decode())
        assert n == 1
        wr(p, text)
        for name, data in (("backup-tarball.sh", TARBALL), ("backotter-get.sh", RS.STAND_IN), ("backotter-packages.asc", rd(f"{K}/old.asc"))):
            wr(f"{self.tree}/stick/{name}", data)
        os.chmod(f"{self.tree}/stick/backup-tarball.sh", 0o755)
        wr(f"{self.tree}/backup/release-keys", release_keys("main", "spare"))
        wr(f"{self.tree}/backup/tests.txt", "these are the tests of the set's commit\n")
        self.commit("files")
        wr(f"{self.tree}/backup/tests.txt", "later\n")
        self.commit("later")
        git(self.t, "clone", "-q", "--bare", self.tree, "origin")
        git(self.tree, "remote", "add", "origin", GITHUB)
        git(self.tree, "config", f"url.{self.t}/origin.insteadOf", GITHUB)
        wr(f"{self.t}/home/.cargo/bin/cargo", CARGO)
        os.chmod(f"{self.t}/home/.cargo/bin/cargo", 0o755)
        for n, x in (("version", "cargo 1.95.0 (abc 2026-04-01)\n"), ("cargo.out", GOOD_LOG), ("cargo.exit", "0\n")):
            wr(f"{self.t}/home/{n}", x)
        os.mkdir(f"{self.t}/tmp")
        os.mkdir(f"{self.t}/bin")

    def commit(self, name, tag=True):
        git(self.tree, "add", "-A")
        git(self.tree, "commit", "-q", "--allow-empty", "-m", name)
        if tag:
            git(self.tree, "tag", "-f", name)

    def at(self, name):
        return git(self.tree, "rev-parse", name)

    def merged(self, files, name="change"):
        """FILES in a new commit on origin/main; the worktree is there."""
        for n, x in files.items():
            wr(f"{self.tree}/{n}", x)
        self.commit(name)
        git(self.tree, "push", "-q", "origin", "HEAD:main")

    def bundle(self, version, arches=("amd64", "arm64"), key="old", commit="files", holt=None, rustic="c" * 40, rustc=f"{RUSTC} {FLAG}, built", **other):
        """BKO_WORK's three sets, and what backup-tarball.sh makes of them.  OTHER: {arch: {file: text}} changed."""
        for d in ("backup-bin", "holt-bin", "bko-bin", "made"):
            shutil.rmtree(f"{self.work}/{d}", ignore_errors=True)
        sums = ""
        for a in arches:
            d, plat = f"{self.work}/backup-bin/linux-{a}", "linux" if a == "amd64" else "linux-arm64"
            p = RM.programs(a, keys=release_keys("main", "spare"), tag=version)
            lines = {n: f"{sha(b)}  {n}\n" for n, b in p.items()}
            for n, b in p.items():
                wr(f"{d}/{n}", b)
            sums += "".join(x.replace("  ", f"  linux-{a}/") for x in lines.values())
            for n, x in {"COMMIT": self.at(commit) + "\n", "HOLT_COMMIT": self.at(holt or commit) + "\n", "VERSION": version + "\n",
                         "rustic-commit": f"{rustic} (local)\nrustic_core {'d' * 40} (local)\n{rustc}\n", **other.get(a, {})}.items():
                wr(f"{d}/{n}", x)
            if a == "arm64":
                wr(f"{d}/SHA256SUMS", "".join(lines.values()))
            wr(f"{self.work}/holt-bin/{plat}/bko-holt", p["bko-holt"])
            wr(f"{self.work}/bko-bin/{plat}/rustic-bko", p["rustic-bko"])
            shutil.copytree(packages(version, a, key), f"{self.work}/made/{a}")
        wr(f"{self.work}/backup-bin/SHA256SUMS", sums)

    def images(self, name="first", holt="files", plats=("linux", "freebsd")):
        """A set as img-publish.sh makes it."""
        shutil.rmtree(self.pub, ignore_errors=True)
        wr(f"{self.pub}/PUBLISHED.json", "{}")
        for p in plats:
            raw = f"backotter-live-{p}-dev.1-amd64.img"
            data = f"image {name} {p}".encode()
            line = f"{sha(data)}  {raw}\n"
            if p != "linux":
                line, raw, data = line + f"{sha(data + b'z')}  {raw}.xz\n", raw + ".xz", data + b"z"
            wr(f"{self.pub}/{p}/{raw}", data)
            wr(f"{self.pub}/{p}/SHA256SUMS", line)
            wr(f"{self.pub}/{p}/bko-holt.commit", self.at(holt) + "\n")

    def sh(self, *args, **env):
        e = {**os.environ, "HOME": f"{self.t}/home", "BKO_WORK": self.work, "BKO_RELEASES": self.rel, "TMPDIR": f"{self.t}/tmp",
             "PATH": f"{self.t}/bin:{os.environ['PATH']}", "GIT_CONFIG_GLOBAL": "/dev/null", **env}
        return subprocess.run([f"{self.tree}/stick/release.sh", *args], capture_output=True, text=True, timeout=300, env=e, cwd="/")

    def ok(self, *args, **env):
        r = self.sh(*args, **env)
        if r.returncode:
            raise AssertionError(f"{args}: {r.returncode}\n{r.stdout}{r.stderr}")
        return r.stdout + r.stderr

    def sign(self, v, number, who="old", main="main"):
        """The user's signatures of pass NUMBER, in V/in."""
        d, to = f"{self.rel}/{v}/pass{number}", f"{self.rel}/{v}/in"
        if number == 1:
            for f in glob.glob(f"{d}/*.header"):
                gpg(who, "--output", f"{to}/{os.path.basename(f)}.sig", "--detach-sign", f)
            return
        run("minisign", "-S", "-s", f"{K}/{main}.key", "-m", f"{d}/latest.json", "-x", f"{to}/latest.json.minisig")
        gpg(who, "--output", f"{to}/InRelease", "--clear-sign", f"{d}/Release")
        for a in ARCH.values():
            gpg(who, "--armor", "--output", f"{to}/repomd-{a}.xml.asc", "--detach-sign", f"{d}/repomd-{a}.xml")

    def prepare(self, v, *args, **kw):
        self.bundle(v, **kw)
        if not args:
            self.images(v)
        first = [] if os.path.isdir(f"{self.rel}/signed/1") else ["--first"]
        return self.ok("prepare", v, *(args or ("--images", self.pub)), "--no-image", "arm64", *first)

    def signed(self, v, who="old", main="main"):
        """From `prepare` to a site."""
        self.sign(v, 1, who)
        self.ok("signed", v)
        self.sign(v, 2, who, main)
        out = self.ok("signed", v)
        time.sleep(1.1)     # (the next release's date must be a later second)
        return out

    def whole(self, v, *args, who="old", **kw):
        self.prepare(v, *args, **kw)
        self.signed(v, who)
        self.ok("uploaded", v)

    def doc(self, v):
        return json.loads(rd(f"{self.rel}/{v}/pass2/latest.json"))


def tree(top):
    """Every file below TOP with its bytes."""
    return {os.path.relpath(f"{d}/{n}", top): rd(f"{d}/{n}") for d, _, names in os.walk(top) for n in names}


@unittest.skipUnless(READY, "needs Linux, not as root, with gpg, minisign, rpmbuild and release.sh's other tools (Chopin)")
class Case(unittest.TestCase):
    START = "fresh"

    def setUp(self):
        t = tempfile.mkdtemp(prefix="bko-release.")
        self.addCleanup(shutil.rmtree, t)
        shutil.copytree(f"{K}/{self.START}", f"{t}/w", symlinks=True)
        self.w = World(f"{t}/w")
        self.t = self.w.t

    def refuses(self, text, *args, code=3, **env):
        """Refused with TEXT, and nothing of the state is changed or left."""
        was = self.left()
        r = self.w.sh(*args, **env)
        self.assertEqual((r.returncode, r.stdout), (code, ""), r.stderr)
        for x in [text] if isinstance(text, str) else text:
            self.assertIn(x, r.stderr)
        self.assertNotIn("Traceback", r.stderr)
        self.assertEqual(self.left(), was)
        self.assertEqual(os.listdir(f"{self.t}/tmp"), [])
        return r.stderr

    def left(self):
        return {n: b for n, b in tree(self.w.rel).items() if n != ".lock"}

    def stand_in(self, name, text):
        wr(f"{self.t}/bin/{name}", text)
        os.chmod(f"{self.t}/bin/{name}", 0o755)


class Prepare(Case):
    """The first release; the set has both architectures."""

    def setUp(self):
        super().setUp()
        self.w.bundle("0.3.0")
        self.w.images()
        self.args = ["prepare", "0.3.0", "--images", self.w.pub, "--no-image", "arm64", "--first"]

    def test_ready(self):
        out = self.w.ok(*self.args)
        d, host = f"{self.w.rel}/0.3.0", os.uname().nodename
        self.assertTrue(out.endswith(f"""Release 0.3.0 is ready for the first signing (docs/release-keys.md, "Sign a release").
On your usual computer, with stick T in:
  rm -rf /Volumes/T/pass1 /Volumes/T/pass2 && scp -r {host}:{d}/pass1 /Volumes/T/
After it:
  scp /Volumes/T/pass1/*.sig {host}:{d}/in/
  ssh {host} BKO_RELEASES={self.w.rel} {self.w.tree}/stick/release.sh signed 0.3.0
"""), out)
        self.assertIn("bko-backup's tests: 5 passed, 0 failed, 1 ignored\n", out)
        self.assertEqual(sorted(os.listdir(d)), ["from", "images", "in", "made", "pass1", "tests.log"])
        h = sorted(f"backotter-0.3.0-1.{a}.rpm.header" for a in ARCH.values())
        self.assertEqual(sorted(os.listdir(d + "/pass1")), ["SHA256SUMS"] + h)
        self.assertEqual(rd(d + "/pass1/SHA256SUMS").decode(), "".join(f"{sha(rd(f'{d}/pass1/{n}'))}  {n}\n" for n in h))
        self.assertEqual(os.listdir(d + "/in") + os.listdir(f"{self.t}/tmp"), [])
        says = dict(x.split(" ", 1) for x in rd(d + "/from").decode().splitlines() if not x.startswith("image "))
        self.assertEqual({k: says[k] for k in says if k not in ("dpkg", "rpm")}, {
            "commit": self.w.at("files"), "holt_commit": self.w.at("files"), "rustic": "c" * 40, "rustic_core": "d" * 40,
            "rustc": "1.95.0 (59807616e 2026-04-14)", "tools": self.w.at("HEAD"), "host": host, "arches": "amd64 arm64", "no_image": "arm64",
            "number": "1", "test": "no"})
        self.assertRegex(says["dpkg"] + " " + says["rpm"], r"^[0-9.]+ [0-9.]+$")
        for p, x in (("linux", "img"), ("freebsd", "img.xz")):
            new, was = f"backotter-live-{p}-0.3.0-amd64.{x}", f"backotter-live-{p}-dev.1-amd64.{x}"
            self.assertIn(f"image {new} {sha(rd(f'{self.w.pub}/{p}/{was}'))} {was}\n", rd(d + "/from").decode())
            self.assertTrue(os.path.samefile(f"{d}/images/{new}", f"{self.w.pub}/{p}/{was}"))
        self.assertEqual(rd(f"{self.w.work}/tarball.args").decode(), f"--kinds tar,deb,rpm --out {d}.part/made amd64 arm64\n")

    def test_the_unit_tests_run_on_the_sets_commit_with_its_programs(self):
        self.w.ok(*self.args)
        cwd, args, *env = rd(f"{self.t}/home/cargo.ran").decode().splitlines()
        self.assertEqual((os.path.basename(cwd), args), ("backup", "test --locked --offline -- --show-output"))
        for x in ("RUSTUP_TOOLCHAIN=1.95.0", "RUSTUP_AUTO_INSTALL=0", "CARGO_PROFILE_DEV_DEBUG=0", "CARGO_INCREMENTAL=0",
                  f"BKO_BACKUP_TEST_RUSTIC={self.w.work}/backup-bin/linux-{THIS}/rustic-bko", f"BKO_BACKUP_TEST_HOLT={self.w.work}/backup-bin/linux-{THIS}/bko-holt"):
            self.assertIn(x, env)
        self.assertEqual(rd(f"{self.w.rel}/0.3.0/tests.log").decode(), "these are the tests of the set's commit\n" + GOOD_LOG)

    def test_unit_tests_that_prove_nothing(self):
        for log, status, say in (("failures:\n\n---- b stdout ----\nwhy\n" + GOOD_LOG.replace("0 failed", "1 failed"), 101, ("5 passed, 1 failed", "---- b stdout ----\nwhy\n")),
                                 (GOOD_LOG, 1, "(exit 1)"), ("error: no such crate\n", 101, ("0 passed", "no such crate")),
                                 (GOOD_LOG.replace("5 passed", "0 passed"), 0, "0 passed"), ("", 0, "0 passed"),
                                 ("BKO_BACKUP_TEST_HOLT is not set: nothing tested\n" + GOOD_LOG, 0, "without the real programs")):
            with self.subTest(say=say):
                wr(f"{self.t}/home/cargo.out", log)
                wr(f"{self.t}/home/cargo.exit", str(status))
                r = self.w.sh(*self.args)
                self.assertEqual(r.returncode, 3, r.stderr)
                for x in [say] if isinstance(say, str) else say:
                    self.assertIn(x, r.stderr)
                self.assertEqual((self.left(), os.listdir(f"{self.t}/tmp")), ({}, []))

    def test_each_missing_tool(self):
        for name in os.listdir("/usr/bin"):
            os.symlink(f"/usr/bin/{name}", f"{self.t}/bin/{name}")
        for tool, package in (*((t, {"dpkg-deb": "dpkg", "rpmbuild": "rpm", "rpmkeys": "rpm"}.get(t, t)) for t in TOOLS), ("flock", "util-linux")):
            with self.subTest(tool):
                os.rename(f"{self.t}/bin/{tool}", f"{self.t}/away")
                self.refuses((f"missing on this host: {tool}\n", f"apt-get -y install {package}\n"), *self.args, PATH=f"{self.t}/bin")
                os.rename(f"{self.t}/away", f"{self.t}/bin/{tool}")
        for name in ("rpmbuild", "rpm", "cpio"):
            os.unlink(f"{self.t}/bin/{name}")
        self.refuses(("missing on this host: rpmbuild rpm cpio\n", "apt-get -y install rpm cpio\n"), *self.args, PATH=f"{self.t}/bin")

    def test_root(self):
        self.stand_in("id", "#!/bin/sh\necho 0\n")
        self.refuses("not as root", *self.args)

    def test_rust(self):
        wr(f"{self.t}/home/version", "cargo 1.96.0 (x 2026-06-01)\n")
        self.refuses("no Rust 1.95.0", *self.args)
        os.unlink(f"{self.t}/home/.cargo/bin/cargo")
        self.refuses("no Rust 1.95.0", *self.args)

    def test_checkout(self):
        w = self.w
        wr(f"{w.tree}/new", "x")
        self.refuses("has uncommitted files", *self.args)
        w.commit("not-pushed")
        self.refuses("isn't on origin/main", *self.args)
        git(w.tree, "checkout", "-q", "--detach", "later")
        git(w.tree, "config", "remote.origin.url", "https://github.com/other/backotter.git")
        self.refuses("not mchobbit/backotter on github.com", *self.args)
        # (What git makes of it doesn't count, only what is written there.)
        git(w.tree, "config", "remote.origin.url", f"{w.t}/origin")
        self.refuses("not mchobbit/backotter on github.com", *self.args)
        git(w.tree, "remote", "remove", "origin")
        self.refuses("the origin of", *self.args)
        git(w.tree, "remote", "add", "origin", GITHUB)
        os.rename(f"{w.t}/origin", f"{w.t}/away")
        self.refuses("can't fetch origin's main", *self.args)

    def test_test_mode(self):
        w, args = self.w, [*self.args, "--test"]
        self.refuses("has a remote", *args)
        git(w.tree, "remote", "remove", "origin")
        for where in (f"{w.work}/releases", f"{w.work}/x/../releases", "", f"{w.t}/home/backotter-work/releases"):
            r = w.sh(*args, BKO_RELEASES=where)
            self.assertEqual((r.returncode, "is the real releases' folder" in r.stderr), (3, True), r.stderr)
        # A commit that is on no origin is good there.
        w.commit("only-here")
        w.bundle("0.3.0", commit="only-here")
        w.images(holt="only-here")
        says = "TEST release 0.3.0: never sign it with the real keys.\n"
        self.assertIn(says, w.ok(*args))
        self.assertIn("\ntest yes\n", rd(f"{w.rel}/0.3.0/from").decode())
        self.assertTrue(os.path.exists(f"{w.rel}/0.3.0/tests.log"))
        w.sign("0.3.0", 1)
        self.assertIn(says, w.ok("signed", "0.3.0"))
        w.sign("0.3.0", 2)
        self.assertIn(says, w.ok("signed", "0.3.0"))

    def test_commits(self):
        w = self.w
        git(w.tree, "checkout", "-q", "-b", "side")
        w.commit("side")
        git(w.tree, "checkout", "-q", "--detach", "files")
        for kw, say in (({"commit": "side"}, "isn't on origin/main"), ({"commit": "later"}, "isn't on origin/main, or is newer than this checkout"),
                        ({"holt": "later"}, "is neither bko-backup's"), ({"holt": "before"}, "--repo-file")):
            with self.subTest(say):
                w.bundle("0.3.0", **kw)
                self.refuses(say, *self.args)
        gone = {a: {"COMMIT": "e" * 40, "HOLT_COMMIT": "e" * 40} for a in ARCH}
        w.bundle("0.3.0", **gone)
        self.refuses("can't tell whether eeeeeeeeeeee is an ancestor", *self.args)

    def test_the_set(self):
        w = self.w
        for file, text in (("COMMIT", w.at("later")), ("HOLT_COMMIT", w.at("floor")), ("VERSION", "0.3.1"),
                           ("rustic-commit", f"{'e' * 40} (local)\nrustic_core {'d' * 40}\n{RUSTC} {FLAG}\n")):
            with self.subTest(file):
                w.bundle("0.3.0", arm64={file: text + "\n"})
                self.refuses(("two rounds' bundles in one set", "isn't one round's whole set"), *self.args)
        for rustc, say in ((RUSTC.replace("59807616e", "123456789") + " " + FLAG, "more than one Rust"), (RUSTC, "-unroll-runtime=false"), ("", "-unroll-runtime=false")):
            with self.subTest(say):
                w.bundle("0.3.0", arm64={"rustic-commit": f"{'c' * 40} (local)\nrustic_core {'d' * 40}\n{rustc}\n"})
                self.refuses(say, *self.args)
        w.bundle("0.3.1")
        self.refuses("has version 0.3.1, not 0.3.0", *self.args)
        w.bundle("0.3.0", arches=("arm64",))
        self.refuses("nothing for amd64", *self.args)
        w.bundle("0.3.0")
        wr(f"{w.work}/backup-bin/linux-amd64/bko-backup", "other")
        self.refuses("isn't one round's whole set", *self.args)
        w.bundle("0.3.0")
        wr(f"{w.work}/holt-bin/linux/bko-holt", "newer")
        self.refuses("isn't one round's whole set", *self.args)
        shutil.rmtree(f"{w.work}/backup-bin")
        self.refuses("no " + f"{w.work}/backup-bin", *self.args)

    def test_no_arm64(self):
        w = self.w
        w.bundle("0.3.0", arches=("amd64",))
        self.refuses("nothing for arm64", *self.args)
        args = ["prepare", "0.3.0", "--images", w.pub, "--first"]
        w.bundle("0.3.0")
        self.refuses("there is no image for arm64", *args)
        w.ok(*args, "--no-arm64")      # (arm64's programs are there, and left out)
        self.assertEqual(sorted(os.listdir(f"{w.rel}/0.3.0/pass1")), ["SHA256SUMS", "backotter-0.3.0-1.x86_64.rpm.header"])

    def test_keys(self):
        main, spare = release_keys("main", "spare").splitlines()[1:]
        for text in ("# none\n", main + "\n", f"{main}\nspare {main.split()[1]}\n"):
            self.w.merged({"backup/release-keys": text})
            self.refuses("doesn't have the two public keys", *self.args)
        self.w.merged({"backup/release-keys": release_keys("main", "third")})
        # (Found before the user signs: these programs know other keys than this checkout.)
        r = self.w.sh(*self.args)
        self.assertEqual((r.returncode, self.left()), (3, {}))
        self.assertIn("the amd64 tarball's bko-backup wasn't built with this", r.stderr)
        self.w.merged({"backup/release-keys": release_keys("main", "spare"), "stick/backotter-packages.asc": "no key\n"})
        self.refuses("backotter-packages.asc", *self.args)
        os.unlink(f"{self.w.tree}/stick/backotter-packages.asc")
        self.w.merged({})
        self.refuses(("no ", "backotter-packages.asc", "docs/release-keys.md"), *self.args)

    def test_images(self):
        w = self.w
        linux = f"{w.pub}/linux/backotter-live-linux-dev.1-amd64.img"
        w.images(plats=("freebsd",))
        self.refuses("no image for linux", *self.args)
        w.images()
        os.rename(linux, linux + ".xz")
        self.refuses("publish the set again", *self.args)
        w.images()
        wr(linux, "changed")
        self.refuses("isn't what its SHA256SUMS says", *self.args)
        for p in ("linux", "freebsd"):
            w.images()
            wr(f"{w.pub}/{p}/bko-holt.commit", w.at("later") + "\n")
            self.refuses((f"the image for {p} has bko-holt of {w.at('later')[:12]}", "needs new images"), *self.args)
        w.images()
        os.unlink(f"{w.pub}/PUBLISHED.json")
        self.refuses("no PUBLISHED.json", *self.args)
        w.ok("prepare", "0.3.0", "--no-image", "amd64", "--no-image", "arm64", "--first")
        self.assertEqual(os.listdir(f"{w.rel}/0.3.0/images"), [])

    def test_backup_tarball_refuses(self):
        wr(f"{self.w.work}/tarball.fails", "")
        r = self.w.sh(*self.args)
        self.assertEqual((r.returncode, "the set is wrong" in r.stderr, self.left()), (3, True, {}))

    def test_while_it_works(self):
        """The set is locked until the packages are made, and the checkout must stay where it is."""
        w = self.w
        self.stand_in("flock", '#!/bin/sh\n[ "$1" != -s ] || { shift 3; set -- -s -n "$@"; }\nexec /usr/bin/flock "$@"\n')   # (no wait)
        with subprocess.Popen(["/usr/bin/flock", f"{w.work}/backup-bin", "sh", "-c", "echo; read x"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
            p.stdout.readline()
            self.refuses("a refresh holds it", *self.args)
            p.communicate(b"\n")
        wr(f"{w.work}/meanwhile", f"! /usr/bin/flock -n {w.work}/backup-bin true || exit 9\n"
                                  f"git -C {w.tree} -c user.name=t -c user.email=t@invalid commit -q --allow-empty -m other\n")
        r = w.sh(*self.args)
        self.assertEqual((r.returncode, "went to another commit meanwhile" in r.stderr, self.left()), (3, True, {}), r.stderr)

    def test_the_printed_commands_find_the_state(self):
        """BKO_RELEASES is in them unless the state is where release.sh looks by itself."""
        w = self.w
        w.rel = f"{w.work}/releases"
        out = w.ok(*self.args, BKO_RELEASES="")
        self.assertIn(f" BKO_RELEASES={w.rel} {w.tree}/stick/release.sh signed 0.3.0\n", out)
        shutil.rmtree(w.rel)
        os.symlink(w.work, f"{w.t}/home/backotter-work")
        out = w.ok(*self.args, BKO_RELEASES="", BKO_WORK="")
        self.assertIn(":backotter-work/releases/0.3.0/pass1 ", out)
        self.assertNotIn("BKO_RELEASES", out)

    def test_usage(self):
        v, im = "0.3.0", ("--images", self.w.pub)
        for args in ((), ("make", v), ("prepare",), ("prepare", "0.3", *im), ("prepare", "v0.3.0", *im), ("prepare", v), ("prepare", v, "--first"),
                     ("prepare", v, *im, "--no-image", "amd64"), ("prepare", v, *im, "--images-of", "0.2.0"), ("prepare", v, "--images", "/none"),
                     ("prepare", v, *im, "--no-image", "riscv"), ("prepare", v, *im, "--no-arm64", "--no-image", "arm64"), ("prepare", v, *im, "--yes"),
                     ("signed",), ("signed", v, v), ("stage", v), ("stage", v, "host:dir"), ("renewed", "/none"), ("show", v), ("uploaded", "../0.3.0")):
            with self.subTest(args):
                self.assertEqual(self.w.sh(*args).returncode, 2)

    def test_two_at_once(self):
        os.makedirs(self.w.rel)
        with subprocess.Popen(["flock", f"{self.w.rel}/.lock", "sh", "-c", "echo; read x"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
            p.stdout.readline()
            self.refuses("another release.sh works in", *self.args)
            self.assertEqual(self.w.sh("show").returncode, 0)
            p.communicate(b"\n")


class Second(Case):
    """0.3.0 is uploaded."""
    START = "after"

    def setUp(self):
        super().setUp()
        self.args = ["prepare", "0.3.1", "--images", self.w.pub, "--no-image", "arm64"]
        self.w.bundle("0.3.1")
        self.w.images("second")

    def test_first(self):
        self.refuses("the last number is 1", *self.args, "--first")
        shutil.move(f"{self.w.rel}/signed/1", f"{self.t}/stick")
        shutil.move(f"{self.w.rel}/0.3.0", f"{self.t}/folder")
        self.refuses("is empty", *self.args)
        # The folder alone: it was on the site, and its number is used.
        shutil.move(f"{self.t}/folder", f"{self.w.rel}/0.3.0")
        for args in (self.args, [*self.args, "--first"]):
            self.refuses(("0.3.0 is uploaded, and ", "has no list of it", "stick A's folder signed"), *args)
        shutil.move(f"{self.w.rel}/0.3.0", f"{self.t}/folder")
        # Lost, and only the list is back: 0.3.0 isn't forgotten.
        shutil.move(f"{self.t}/stick", f"{self.w.rel}/signed/1")
        for args in (self.args, ["signed", "0.3.0"]):
            self.refuses("0.3.0" if args[0] == "signed" else "0.3.0 was signed, and its folder is gone", *args)
        self.assertIn("0.3.0: number 1, ", self.w.ok("show"))
        self.assertIn("its folder is gone", self.w.ok("show"))
        self.refuses("put the .deb and .rpm files", "uploaded", "0.3.0")
        for f in glob.glob(f"{self.t}/folder/files/*.deb") + glob.glob(f"{self.t}/folder/files/*.rpm"):
            wr(f"{self.w.rel}/0.3.0/files/{os.path.basename(f)}", rd(f))
        deb = f"{self.w.rel}/0.3.0/files/backotter_0.3.0_amd64.deb"
        good = rd(deb)
        wr(deb, good + b"x")
        self.refuses("aren't those of its signed list", "uploaded", "0.3.0")
        wr(deb, good)
        self.resign(1, "stranger")
        self.refuses("neither main nor spare signed", "uploaded", "0.3.0")
        self.resign(1, "main")
        self.w.ok("uploaded", "0.3.0")
        self.w.ok(*self.args)
        self.w.signed("0.3.1")
        self.both_versions()

    def both_versions(self):
        for a, m in ARCH.items():
            text = rd(f"{self.w.rel}/0.3.1/site/deb/dists/stable/main/binary-{a}/Packages").decode()
            self.assertEqual(re.findall(r"^Filename: (.*)$", text, re.M), [f"pool/backotter_{v}_{a}.deb" for v in ("0.3.0", "0.3.1")])
            primary, = glob.glob(f"{self.w.rel}/0.3.1/site/rpm/{m}/repodata/*-primary.xml")
            self.assertEqual(re.findall(r'<location href="(.*?)"', rd(primary).decode()), [f"backotter-{v}-1.{m}.rpm" for v in ("0.3.0", "0.3.1")])

    def test_numbers(self):
        w = self.w
        w.ok(*self.args)
        w.signed("0.3.1")
        w.ok("uploaded", "0.3.1")
        w.bundle("0.3.2")
        args = ["prepare", "0.3.2", *self.args[2:]]
        os.rename(f"{w.rel}/signed/2", f"{self.t}/two")     # (the newest one: no gap shows it)
        self.refuses(("0.3.1 is uploaded, and ", "has no list of it"), *args)
        os.rename(f"{self.t}/two", f"{w.rel}/signed/2")
        os.rename(f"{w.rel}/signed/1", f"{self.t}/one")
        self.refuses("has number 2, and not 1", *args)
        shutil.copytree(f"{w.rel}/signed/2", f"{w.rel}/signed/1")
        self.refuses("signed/1 holds the list number 2", *args)
        shutil.rmtree(f"{w.rel}/signed/1")
        os.rename(f"{self.t}/one", f"{w.rel}/signed/1")
        # Every list that was signed is given to release_manifest.py, not only the last one.
        self.stand_in("python3", f"#!/bin/sh\necho \"$*\" >>{self.t}/ran\nexec {sys.executable} \"$@\"\n")
        w.ok(*args)
        ran = [x for x in rd(f"{self.t}/ran").decode().splitlines() if "release_manifest.py" in x]
        self.assertEqual(len(ran), 1)
        for n in (1, 2):
            self.assertIn(f"--previous {w.rel}/signed/{n}/latest.json", ran[0])

    def test_versions(self):
        self.w.bundle("0.3.0")
        self.refuses("is there already", "prepare", "0.3.0", *self.args[2:])
        self.w.bundle("0.2.9")
        self.refuses("0.2.9 isn't higher than 0.3.0", "prepare", "0.2.9", *self.args[2:])
        self.w.bundle("0.3.0")
        os.rename(f"{self.w.rel}/0.3.0", f"{self.w.rel}/0.3.0.part")
        self.refuses("0.3.0", "prepare", "0.3.0", *self.args[2:])
        os.rename(f"{self.w.rel}/0.3.0.part", f"{self.w.rel}/0.3.0")
        self.w.whole("0.10.0")
        self.w.bundle("0.9.0")
        self.refuses("0.9.0 isn't higher than 0.10.0", "prepare", "0.9.0", *self.args[2:])

    def resign(self, n, key):
        run("minisign", "-S", "-s", f"{K}/{key}.key", "-m", f"{self.w.rel}/signed/{n}/latest.json", "-x", f"{self.w.rel}/signed/{n}/latest.json.minisig")

    def test_signatures_of_earlier_lists(self):
        w = self.w
        sig = f"{w.rel}/signed/1/latest.json.minisig"
        for change in (lambda: self.resign(1, "stranger"), lambda: wr(sig, rd(sig)[:60]), lambda: os.unlink(sig)):
            change()
            self.refuses(("signed these lists in", "signed: 1\n", "Sign the old releases again"), *self.args)
        self.resign(1, "spare")
        w.ok(*self.args)
        w.signed("0.3.1")
        w.ok("uploaded", "0.3.1")
        w.bundle("0.3.2")
        args = ["prepare", "0.3.2", *self.args[2:]]
        self.resign(1, "stranger")      # (an older one, whose packages stay on offer)
        self.refuses("signed: 1\n", *args)
        self.resign(2, "stranger")
        self.refuses("signed: 1 2\n", *args)
        self.resign(2, "main")
        w.ok("withdrawn", "0.3.0")
        self.assertIn("0.3.0 is withdrawn, so that does no harm", w.ok(*args))

    def test_an_earlier_release_has_no_end(self):
        w = self.w
        w.ok(*self.args)
        w.bundle("0.3.2")
        args = ["prepare", "0.3.2", *self.args[2:]]
        self.refuses(("0.3.1 is neither uploaded nor withdrawn: say which", f"rm -r {w.rel}/0.3.1"), *args)
        self.refuses("release.sh signed 0.3.1 comes first", "uploaded", "0.3.1")
        self.refuses(("If you never signed its latest.json: rm -r", "If you did: release.sh signed 0.3.1, then this"), "withdrawn", "0.3.1")
        w.signed("0.3.1")
        self.refuses("0.3.1 is neither uploaded nor withdrawn: say which", *args)
        w.ok("withdrawn", "0.3.1")
        # A withdrawn one's number is used up, and its packages are in no later list.
        w.ok(*args)
        w.signed("0.3.2")
        self.assertEqual(w.doc("0.3.2")["number"], 3)
        self.assertEqual(sorted(os.listdir(f"{w.rel}/0.3.2/site/deb/pool")), sorted(f"backotter_{v}_{a}.deb" for v in ("0.3.0", "0.3.2") for a in ARCH))
        for p in glob.glob(f"{w.rel}/0.3.2/site/**", recursive=True):
            if os.path.isfile(p):
                self.assertNotIn(b"0.3.1", rd(p) if p.endswith((".xml", "Packages")) else b"", p)

    def test_withdrawn_while_the_next_one_is_made(self):
        """Its lists are made once: from then on it is too late to take an older version out of them."""
        w = self.w
        w.ok(*self.args)
        w.sign("0.3.1", 1)
        w.ok("signed", "0.3.1")
        self.refuses(("0.3.1's package lists already have 0.3.0", f"rm -r {w.rel}/0.3.1, then this", "release.sh withdrawn 0.3.1, then this"), "withdrawn", "0.3.0")
        w.sign("0.3.1", 2)
        w.ok("signed", "0.3.1")
        self.refuses("0.3.1's package lists already have 0.3.0", "withdrawn", "0.3.0")
        w.ok("withdrawn", "0.3.1")
        w.ok("withdrawn", "0.3.0")
        w.bundle("0.3.2")
        w.ok("prepare", "0.3.2", *self.args[2:])
        w.signed("0.3.2")
        self.assertEqual(sorted(os.listdir(f"{w.rel}/0.3.2/site/deb/pool")), sorted(f"backotter_0.3.2_{a}.deb" for a in ARCH))

    def test_an_old_package_changed(self):
        w = self.w
        deb = f"{w.rel}/0.3.0/files/backotter_0.3.0_arm64.deb"
        good = rd(deb)
        os.unlink(deb)
        self.refuses("aren't those of its signed list", *self.args)
        wr(deb, good + b"x")
        self.refuses("aren't those of its signed list", *self.args)
        p = f"{w.rel}/signed/1/latest.json"
        wr(p, rd(p).replace(sha(good).encode(), sha(good + b"x").encode()))
        self.refuses("neither main nor spare", *self.args)
        os.unlink(p)
        self.refuses("can't be read as a release's list", *self.args)

    def test_images_of(self):
        w, args = self.w, ("prepare", "0.3.1", "--images-of", "0.3.0", "--no-image", "arm64")
        name = "backotter-live-linux-0.3.0-amd64.img"
        image = f"{w.rel}/0.3.0/files/{name}"
        self.refuses("isn't an uploaded version", "prepare", "0.3.1", "--images-of", "0.2.0", "--no-image", "arm64")
        good = rd(image)
        os.unlink(image)
        self.refuses((f"has no {name} any more", "GitHub's release v0.3.0"), *args)
        wr(image, "changed")
        self.refuses("isn't what the signed list says", *args)
        os.unlink(image)
        wr(image, good)
        w.bundle("0.3.1", commit="later")
        self.refuses("needs new images", *args)
        w.bundle("0.3.1")
        w.ok(*args)
        w.signed("0.3.1")
        entry = [[f for f in d["files"] if f["kind"] == "image"] for d in (w.doc("0.3.0"), w.doc("0.3.1"))]
        self.assertEqual(entry[0], entry[1])
        self.assertEqual(rd(f"{w.rel}/0.3.1/site/release/0.3.0/{name}"), good)
        self.assertEqual(sorted(os.listdir(f"{w.rel}/0.3.1/site/release")), ["0.3.0", "0.3.1", "latest.json", "latest.json.minisig"])
        w.ok("uploaded", "0.3.1")
        w.bundle("0.3.2")       # (and once more, from a release whose own images were an older one's)
        w.ok("prepare", "0.3.2", "--images-of", "0.3.1", "--no-image", "arm64")

    def test_a_new_gpg_key_in_two_releases(self):
        w = self.w
        both, new = ({"stick/backotter-packages.asc": rd(f"{K}/{k}.asc")} for k in ("both", "new"))
        fpr = {k: re.search(r"^fpr:+([0-9A-F]+):", gpg(k, "--with-colons", "--list-keys"), re.M)[1] for k in ("old", "new")}
        w.merged(both)
        out = w.prepare("0.3.1", key="both")
        self.assertIn(f"with the key that installed computers know: {fpr['old']}\n", out)
        w.sign("0.3.1", 1, "new")
        self.refuses(f"isn't a good signature of {w.rel}/0.3.1/pass1/backotter-0.3.1-1.x86_64.rpm.header by {fpr['old']}", "signed", "0.3.1")
        w.sign("0.3.1", 1)
        w.ok("signed", "0.3.1")
        w.sign("0.3.1", 2, "new")
        self.refuses(("in/InRelease", "repomd-aarch64.xml.asc", fpr["old"]), "signed", "0.3.1")
        w.sign("0.3.1", 2)
        w.ok("signed", "0.3.1")
        w.ok("uploaded", "0.3.1")
        w.merged(new)
        time.sleep(1.1)
        self.assertIn(fpr["new"], w.prepare("0.3.2", key="new"))
        w.sign("0.3.2", 1)
        self.refuses("isn't a good signature", "signed", "0.3.2")
        w.signed("0.3.2", "new")

    def test_a_gpg_key_that_nobody_knows(self):
        self.w.merged({"stick/backotter-packages.asc": rd(f"{K}/new.asc")})
        self.assertIn("no installed computer will take the new lists by itself", self.w.prepare("0.3.1", key="new"))
        self.w.signed("0.3.1", "new")

    def test_after(self):
        w = self.w
        self.refuses("no list of 0.3.1", "uploaded", "0.3.1")
        self.assertIn("is uploaded", w.ok("uploaded", "0.3.0"))
        out = w.ok("withdrawn", "0.3.0")
        self.assertIn("0.3.0 is still offered, and automatic updates still install it, until the next release is on the site. Make that one now; "
                      "--images-of saves the image round. Don't delete 0.3.0's files from the site: system updates would fail.\n", out)
        self.refuses("stays so", "uploaded", "0.3.0")
        self.refuses("0.3.0 is withdrawn", "stage", "0.3.0", f"{self.t}/site")
        w.ok(*self.args)
        self.assertRegex(w.ok("show"), r"\A0\.3\.0: number 1, 20\d\d-\S+Z, withdrawn\n0\.3\.1: number 2, -, waits for the first signing\. Next: release\.sh signed 0\.3\.1\n\Z")

    def test_renewed(self):
        """main is lost: the spare is main, and there is a new spare."""
        w = self.w
        w.ok(*self.args)
        w.signed("0.3.1")
        w.ok("uploaded", "0.3.1")
        w.merged({"backup/release-keys": release_keys("spare", "third")})
        w.bundle("0.3.2")
        self.refuses("signed: 1 2\n", "prepare", "0.3.2", *self.args[2:])
        t = f"{self.t}/T"
        for n in "12":
            wr(f"{t}/{n}/latest.json.minisig", "x")
        self.refuses("isn't a signature of", "renewed", t)
        for n in "12":
            run("minisign", "-S", "-s", f"{K}/{'spare' if n == '1' else 'main'}.key", "-m", f"{w.rel}/signed/{n}/latest.json", "-x", f"{t}/{n}/latest.json.minisig")
        self.refuses(f"{t}/2/latest.json.minisig isn't a signature of", "renewed", t)     # (and 1 isn't replaced)
        run("minisign", "-S", "-s", f"{K}/spare.key", "-m", f"{w.rel}/signed/2/latest.json", "-x", f"{t}/2/latest.json.minisig")
        out = w.ok("renewed", t)
        self.assertTrue(out.endswith(f"""1 (0.3.0): renewed
2 (0.3.1): renewed
Now replace these files of the site:
  release/0.3.0/latest.json.minisig, by {t}/1/latest.json.minisig
  release/0.3.1/latest.json.minisig, by {t}/2/latest.json.minisig
  release/latest.json.minisig, by {t}/2/latest.json.minisig
"""), out)
        for n, v in (("1", "0.3.0"), ("2", "0.3.1")):
            for f in (f"signed/{n}", f"{v}/site/release/{v}", f"{v}/site/release"):
                self.assertEqual(rd(f"{w.rel}/{f}/latest.json.minisig"), rd(f"{t}/{n}/latest.json.minisig"))
        wr(f"{t}/3/latest.json.minisig", "x")
        self.refuses("a number in", "renewed", t)
        os.mkdir(f"{self.t}/empty")
        self.refuses("must hold N/latest.json.minisig", "renewed", f"{self.t}/empty")


class Signed(Case):
    """0.3.0, the first release, is prepared."""

    def setUp(self):
        super().setUp()
        self.w.prepare("0.3.0")
        self.d = f"{self.w.rel}/0.3.0"

    def test_whole(self):
        w, d = self.w, self.d
        host = os.uname().nodename
        said = f"scp -r {host}:{d}/pass1 /Volumes/T/\n"
        self.assertIn(said, w.ok("signed", "0.3.0"))      # (nothing signed yet: prepare's words again)
        w.sign("0.3.0", 1)
        os.unlink(f"{d}/in/backotter-0.3.0-1.x86_64.rpm.header.sig")
        self.assertNotIn("aarch64.rpm.header.sig isn't", self.refuses(("x86_64.rpm.header.sig isn't there", "Sign pass 1 again", said), "signed", "0.3.0"))
        w.sign("0.3.0", 1)
        out = w.ok("signed", "0.3.0")
        self.assertEqual(out, f"""Release 0.3.0 is ready for the second signing (docs/release-keys.md, "Sign a release").
On your usual computer, with stick T in:
  rm -rf /Volumes/T/pass1 /Volumes/T/pass2 && scp -r {host}:{d}/pass2 /Volumes/T/
After it:
  scp /Volumes/T/pass2/latest.json.minisig /Volumes/T/pass2/InRelease /Volumes/T/pass2/*.asc {host}:{d}/in/
  ssh {host} BKO_RELEASES={w.rel} {w.tree}/stick/release.sh signed 0.3.0
""")
        was = self.left()
        self.assertEqual(w.ok("signed", "0.3.0"), out)      # (again, with nothing signed: the same words)
        self.assertEqual(self.left(), was)
        lists = ["Release", "latest.json", "repomd-aarch64.xml", "repomd-x86_64.xml"]
        self.assertEqual(sorted(os.listdir(d + "/pass2")), sorted(["SHA256SUMS", *lists]))
        self.assertEqual(rd(d + "/pass2/SHA256SUMS").decode(), "".join(f"{sha(rd(f'{d}/pass2/{n}'))}  {n}\n" for n in lists))
        doc = w.doc("0.3.0")
        self.assertEqual((doc["number"], doc["version"], doc["date"], doc["no_image"]), (1, "0.3.0", rd(d + "/date").decode().strip(), ["arm64"]))
        self.assertEqual({f["name"]: f["sha256"] for f in doc["files"]}, {n: sha(b) for n, b in tree(d + "/files").items() if n != "SHA256SUMS"})
        for a in ARCH.values():     # the .rpm files are signed, and the .deb files as they were
            n = f"backotter-0.3.0-1.{a}.rpm"
            self.assertNotEqual(rd(f"{d}/files/{n}"), rd(f"{d}/made/{n}"))
        self.assertEqual(rd(d + "/files/backotter_0.3.0_amd64.deb"), rd(d + "/made/backotter_0.3.0_amd64.deb"))

        w.sign("0.3.0", 2)
        out = w.ok("signed", "0.3.0")
        self.assertEqual(out, "All four signatures are good: you can shut down the offline PC.\n0.3.0 is signed and ready. To a staging site:\n"
                              f"  BKO_RELEASES={w.rel} {w.tree}/stick/release.sh stage 0.3.0 DEST\n")
        site = tree(d + "/site")
        names = [f["name"] for f in doc["files"]]
        x = [n for n in site if re.search(r"/repodata/[0-9a-f]{64}-|/by-hash/", n)]
        self.assertEqual(len(x), 2 * 3 + 2)
        self.assertEqual(sorted(set(site) - set(x)), sorted([
            "sh", "release/latest.json", "release/latest.json.minisig", "key/backotter-packages.asc", "key/backotter-main.pub", "key/backotter-spare.pub",
            *(f"release/0.3.0/{n}" for n in (*names, "SHA256SUMS", "latest.json", "latest.json.minisig", "sh")),
            "deb/backotter.sources", "deb/dists/stable/InRelease", "rpm/backotter.repo",
            *(f"deb/pool/backotter_0.3.0_{a}.deb" for a in ARCH), *(f"deb/dists/stable/main/binary-{a}/Packages" for a in ARCH),
            *(f"rpm/{a}/{n}" for a in ARCH.values() for n in (f"backotter-0.3.0-1.{a}.rpm", "repodata/repomd.xml", "repodata/repomd.xml.asc"))]))
        for n in names:
            self.assertEqual(site[f"release/0.3.0/{n}"], rd(f"{d}/files/{n}"))
        self.assertEqual(site["sh"], site["release/0.3.0/sh"])
        self.assertIn(f"release 1 0.3.0 {doc['date']}\n".encode(), site["sh"])
        for n, src in (("deb/backotter.sources", "backotter.sources"), ("rpm/backotter.repo", "backotter.repo"), ("key/backotter-packages.asc", "backotter-packages.asc")):
            self.assertEqual(site[n], rd(f"{w.tree}/stick/{src}"))
        for k in ("main", "spare"):
            self.assertEqual(site[f"key/backotter-{k}.pub"].splitlines()[1], rd(f"{K}/{k}.pub").splitlines()[1])
        run("minisign", "-V", "-p", f"{d}/site/key/backotter-main.pub", "-x", f"{d}/site/release/latest.json.minisig", "-m", f"{d}/site/release/latest.json")
        self.assertEqual(tree(f"{w.rel}/signed"), {f"1/{n}": site[f"release/{n}"] for n in ("latest.json", "latest.json.minisig")})
        was = self.left()
        self.assertEqual(w.ok("signed", "0.3.0"), out.split("\n", 1)[1])
        self.assertEqual(self.left(), was)
        self.assertRegex(w.ok("show"), r"\A0\.3\.0: number 1, \S+, signed and ready\. Next: release\.sh stage 0\.3\.0 DEST")

    def test_signatures_of_the_first_pass(self):
        w, d, x, a = self.w, self.d, "backotter-0.3.0-1.x86_64.rpm.header.sig", "backotter-0.3.0-1.aarch64.rpm.header.sig"
        w.sign("0.3.0", 1, "strange")
        self.refuses((f"{x} isn't a good", f"{a} isn't a good"), "signed", "0.3.0")
        w.sign("0.3.0", 1)
        good = rd(f"{d}/in/{x}")
        shutil.copy(f"{d}/in/{a}", f"{d}/in/{x}")       # (a good signature of another file)
        self.assertNotIn(a + " ", self.refuses(f"{x} isn't a good", "signed", "0.3.0"))
        wr(f"{d}/in/{x}", good[:-3])
        self.refuses(f"{x} isn't a good", "signed", "0.3.0")
        wr(f"{d}/in/{x}", good)
        # rpm has the last word, and then the bytes.
        self.stand_in("rpmkeys", "#!/bin/sh\ncase $* in *--import*) exit;; esac\necho x:\necho '    Header V4 RSA/SHA512 Signature, key ID 1: NOT OK'\nexit 1\n")
        self.signed_is_refused("rpm doesn't take the signed backotter-0.3.0-1.aarch64.rpm:")
        self.stand_in("rpmkeys", "#!/bin/sh\ncase $* in *--import*) exit;; esac\necho x:\necho '    Header V4 RSA/SHA512 Signature, key ID 1: OK'\n")
        self.stand_in("python3", f"#!/bin/sh\n{sys.executable} \"$@\" || exit\n"
                                 "case \"$*\" in *' insert '*) for f; do :; done; echo x >>\"$f\";; esac\n")
        self.signed_is_refused("changed in more than its signature")
        for n in ("rpmkeys", "python3"):
            os.unlink(f"{self.t}/bin/{n}")
        w.ok("signed", "0.3.0")

    def signed_is_refused(self, text):
        r = self.w.sh("signed", "0.3.0")
        self.assertEqual((r.returncode, text in r.stderr, os.path.exists(f"{self.d}/pass2")), (3, True, False), r.stderr)

    def test_signatures_of_the_second_pass(self):
        w, d = self.w, self.d
        w.sign("0.3.0", 1)
        w.ok("signed", "0.3.0")
        w.sign("0.3.0", 2, "strange", "stranger")
        four = ("latest.json.minisig", "InRelease", "repomd-x86_64.xml.asc", "repomd-aarch64.xml.asc")
        self.refuses(("Don't sign again", "signed/1", *(f"in/{n}" for n in four)), "signed", "0.3.0")
        w.sign("0.3.0", 2)
        good = {n: rd(f"{d}/in/{n}") for n in four}
        for n in four:
            with self.subTest(n):
                os.unlink(f"{d}/in/{n}")
                said = self.refuses(f"in/{n}", "signed", "0.3.0")
                self.assertEqual(said.count(f"{d}/in/"), 1)
                wr(f"{d}/in/{n}", good[four[3] if n == four[2] else n][: None if n == four[2] else -20])
                self.refuses(f"in/{n}", "signed", "0.3.0")
                wr(f"{d}/in/{n}", good[n])
        for n in ("InRelease", "repomd-x86_64.xml.asc"):    # (gpgv passes over this; apt doesn't)
            wr(f"{d}/in/{n}", b"junk\n" + good[n])
            self.refuses(f"in/{n}", "signed", "0.3.0")
            wr(f"{d}/in/{n}", good[n])
        # Rightly signed, but not our text.
        wr(f"{self.t}/Release", rd(f"{d}/pass2/Release") + b"Valid-Until: never\n")
        gpg("old", "--output", f"{d}/in/InRelease", "--clear-sign", f"{self.t}/Release")
        self.refuses("in/InRelease", "signed", "0.3.0")
        wr(f"{d}/in/InRelease", good["InRelease"])
        other = f"{w.rel}/signed/1"
        wr(f"{other}/latest.json", rd(f"{d}/pass2/latest.json") + b"\n")
        self.refuses("signed/1 holds another list than 0.3.0's", "signed", "0.3.0")
        shutil.rmtree(other)
        run("minisign", "-S", "-s", f"{K}/spare.key", "-m", f"{d}/pass2/latest.json", "-x", f"{d}/in/latest.json.minisig")
        w.ok("signed", "0.3.0")

    def test_an_image_that_was_written_to(self):
        w, d = self.w, self.d
        w.sign("0.3.0", 1)
        image = glob.glob(f"{d}/images/*linux*")[0]
        good = rd(image)
        wr(image, "changed")
        r = w.sh("signed", "0.3.0")
        self.assertEqual((r.returncode, "isn't what SHA256SUMS says" in r.stderr, os.path.exists(f"{d}/pass2")), (3, True, False), r.stderr)
        wr(image, good)
        w.ok("signed", "0.3.0")
        w.sign("0.3.0", 2)
        wr(image, "changed")
        r = w.sh("signed", "0.3.0")
        self.assertEqual((r.returncode, "isn't what was signed any more" in r.stderr, os.path.exists(f"{d}/site")), (3, True, False), r.stderr)
        w.ok("withdrawn", "0.3.0")      # (as it says: its list was signed)

    def test_a_site_that_changed(self):
        """Each file of a signed list, and an image through its other name in the --images folder."""
        w, to = self.w, f"{self.t}/site"
        w.sign("0.3.0", 1)
        w.ok("signed", "0.3.0")
        w.sign("0.3.0", 2)
        p = f"{self.d}/repo/deb/dists/stable/main/binary-amd64/Packages"
        good = rd(p)
        wr(p, good.replace(b"Version: 0.3.0", b"Version: 0.3.9"))
        r = w.sh("signed", "0.3.0")
        self.assertEqual((r.returncode, "binary-amd64/Packages: FAILED" in r.stderr, os.path.exists(f"{self.d}/site")), (3, True, False), r.stderr)
        wr(p, good)
        w.ok("signed", "0.3.0")
        site = f"{self.d}/site"
        for p in (glob.glob(f"{w.pub}/linux/*.img") + glob.glob(f"{site}/rpm/x86_64/repodata/*-other.xml") + glob.glob(f"{site}/rpm/aarch64/*.rpm")
                  + glob.glob(f"{site}/deb/pool/*_arm64.deb") + glob.glob(f"{site}/deb/dists/stable/main/binary-arm64/by-hash/SHA256/*")):
            with self.subTest(p):
                good = rd(p)
                wr(p, good + b"x")
                self.refuses("isn't what was signed any more", "stage", "0.3.0", to)
                self.assertFalse(os.path.exists(to))
                wr(p, good)
        # A lost image is one too, until the release is on the site.
        image, = glob.glob(f"{site}/release/0.3.0/backotter-live-linux-*")
        os.unlink(image)
        self.refuses("isn't what was signed any more", "stage", "0.3.0", to)
        w.ok("uploaded", "0.3.0")
        w.ok("stage", "0.3.0", to)

    def test_the_checkout_moved(self):
        w = self.w
        w.sign("0.3.0", 1)
        wr(f"{w.tree}/stick/backotter-get.sh", RS.STAND_IN + "# changed\n")
        self.refuses("has uncommitted files", "signed", "0.3.0")
        tools = w.at("HEAD")
        w.commit("other")
        self.refuses(f"git checkout --detach {tools}", "signed", "0.3.0")
        git(w.tree, "checkout", "-q", "--detach", tools)
        w.ok("signed", "0.3.0")
        w.sign("0.3.0", 2)
        git(w.tree, "checkout", "-q", "--detach", "other")
        self.refuses(f"git checkout --detach {tools}", "signed", "0.3.0")

    def test_the_clock(self):
        w = self.w
        w.signed("0.3.0")
        w.ok("uploaded", "0.3.0")
        w.prepare("0.3.1")
        w.sign("0.3.1", 1)
        last = w.doc("0.3.0")["date"]
        self.stand_in("date", f"#!/bin/sh\n[ \"$*\" != '-u +%FT%TZ' ] || {{ cat {self.t}/now; exit; }}\nexec /usr/bin/date \"$@\"\n")
        for now in ("2020-01-01T00:00:00Z", last):
            wr(f"{self.t}/now", now + "\n")
            r = w.sh("signed", "0.3.1")
            self.assertEqual((r.returncode, f"clock says {now}" in r.stderr, os.path.exists(f"{w.rel}/0.3.1/date")), (3, True, False), r.stderr)
        os.unlink(f"{self.t}/bin/date")
        w.ok("signed", "0.3.1")

    def test_killed_between_each_two_renames(self):
        """kill -9 after each `mv`; the same command then gives the same bytes as one run."""
        w, d = self.w, self.d
        w.sign("0.3.0", 1)
        wr(d + "/date", "2027-01-15T10:00:00Z\n")
        self.stand_in("mv", f"""#!/bin/sh
/usr/bin/mv "$@" || exit
n=$(cat {self.t}/left); echo $((n - 1)) >{self.t}/left
[ "$n" != 1 ] || kill -9 $PPID
""")

        def through(kill):
            """Both steps from here, killed after KILL renames; what comes out, and whether it was killed."""
            wr(f"{self.t}/left", str(kill))
            killed = 0
            for step in (1, 2):
                r = w.sh("signed", "0.3.0")
                if r.returncode == -signal.SIGKILL:
                    killed += 1
                    r = w.sh("signed", "0.3.0")
                self.assertEqual(r.returncode, 0, r.stderr)
                if step == 1:
                    for n, b in sigs.items():
                        wr(f"{d}/in/{n}", b)
            return {n: x for n, x in self.left().items() if "/in/" not in n}, killed
        sigs = {}
        shutil.copytree(w.rel, f"{self.t}/start", symlinks=True)
        w.ok("signed", "0.3.0")
        w.sign("0.3.0", 2)
        sigs = {n: rd(f"{d}/in/{n}") for n in ("latest.json.minisig", "InRelease", "repomd-x86_64.xml.asc", "repomd-aarch64.xml.asc")}

        def again():
            shutil.rmtree(w.rel)
            shutil.copytree(f"{self.t}/start", w.rel, symlinks=True)
        again()
        want, _ = through(99)
        for kill in range(1, 9):
            again()
            got, killed = through(kill)
            self.assertEqual(sorted(got), sorted(want))
            self.assertEqual([n for n in want if got[n] != want[n]], [])
            if not killed:
                break
        self.assertEqual(kill, 5)       # files, pass2; signed/1, site: then none was left to kill

    def test_stage(self):
        w, to = self.w, f"{self.t}/site"
        self.refuses("has no site yet", "stage", "0.3.0", to)
        w.signed("0.3.0")
        self.stand_in("rsync", f"#!/bin/sh\ncat >{self.t}/in\ncase \" $* \" in *' -rcn '*) ;; *' -rt '*) cat {self.t}/in; echo --; esac >>{self.t}/log\n"
                               f"exec /usr/bin/rsync \"$@\" <{self.t}/in\n")
        self.assertEqual(w.ok("stage", "0.3.0", to), f"0.3.0 is in {to}\n")
        self.assertEqual(tree(to), tree(self.d + "/site"))
        first, *rest = (x.split("\n")[:-1] for x in rd(f"{self.t}/log").decode().split("--\n")[:-1])
        v = "release/0.3.0"
        self.assertEqual(rest, [
            ["key/backotter-packages.asc", "key/backotter-main.pub", "key/backotter-spare.pub", "deb/backotter.sources", "rpm/backotter.repo",
             "deb/dists/stable/main/binary-amd64/Packages", "deb/dists/stable/main/binary-arm64/Packages"], ["deb/dists/stable/InRelease"],
            *([f"rpm/{a}/repodata/repomd.xml{x}"] for a in ("x86_64", "aarch64") for x in (".asc", "")),
            [f"{v}/latest.json.minisig"], [f"{v}/latest.json"], [f"{v}/sh"], ["release/latest.json.minisig"], ["release/latest.json"], ["sh"]])
        for n in first:
            self.assertRegex(n, r"\A(release/0\.3\.0/(backotter[-_]\S+|SHA256SUMS)|deb/pool/\S+|deb/\S+/by-hash/SHA256/[0-9a-f]{64}|rpm/[^/]+/\S+\.rpm|rpm/[^/]+/repodata/[0-9a-f]{64}-\w+\.xml)\Z")
        self.assertEqual(w.ok("stage", "0.3.0", to), f"0.3.0 is in {to}\n")     # (again: a killed one is run again)

        # The next one beside it: the old files stay.
        w.ok("uploaded", "0.3.0")
        w.whole("0.3.1")
        by_hash = glob.glob(f"{to}/deb/dists/stable/main/binary-*/by-hash/SHA256/*")
        w.ok("stage", "0.3.1", to)
        for p in by_hash + [f"{to}/release/0.3.0/sh"]:
            self.assertTrue(os.path.exists(p))
        self.assertEqual({n: b for n, b in tree(to).items() if n in tree(f"{w.rel}/0.3.1/site")}, tree(f"{w.rel}/0.3.1/site"))
        was = tree(to)
        # A stage that was killed after InRelease: latest.json is the old one.
        shutil.copytree(to, f"{self.t}/half")
        shutil.copy(f"{self.d}/site/release/latest.json", f"{self.t}/half/release/latest.json")
        self.refuses("has the package lists of a later release than 0.3.0", "stage", "0.3.0", f"{self.t}/half")
        self.refuses("an older site would turn computers back", "stage", "0.3.0", to)
        wr(f"{to}/deb/pool/backotter_0.3.0_amd64.deb", "other bytes")
        was["deb/pool/backotter_0.3.0_amd64.deb"] = b"other bytes"
        self.assertNotIn("0.3.1_", self.refuses(("a published file never changes", "deb/pool/backotter_0.3.0_amd64.deb"), "stage", "0.3.1", to))
        self.assertEqual(tree(to), was)


class TheDocsLines(Case):
    """The signing lines of docs/release-keys.md, as testvm/make-test-release.sh takes them out of it."""

    def setUp(self):
        super().setUp()
        self.w.prepare("0.3.0")
        self.d, self.m = f"{self.w.rel}/0.3.0", f"{self.t}/media"
        run(f"{REPO}/testvm/make-test-release.sh", "--lines", self.t)
        for n in ("A/signed", "A2/signed", "T"):
            os.makedirs(f"{self.m}/{n}")
        wr(f"{self.m}/A/keys/backotter-packages.secret.asc", gpg("old", "--armor", "--export-secret-keys", NAME))
        for k in ("main.key", "main.pub", "spare.pub"):
            wr(f"{self.m}/A/keys/backotter-{k}", rd(f"{K}/{k}"))
        self.start()
        self.addCleanup(self.stop)

    def start(self):
        """The live system, just started.  (Its agent's socket needs a short path.  Not HOME/.gnupg: gpg takes that for
        the usual one, and gives the keys to the login's own agent.)"""
        self.home = tempfile.mkdtemp(prefix="bko-pc.", dir="/tmp")
        os.mkdir(self.home + "/gnupg", 0o700)

    def stop(self):
        run("gpgconf", "--kill", "all", env={**os.environ, "GNUPGHOME": self.home + "/gnupg"})
        shutil.rmtree(self.home)

    def to_t(self, n):
        shutil.copytree(f"{self.d}/pass{n}", f"{self.m}/T/pass{n}")

    def types(self, name, **env):
        """How often the lines say DONE."""
        r = subprocess.run(["bash", f"{self.t}/{name}.sh"], capture_output=True, text=True, cwd="/", timeout=120,
                           env={**os.environ, "MEDIA": self.m, "HOME": self.home, "GNUPGHOME": self.home + "/gnupg", **env})
        return r.stdout.splitlines().count("DONE")

    def back(self, n, *names):
        for x in names or (x for x in os.listdir(f"{self.m}/T/pass{n}") if x.endswith(".sig")):
            shutil.copy(f"{self.m}/T/pass{n}/{x}", f"{self.d}/in/")

    def test_a_release(self):
        self.to_t(1)
        wr(f"{self.m}/T/pass1/extra.header", b"\x8e\xad\xe8\x01 a stranger's")
        self.assertEqual(self.types("pass1"), 1)
        self.assertEqual(len(os.listdir(f"{self.home}/gnupg/private-keys-v1.d")), 1)   # (and not in the login's own)
        self.assertEqual(sorted(x for x in os.listdir(f"{self.m}/T/pass1") if x.endswith(".sig")), sorted(f"backotter-0.3.0-1.{a}.rpm.header.sig" for a in ARCH.values()))
        self.back(1)
        self.w.ok("signed", "0.3.0")
        self.to_t(2)
        self.assertEqual(self.types("pass2"), 2)    # (sticks A and A2)
        four = ("latest.json.minisig", "InRelease", "repomd-x86_64.xml.asc", "repomd-aarch64.xml.asc")
        kept = tree(f"{self.m}/A/signed/1")
        self.assertEqual(kept, tree(f"{self.m}/A2/signed/1"))
        self.assertEqual(sorted(kept), sorted((*four, "latest.json", "Release", "repomd-x86_64.xml", "repomd-aarch64.xml")))

        # T is lost on the way back, and the PC was started again: nothing is signed twice, all four come from A.
        shutil.rmtree(f"{self.m}/T/pass2")
        self.stop()
        self.start()
        self.to_t(2)
        self.assertEqual(self.types("pass2"), 0)
        self.assertEqual([n for n in four if os.path.exists(f"{self.m}/T/pass2/{n}")], [])
        self.assertEqual(self.types("back", N="1"), 1)
        self.back(2, *four)
        self.assertIn("All four signatures are good", self.w.ok("signed", "0.3.0"))

    def test_a_list_in_a_headers_place(self):
        self.to_t(1)
        p, n = f"{self.m}/T/pass1", "backotter-0.3.0-1.x86_64.rpm.header"
        wr(f"{p}/{n}", "<repomd/>\n")
        wr(f"{p}/SHA256SUMS", "".join(f"{sha(rd(f'{p}/{x}'))}  {x}\n" for x in sorted(os.listdir(p)) if x != "SHA256SUMS"))
        self.assertEqual(self.types("pass1"), 0)
        self.assertEqual([x for x in os.listdir(p) if x.endswith(".sig")], [])
        self.assertFalse(os.path.exists(f"{self.home}/sign1/{n}.sig"))


class Words(unittest.TestCase):
    def test_nothing_here_uploads(self):
        """No word of release.sh asks or writes to another computer, but for the fetch."""
        text = re.sub(r"(?m)^\s*#.*$", "", rd(f"{REPO}/stick/release.sh").decode())
        text = re.sub(r"(?s)cat <<END\n.*?\nEND\n", "", text)
        self.assertEqual(re.findall(r"\b(?:curl|wget|ssh|scp|sftp|gh|push)\b.*", text), [])
        self.assertEqual(len(re.findall(r"\bfetch -q origin main\b", text)), 1)

    def test_the_docs_lines_are_there(self):
        with tempfile.TemporaryDirectory() as t:
            run("bash", f"{REPO}/testvm/make-test-release.sh", "--lines", t)
            self.assertEqual(sorted(os.listdir(t)), ["back.sh", "pass1.sh", "pass2.sh"])
            self.assertEqual(rd(f"{t}/pass2.sh").decode().splitlines()[0], "A=$MEDIA/A T=$MEDIA/T")
            self.assertNotIn(b"$USER", b"".join(rd(f"{t}/{n}") for n in os.listdir(t)))


if __name__ == "__main__":
    unittest.main()
