"""stick/release_manifest.py: latest.json from a folder of release files (docs/design/distribution.md,
"Built (DI3)").  No host is needed.  Small stand-ins: a tarball of three short programs, and a .deb
and .rpm that are a few bytes with xz streams between.

The script runs from a tree of its own, whose backup/release-keys has two made-up keys: nobody has
their secret halves, and nothing here checks a signature.  Two tests read this tree's backup/: that
its manifest fixture is what render() writes, and that backup/vendor is unchanged.
"""

import base64
import hashlib
import importlib.util
import io
import json
import lzma
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_backup_package as BP  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
TOOL = os.path.join(REPO, "stick", "release_manifest.py")
MAIN, SPARE = (base64.b64encode(b"Ed" + who.ljust(40, b".")).decode() for who in (b"TEST ONLY main", b"TEST ONLY spare"))
KEYS = f"# made up, for a test\nmain {MAIN}\nspare {SPARE}\n"
DATE = "2027-01-15T10:00:00Z"
GITHUB = "https://github.com/mchobbit/backotter/releases/download"
LINUX = "backotter-live-linux-0.3.0-amd64.img"
BSD = "backotter-live-freebsd-0.2.9-amd64.img.xz"


def load():
    spec = importlib.util.spec_from_file_location("release_manifest", TOOL)
    m = importlib.util.module_from_spec(spec)
    was, sys.dont_write_bytecode = sys.dont_write_bytecode, True
    try:
        spec.loader.exec_module(m)
    finally:
        sys.dont_write_bytecode = was
    return m


def rd(p):
    with open(p, "rb") as f:
        return f.read()


def wr(p, data):
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())


def sha(b):
    return hashlib.sha256(b).hexdigest()


def programs(arch, keys=KEYS, tag=""):
    return {"bko-backup": f"\x7fELF {arch}{tag} {keys} end".encode(), "bko-holt": f"\x7fELF holt {arch}".encode() * 50,
            "rustic-bko": f"\x7fELF rustic {arch}".encode() * 70}


def tar(top, files):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as t:
        for name, data in files.items():
            m = tarfile.TarInfo(f"{top}/{name}")
            m.size = len(data)
            t.addfile(m, io.BytesIO(data))
    return out.getvalue()


def package(progs):
    """As a .deb or .rpm to this tool: a short stream first, then six bytes that only look like one."""
    return b"head" + lzma.compress(b"control") + b"\xfd7zXZ\0 no" + lzma.compress(b"cpio" + b"--".join(progs.values())) + b"tail"


def bundle(arch, version="0.3.0", **kw):
    p, top = programs(arch, **kw), f"backotter-backup-{version}-linux-{arch}"
    return {top + ".tar": tar(top, {f"linux-{arch}/{n}": b for n, b in p.items()}),
            f"backotter_{version}_{arch}.deb": package(p),
            f"backotter-{version}-1.{ {'amd64': 'x86_64', 'arm64': 'aarch64'}[arch]}.rpm": package(p)}


class ToolCase(unittest.TestCase):
    def setUp(self):
        self.t = os.path.realpath(tempfile.mkdtemp(prefix="bko-manifest."))
        self.addCleanup(shutil.rmtree, self.t)
        self.tool = os.path.join(self.t, "tree", "stick", "release_manifest.py")
        wr(self.tool, rd(TOOL))
        self.keys(KEYS)
        self.dir, self.out = os.path.join(self.t, "rel"), os.path.join(self.t, "latest.json")
        self.files = {**bundle("amd64"), LINUX: b"raw image", BSD: b"xz image"}

    def keys(self, text):
        wr(os.path.join(self.t, "tree", "backup", "release-keys"), text)

    def fill(self, folder=None, more="", files=None):
        folder, files = folder or self.dir, files or self.files
        shutil.rmtree(folder, ignore_errors=True)
        for n, b in files.items():
            wr(os.path.join(folder, n), b)
        wr(os.path.join(folder, "SHA256SUMS"), "".join(f"{sha(b)}  {n}\n" for n, b in files.items()) + more)

    def run_tool(self, *args, folder=None, version="0.3.0", date=DATE, out=None, umask=0o022, number=("--first",)):
        return subprocess.run([sys.executable, self.tool, "--version", version, "--date", date, *number, *args,
                               "--out", out or self.out, folder or self.dir],
                              capture_output=True, text=True, timeout=60, preexec_fn=lambda: os.umask(umask))

    def made(self, *args, **kw):
        r = self.run_tool(*args, **kw)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return json.loads(rd(kw.get("out") or self.out))

    def refuses(self, *texts, args=(), code=2, **kw):
        """Exit 2 (CODE), each of TEXTS on standard error, and nothing written."""
        r = self.run_tool(*args, **kw)
        self.assertEqual((r.returncode, r.stdout), (code, ""), r.stderr)
        for x in texts:
            self.assertIn(x, r.stderr)
        self.assertFalse(os.path.lexists(kw.get("out") or self.out))
        self.assertEqual([n for n in os.listdir(self.t) if n.endswith(".part")], [])
        return r.stderr


class Writes(ToolCase):
    def test_whole(self):
        self.fill()
        r = self.run_tool()
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        for x in ("release 1, version 0.3.0, 5 files", f"main {MAIN}", f"spare {SPARE}", "docs/release-keys.md"):
            self.assertIn(x, r.stdout)

        def entry(kind, platform, version, name, url):
            return {"kind": kind, "platform": platform, "arch": "amd64", "version": version, "name": name,
                    "size": len(self.files[name]), "sha256": sha(self.files[name]), "url": f"{url}/{name}"}
        site = "https://kotter.dev/release/0.3.0"
        want = {"format": "backotter-release", "schema": 1, "number": 1, "version": "0.3.0", "date": DATE, "files": [
            entry("tar", "linux", "0.3.0", "backotter-backup-0.3.0-linux-amd64.tar", site),
            entry("deb", "linux", "0.3.0", "backotter_0.3.0_amd64.deb", site),
            entry("rpm", "linux", "0.3.0", "backotter-0.3.0-1.x86_64.rpm", site),
            entry("image", "linux", "0.3.0", LINUX, GITHUB + "/v0.3.0"),
            entry("image", "freebsd", "0.2.9", BSD, GITHUB + "/v0.2.9")],
            "no_image": [], "keys": [f"main {MAIN}", f"spare {SPARE}"]}
        self.assertEqual(rd(self.out).decode(), json.dumps(want, indent=1) + "\n")

    def test_order_of_files(self):
        self.files.update(bundle("arm64"))
        self.files["backotter-live-linux-0.3.0-arm64.img"] = b"arm"
        self.files["backotter-live-dragonfly-0.3.0-amd64.img.xz"] = b"dfly"
        self.fill()
        self.assertEqual([(f["kind"], f["platform"], f["arch"]) for f in self.made()["files"]], [
            ("tar", "linux", "amd64"), ("tar", "linux", "arm64"), ("deb", "linux", "amd64"), ("deb", "linux", "arm64"),
            ("rpm", "linux", "amd64"), ("rpm", "linux", "arm64"), ("image", "linux", "amd64"), ("image", "linux", "arm64"),
            ("image", "dragonfly", "amd64"), ("image", "freebsd", "amd64")])

    def test_same_input_same_bytes(self):
        self.fill()
        other = os.path.join(self.t, "b", "other")
        self.fill(other, files=dict(reversed(self.files.items())))
        for n in self.files:
            os.utime(os.path.join(other, n), (1, 1))
        self.made()
        self.made(folder=other, out=self.out + "2", umask=0o077)
        self.assertEqual(rd(self.out), rd(self.out + "2"))

    def test_out_again(self):
        self.fill()
        self.made()
        self.made()     # (the same bytes)
        was = rd(self.out)
        r = self.run_tool(date="2027-01-16T10:00:00Z")
        self.assertEqual(r.returncode, 2)
        self.assertIn("there already, with other bytes", r.stderr)
        self.assertEqual(rd(self.out), was)

    def test_sums_of_files_that_are_not_here(self):
        """backup-tarball.sh's lines of earlier versions, and img-publish's of the raw images."""
        x = sha(b"gone")
        self.fill(more=f"{x}  backotter-backup-0.2.0-linux-amd64.tar\n{x}  backotter-live-freebsd-0.2.9-amd64.img\n")
        self.assertEqual(len(self.made()["files"]), 5)

    def test_number(self):
        self.fill()
        first = self.made(out=self.t + "/r1.json")
        self.assertEqual(first["number"], 1)
        # A corrected manifest of the same version and files, then the next version.
        self.assertEqual(self.made(number=("--previous", self.t + "/r1.json"), out=self.t + "/r2.json")["number"], 2)
        self.files = {**bundle("amd64", "0.3.1"), LINUX: b"raw image"}
        self.fill()
        doc = self.made(number=("--previous", self.t + "/r2.json", "--previous", self.t + "/r1.json"), version="0.3.1")
        self.assertEqual((doc["number"], doc["version"], doc["files"][3]["version"]), (3, "0.3.1", "0.3.0"))

    def test_no_image(self):
        self.files.update(bundle("arm64"))
        self.fill()
        self.refuses("no Linux image for arm64")
        self.assertEqual(self.made("--no-image", "arm64")["no_image"], ["arm64"])


class Refuses(ToolCase):
    def test_what_is_in_the_folder(self):
        self.fill()
        for n in ("PUBLISHED.json", "backotter-backup-0.3.0-staging-linux-amd64.tar", "backotter-live-linux-dev.20261229-amd64.img",
                  "backotter_0.3.1_amd64.deb", "backotter-live-freebsd-0.2.9-amd64.img", "backotter-live-linux-0.03.0-arm64.img",
                  "backotter-live-linux-0.3.0-arm64.img\n", "backotter-live-linux-0.3.4294967296-arm64.img"):
            with self.subTest(n):
                p = os.path.join(self.dir, n)
                wr(p, b"x")
                self.refuses(f"{n!r} isn't the name of a file of release 0.3.0")
                os.unlink(p)
        os.mkdir(self.dir + "/linux")
        os.rename(self.dir + "/" + LINUX, self.t + "/image")
        os.symlink(self.t + "/image", self.dir + "/" + LINUX)
        self.refuses("'linux' is a link, a folder", f"'{LINUX}' is a link", "no Linux image for amd64")   # (every reason)

    def test_two_images_of_one_kind(self):
        self.files["backotter-live-freebsd-0.3.0-amd64.img.xz"] = b"newer"
        self.fill()
        self.refuses("are the same kind of file")

    def test_sums(self):
        self.fill()
        wr(os.path.join(self.dir, LINUX), b"another")
        self.refuses(f"{LINUX} isn't what SHA256SUMS says")
        self.fill(more=f"{sha(self.files[LINUX])}  {LINUX}\n")
        self.refuses(f"{LINUX} has 2 lines in SHA256SUMS")
        self.fill(more="what is this\n")
        self.refuses("isn't \"HASH  NAME\"")
        self.fill()
        wr(self.dir + "/SHA256SUMS", "")
        self.refuses(f"{LINUX} has 0 lines")
        os.unlink(self.dir + "/SHA256SUMS")
        self.refuses("has no SHA256SUMS")

    def test_a_kind_missing(self):
        for arch, name in (("amd64", "backotter_0.3.0_amd64.deb"), ("arm64", "backotter-backup-0.3.0-linux-arm64.tar")):
            with self.subTest(name):
                self.files = {**bundle("amd64"), **bundle("arm64"), LINUX: b"x"}
                del self.files[name]
                self.fill()
                self.refuses(f"no {arch} file of kind", args=("--no-image", "arm64"))
        self.files = bundle("arm64")
        self.fill()
        self.refuses("no amd64 file of kind tar, deb, rpm", "no Linux image for amd64", args=("--no-image", "arm64"))

    def test_no_image_named_wrongly(self):
        self.fill()
        self.refuses("there is a Linux image for it", args=("--no-image", "amd64"))
        self.refuses("--no-image arm64, and there is nothing for arm64", args=("--no-image", "arm64"))

    def test_size(self):
        self.files[BSD] = b""
        self.fill()
        self.refuses(f"{BSD} is 0 bytes")

    def test_too_big(self):
        """A sparse file of 2 GiB (whose sum is wrong too)."""
        self.fill()
        with open(os.path.join(self.dir, BSD), "r+b") as f:
            f.truncate(2 << 30)
        self.refuses(f"{BSD} is 2147483648 bytes: it must be")

    def test_keys(self):
        self.fill()
        main, spare = f"main {MAIN}\n", f"spare {SPARE}\n"
        signature = base64.b64encode(b"ED" + b"." * 72).decode()
        for text in ("# none yet\n", main, main + main, main + f"spare {MAIN}\n", main + spare + f"third {SPARE}\n", main + spare + spare,
                     f"main {MAIN} x\n" + spare, "main RW...\nspare RW....\n", f"Main {MAIN}\n" + spare,
                     # What bko-backup can't read: letters missing at the end, the start or inside; a wrong first one;
                     # another kind; the line of a signature.
                     main + f"spare {SPARE[:-4]}\n", main + f"spare {SPARE[1:]}\n", main + f"spare {SPARE[:20]}{SPARE[21:]}\n",
                     f"main Q{MAIN[1:]}\n" + spare, f"main RU{MAIN[2:]}\n" + spare, f"main {signature}\n" + spare, main + "spare A\n"):
            with self.subTest(text):
                self.keys(text)
                self.refuses("doesn't have the two public keys")

    def test_a_program_without_these_keys(self):
        for keys in ("# none yet\n", KEYS.replace("spare RW", "spare RX"), KEYS[:-1]):
            with self.subTest(keys):
                self.files.update(bundle("amd64", keys=keys))
                self.fill()
                self.refuses("the amd64 tarball's bko-backup wasn't built with this")

    def test_a_package_of_another_build(self):
        good = dict(self.files)
        for name in ("backotter_0.3.0_amd64.deb", "backotter-0.3.0-1.x86_64.rpm"):
            with self.subTest(name):
                self.files = {**good, name: package(programs("amd64", tag=" older"))}
                self.fill()
                self.assertEqual(self.refuses(f"{name} doesn't hold the tarball's bko-backup").count("\n"), 1)
                self.files[name] = good[name][:-60]      # (its last stream is cut short)
                self.fill()
                self.refuses(f"{name} doesn't hold the tarball's bko-backup, bko-holt, rustic-bko")

    def test_a_tarball_that_is_none(self):
        name, top = "backotter-backup-0.3.0-linux-amd64.tar", "backotter-backup-0.3.0-linux-amd64"
        two = {f"linux-amd64/{n}": b for n, b in programs("amd64").items() if n != "bko-holt"}
        for data, text in ((b"no tar", "isn't a whole tarball"), (tar(top, two), "doesn't hold one linux-amd64/bko-holt"),
                           (tar("other", {f"linux-amd64/{n}": b for n, b in programs("amd64").items()}), "doesn't hold one linux-amd64/bko-backup")):
            with self.subTest(text):
                self.files[name] = data
                self.fill()
                self.refuses(f"{name} {text}")

    def test_previous(self):
        self.fill()
        prev = self.t + "/prev.json"
        doc = self.made(out=prev)
        for change, text in (
                ({"format": "other"}, "isn't a backotter-release manifest of schema 1"), ({"schema": 2}, "of schema 1"),
                ({"number": 0}, "of schema 1"), ({"number": True}, "of schema 1"), ({"number": "8"}, "of schema 1"),
                ({"version": "v1"}, "of schema 1"), ({"files": 3}, "of schema 1"),
                ({"version": "0.10.0"}, "version 0.3.0 is lower than the last signed one, 0.10.0"),
                ({"files": [{**doc["files"][0], "sha256": "0" * 64}]}, "was signed before with other bytes"),
                ({"files": [{**doc["files"][3], "size": 1}]}, f"{LINUX} was signed before with other bytes")):
            with self.subTest(change):
                wr(prev, json.dumps({**doc, **change}))
                self.refuses(text, number=("--previous", prev))
        for text in ("", "[]", "{}", "null", "\xff"):
            with self.subTest(text):
                wr(prev, text.encode("latin-1"))
                self.refuses("isn't a backotter-release manifest", number=("--previous", prev))
        self.refuses("No such file", code=1, number=("--previous", self.t + "/none"))

    def test_a_name_from_before_the_last_release(self):
        """The FreeBSD image of release 1, left out of release 2, and back with other bytes."""
        r1, r2 = self.t + "/r1.json", self.t + "/r2.json"
        self.fill()
        self.made(out=r1)
        image = self.files.pop(BSD)
        self.fill()
        self.made(number=("--previous", r1), out=r2)
        self.files[BSD] = b"built again"
        self.fill()
        for order in ((r1, r2), (r2, r1)):
            self.refuses(f"{BSD} was signed before with other bytes", number=[x for p in order for x in ("--previous", p)])
        self.files[BSD] = image
        self.fill()
        self.assertEqual(self.made(number=("--previous", r1, "--previous", r2))["number"], 3)

    def test_out_in_the_folder(self):
        self.fill()
        os.symlink(self.dir, self.t + "/link")
        for d in (self.dir, self.t + "/link"):
            self.refuses("which holds the release's files alone", out=d + "/latest.json")

    def test_usage(self):
        self.fill()
        self.refuses("--version X.Y.Z", version="0.3")
        self.refuses("--version X.Y.Z", version="0.3.0-rc1")
        for d in ("2027-02-30T10:00:00Z", "2027-1-15T10:00:00Z", "2027-01-15 10:00:00"):
            self.refuses("--date", date=d)
        self.refuses("required", number=())
        self.refuses("not allowed with", number=("--first", "--previous", "x"))
        self.refuses("unrecognized", args=("--keys", "x"))

    def test_cannot_write(self):
        self.fill()
        self.refuses("No such file", code=1, out=self.t + "/none/latest.json")


@unittest.skipUnless(BP.DEB, "needs Linux, dpkg-deb and the GPL's text (Debian)")
class RealPackages(BP.PackageCase):
    """What backup-tarball.sh makes from test_backup_bin's small set.  Without rpmbuild a stand-in
    takes the .rpm's place."""

    def bytes(self, p, tag=""):
        return super().bytes(p, tag) + KEYS.encode()

    def test_taken_and_another_build_refused(self):
        self.made("--kinds", "tar,deb,rpm" if BP.RPM else "tar,deb")
        tree, sums = os.path.join(self.t, "tree"), os.path.join(self.out, "SHA256SUMS")
        wr(os.path.join(tree, "stick", "release_manifest.py"), rd(TOOL))
        wr(os.path.join(tree, "backup", "release-keys"), KEYS)

        def add(name, data):
            wr(os.path.join(self.out, name), data)
            wr(sums, rd(sums) + f"{sha(data)}  {name}\n".encode())
        if not BP.RPM:
            for plat, m in (("linux", "x86_64"), ("linux-arm64", "aarch64")):
                add(f"backotter-0.2.0-1.{m}.rpm", package(self.programs(plat)))
        add("backotter-live-linux-0.2.0-amd64.img", b"image")

        def run(out):
            return subprocess.run([sys.executable, os.path.join(tree, "stick", "release_manifest.py"), "--version", "0.2.0", "--date", DATE,
                                   "--first", "--no-image", "arm64", "--out", os.path.join(self.t, out), self.out],
                                  capture_output=True, text=True, timeout=60)
        r = run("latest.json")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(len(json.loads(rd(os.path.join(self.t, "latest.json")))["files"]), 7)

        # The packages of one build beside the tarballs of the next, of the same version.
        first, self.out = self.out, os.path.join(self.t, "tars")
        self.again(tag="rebuilt")
        tars = self.made()
        del tars["SHA256SUMS"]
        for name, data in tars.items():
            wr(os.path.join(first, name), data)
        self.out = first
        wr(sums, "".join(f"{sha(rd(os.path.join(first, n)))}  {n}\n" for n in os.listdir(first) if n != "SHA256SUMS"))
        r = run("second.json")
        self.assertEqual(r.returncode, 2)
        for name in ("backotter_0.2.0_amd64.deb", "backotter_0.2.0_arm64.deb", "backotter-0.2.0-1.x86_64.rpm", "backotter-0.2.0-1.aarch64.rpm"):
            self.assertIn(f"{name} doesn't hold the tarball's bko-backup\n", r.stderr)


class Repository(unittest.TestCase):
    def test_the_programs_fixture_is_what_this_tool_writes(self):
        """backup/'s tests read r8.json: so the program reads what the tool writes."""
        data = rd(os.path.join(REPO, "backup", "tests", "data", "release", "r8.json"))
        self.assertEqual(load().render(json.loads(data)), data)

    def test_vendor_is_unchanged(self):
        top = os.path.join(REPO, "backup", "vendor")
        lines = rd(os.path.join(top, "SHA256SUMS")).decode().splitlines()
        there = sorted(os.path.relpath(os.path.join(d, n), top) for d, _, names in os.walk(top) for n in names)
        self.assertEqual(sorted(x.split("  ", 1)[1] for x in lines), [n for n in there if n not in ("README.md", "SHA256SUMS")])
        for x in lines:
            digest, name = x.split("  ", 1)
            self.assertEqual(sha(rd(os.path.join(top, name))), digest, name)


if __name__ == "__main__":
    unittest.main()
