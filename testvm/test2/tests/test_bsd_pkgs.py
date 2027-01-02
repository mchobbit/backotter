"""The BSD images' bash, ddrescue, nano, rsync and smartctl: stick/bsd_pkgs.py (the fetch, offline here: made-up
indexes, a key made for the test, and a server on this machine) and stick/bsd/tools.sh (the install, on a made-up root
with stand-ins for chroot, mount and chown).  The real packages run only on the BSDs."""
import base64
import bz2
import contextlib
import gzip
import hashlib
import http.server
import importlib.machinery
import importlib.util
import io
import json
import os
import shutil
import subprocess
import tarfile
import tempfile
import threading
import unittest
import unittest.mock
import urllib.request

from test_console_launcher import BASH
from test_img_inputs import STICK

SH = shutil.which("dash") or shutil.which("sh")
_l = importlib.machinery.SourceFileLoader("bsd_pkgs", os.path.join(STICK, "bsd_pkgs.py"))
B = importlib.util.module_from_spec(importlib.util.spec_from_loader("bsd_pkgs", _l))
_l.exec_module(B)


def wr(path, data, mode=0o644):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data if isinstance(data, bytes) else data.encode())
    os.chmod(path, mode)


def rd(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def tar(files, mode="w:gz"):
    """A tar of FILES: {name: text, or ("link", target), or (text, mode)}."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode=mode) as t:
        for n, x in files.items():
            m = tarfile.TarInfo(n)
            if isinstance(x, tuple) and x[0] == "link":
                m.type, m.linkname = tarfile.SYMTYPE, x[1]
                t.addfile(m)
                continue
            text, m.mode = x if isinstance(x, tuple) else (x, 0o644)
            m.size = len(text.encode())
            m.uid, m.gid = os.getuid(), os.getgid()     # bsdtar, not as root, drops setuid from another owner's file
            t.addfile(m, io.BytesIO(text.encode()))
    return out.getvalue()


def keypair(d):
    """A made-up Ed25519 key: (the private key's path, the 32 public bytes)."""
    key = os.path.join(d, "key.pem")
    subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", key], check=True, capture_output=True)
    return key, subprocess.run(["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"],
                               check=True, capture_output=True).stdout[-32:]


class Get(unittest.TestCase):
    """get() itself, from a server on this machine."""

    def setUp(self):
        self.asked = asked = []
        # {path: [(status, body, {header: value})]}, one for each try; the last one stays.
        self.answers = answers = {}

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                asked.append(self.path)
                a = answers[self.path]
                status, body, headers = a.pop(0) if len(a) > 1 else a[0]
                self.send_response(status)
                for k, v in {"Content-Length": str(len(body)), **headers}.items():
                    self.send_header(k, v)
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *a):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
        self.addCleanup(server.server_close)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.shutdown)
        self.url = f"http://127.0.0.1:{server.server_port}"
        for p in (unittest.mock.patch.object(B.time, "sleep"),
                  unittest.mock.patch.dict(os.environ, {"no_proxy": "127.0.0.1"})):
            p.start()
            self.addCleanup(p.stop)

    CUT = (200, b"only this", {"Content-Length": "1000"})

    def fails(self, path, kind, tries):
        with self.assertRaises(B.Refused) as e:
            B.get(self.url + path)
        self.assertIs(type(e.exception), kind)
        self.assertEqual(self.asked, [path] * tries)
        self.asked.clear()
        return str(e.exception)

    def test_tries_again(self):
        """After a download that was cut short, and after a server's error."""
        self.answers["/a"] = [self.CUT, (503, b"", {}), (200, b"whole", {})]
        self.assertEqual(B.get(self.url + "/a"), b"whole")
        self.assertEqual(self.asked, ["/a"] * 3)

    def test_gives_up(self):
        self.answers.update({"/cut": [self.CUT], "/503": [(503, b"", {})], "/403": [(403, b"", {})], "/404": [(404, b"", {})]})
        self.assertIn("couldn't download " + self.url + "/cut: IncompleteRead", self.fails("/cut", B.Unreachable, 3))
        self.fails("/503", B.Unreachable, 3)
        self.fails("/403", B.Unreachable, 1)
        self.fails("/404", B.Refused, 1)        # the one that says the file isn't there

    def test_no_redirect_to_clear_text(self):
        self.answers.update({"/a": [(302, b"", {"Location": self.url + "/b"})], "/b": [(200, b"clear text", {})]})
        self.assertIn("isn't https", self.fails("/a", B.Unreachable, 1))       # and /b wasn't asked for
        req = urllib.request.Request("https://x.example/a")
        for to, ok in (("https://y.example/b", True), ("http://x.example/b", False), ("ftp://x.example/b", False)):
            with self.subTest(to), contextlib.nullcontext() if ok else self.assertRaises(B.Unreachable):
                self.assertEqual(B.HttpsOnly().redirect_request(req, None, 302, "Found", {}, to).full_url, to)


class Fetch(unittest.TestCase):
    """fetch() with self.web for the network."""

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.d = t.name
        self.web, self.asked = {}, []
        table, get, say = B.TABLE, B.get, B.say
        self.addCleanup(lambda: (setattr(B, "TABLE", table), setattr(B, "get", get), setattr(B, "say", say)))
        B.say = lambda *w: None

        def from_web(url):
            self.asked.append(url)
            if url not in self.web:
                raise B.Refused(f"couldn't download {url}: 404")
            if isinstance(self.web[url], Exception):
                raise self.web[url]
            return self.web[url]
        B.get = from_web

    def table(self, **t):
        B.TABLE = {"x": {"leave_out": [], "only": {}, **t}}

    def run_it(self):
        names = B.fetch("x", self.d)
        return names, [x.split(" ") for x in rd(os.path.join(self.d, "tools", "tools.list")).splitlines()]

    def refused(self, words):
        with self.assertRaises(B.Refused) as e:
            B.fetch("x", self.d)
        self.assertIn(words, str(e.exception))
        self.assertFalse(os.path.exists(os.path.join(self.d, "tools", "tools.list")))


class Pkg(Fetch):
    """FreeBSD and DragonFly."""
    U = "https://pkg.example/repo"

    def repo(self, entries, sign=None):
        """ENTRIES: (name, version, {dependency: version}[, overrides])."""
        lines = []
        for name, version, deps, *over in entries:
            data = f"{name} {version}".encode()
            j = {"name": name, "version": version, "repopath": f"All/{name}-{version}.pkg",
                 "sum": "2$2$" + B.pkg_base32(hashlib.blake2b(data).digest()),
                 "deps": {n: {"version": v} for n, v in deps.items()}, **(over[0] if over else {})}
            self.web[f"{self.U}/All/{name}-{version}.pkg"] = data
            lines.append(json.dumps(j))
        text = "\n".join(lines) + "\n"
        parts = {"packagesite.yaml": text}
        if sign:
            parts.update(sign(text))
        self.web[self.U + "/packagesite.pkg"] = tar(parts, "w:xz")

    def test_base32(self):
        """pkg's own: the low bits first, with no padding."""
        self.assertEqual(B.pkg_base32(b"\x00"), "yy")
        self.assertEqual(B.pkg_base32(b"\xff"), "98")
        self.assertEqual(len(B.pkg_base32(bytes(64))), 103)

    def test_closure(self):
        self.table(kind="pkg", url=self.U, key=None, want=["bash", "rsync"], leave_out=["indexinfo"],
                   only={"openssl": ["usr/local/lib/libcrypto.so.17", "usr/local/share/licenses"]})
        self.repo([("bash", "5.3_1", {"gettext": "1.0", "indexinfo": "0.3"}), ("gettext", "1.0", {"indexinfo": "0.3"}),
                   # Two of one name: the one that rsync names.
                   ("openssl", "3.0.22", {}), ("openssl", "3.5.9,1", {}),
                   ("rsync", "3.5", {"openssl": "3.5.9,1"}), ("vim", "9", {})])
        names, lines = self.run_it()
        self.assertEqual(names, ["tools/tools.list", "tools/bash-5.3_1.pkg", "tools/gettext-1.0.pkg",
                                 "tools/openssl-3.5.9,1.pkg", "tools/rsync-3.5.pkg"])
        self.assertEqual(lines[0], ["bash", "5.3_1", "bash-5.3_1.pkg", hashlib.sha256(b"bash 5.3_1").hexdigest(),
                                    self.U + "/All/bash-5.3_1.pkg", "-"])
        self.assertEqual(lines[2][5], "usr/local/lib/libcrypto.so.17,usr/local/share/licenses")
        for n in names:
            self.assertTrue(os.path.isfile(os.path.join(self.d, n)), n)

        # Again: only the index is downloaded.  A file that isn't the index's any more is, too.
        self.asked.clear()
        self.run_it()
        self.assertEqual(self.asked, [self.U + "/packagesite.pkg"])
        wr(os.path.join(self.d, "tools", "rsync-3.5.pkg"), "cut short")
        self.run_it()
        self.assertIn(self.U + "/All/rsync-3.5.pkg", self.asked)
        with open(os.path.join(self.d, "tools", "rsync-3.5.pkg"), "rb") as f:
            self.assertEqual(f.read(), b"rsync 3.5")

        # `only` for a package that nothing needs now: to be looked at, not passed over.
        self.repo([("bash", "5.3_1", {}), ("rsync", "3.5", {})])
        with self.assertRaisesRegex(B.Refused, "nothing needs openssl"):
            B.fetch("x", self.d)

    def test_refusals(self):
        self.table(kind="pkg", url=self.U, key=None, want=["bash"])
        self.repo([("rsync", "3", {})])
        self.refused("has no package bash")
        self.repo([("bash", "5", {"gone": "1"})])
        self.refused("has no package gone 1")
        self.repo([("bash", "5", {}), ("bash", "4", {})])
        self.refused("has 2 packages bash")
        shutil.rmtree(os.path.join(self.d, "tools"))
        self.repo([("bash", "5", {})])
        self.web[self.U + "/All/bash-5.pkg"] = b"another file"
        self.refused("doesn't have the checksum")
        self.assertEqual(os.listdir(os.path.join(self.d, "tools")), [])
        for over in ({"version": "../../../etc/x"}, {"version": "5 x"}, {"version": "5\nx"}, {"version": "-5"}):
            self.repo([("bash", "5", {}, over)])
            self.refused("odd name or version")
        for path in ("../../other/bash-5.pkg", "All/bash 5.pkg?x"):
            self.repo([("bash", "5", {}, {"repopath": path})])
            with self.assertRaises(B.Refused):
                B.fetch("x", self.d)

    def test_signature(self):
        key = os.path.join(self.d, "rsa.pem")
        subprocess.run(["openssl", "genrsa", "-out", key, "2048"], check=True, capture_output=True)
        pub = subprocess.run(["openssl", "rsa", "-in", key, "-pubout"], check=True, capture_output=True).stdout.decode()

        def sign(text, of=None):
            digest = hashlib.sha256((of or text).encode()).hexdigest().encode()
            sig = subprocess.run(["openssl", "dgst", "-sha256", "-sign", key], input=digest,
                                 check=True, capture_output=True).stdout
            return {"packagesite.yaml.pub": pub, "sig": sig}

        def repo(of=None):
            # The signature is bytes, which tar() above doesn't take.
            self.repo([("bash", "5", {})])
            with tarfile.open(fileobj=io.BytesIO(self.web[self.U + "/packagesite.pkg"])) as t:
                text = t.extractfile("packagesite.yaml").read().decode()
            s = sign(text, of)
            out = io.BytesIO()
            with tarfile.open(fileobj=out, mode="w:xz") as t:
                for n, x in (("packagesite.yaml", text.encode()), ("packagesite.yaml.pub", pub.encode()),
                             ("packagesite.yaml.sig", s["sig"])):
                    m = tarfile.TarInfo(n)
                    m.size = len(x)
                    t.addfile(m, io.BytesIO(x))
            self.web[self.U + "/packagesite.pkg"] = out.getvalue()
        self.table(kind="pkg", url=self.U, want=["bash"], key=hashlib.sha256(pub.encode()).hexdigest())
        repo()
        self.assertEqual(len(self.run_it()[1]), 1)
        os.unlink(os.path.join(self.d, "tools", "tools.list"))
        repo(of="another index")
        self.refused("its signature is wrong")
        self.repo([("bash", "5", {})])      # not signed at all
        self.refused("is signed by another key")
        repo()
        B.TABLE["x"]["key"] = "0" * 64
        self.refused("is signed by another key")


class Pkgsrc(Fetch):
    """NetBSD."""
    U = "https://cdn.example/x86_64"

    def quarter(self, q, pkgs, unlisted=()):
        """PKGS: {NAME-VERSION: [dependency pattern]}; UNLISTED: those without a checksum."""
        recs = ["\n".join([f"PKGNAME={n}", *(f"DEPENDS={d}" for d in deps), "COMMENT=a=b"]) for n, deps in pkgs.items()]
        self.web[f"{self.U}/{q}/All/pkg_summary.gz"] = gzip.compress(("\n\n".join(recs) + "\n\n").encode())
        self.web[f"{self.U}/{q}/SHA512.bz2"] = bz2.compress("".join(
            f"SHA512 (All/{n}.tgz) = {hashlib.sha512(f'{q} {n}'.encode()).hexdigest()}\n" for n in pkgs if n not in unlisted).encode())
        for n in pkgs:
            self.web[f"{self.U}/{q}/All/{n}.tgz"] = f"{q} {n}".encode()
        self.web[self.U + "/"] = "".join(f'<a href="{x}/">{x}/</a>\n' for x in
                                         ("10.0_2026Q4", "11.0", "11.0_2026Q2", "11.0_2026Q3", "11.0_2026Q4")).encode()

    def setUp(self):
        super().setUp()
        self.table(kind="pkgsrc", url=self.U, release="11.0", want=["bash", "rsync"])

    def test_newest_whole_quarter(self):
        good = {"bash-2.05.2.13": [], "bash-5.3.20": [], "bash-completion-2.18.0": ["bash-[0-9]*"],
                "rsync-3.5.2nb1": ["lz4>=1.7.3<100", "libidn2>=2.3.3nb1"], "lz4-1.11.1": [], "libidn2-2.3.8": []}
        self.quarter("11.0_2026Q3", good)
        self.quarter("11.0_2026Q4", good)
        _, lines = self.run_it()
        self.assertEqual([x[:2] for x in lines], [["bash", "5.3.20"], ["libidn2", "2.3.8"], ["lz4", "1.11.1"],
                                                  ["rsync", "3.5.2nb1"]])
        self.assertIn("/11.0_2026Q4/All/", lines[0][4])
        # The new quarter isn't whole: a package missing, no checksum, a wrong one, a dependency too old.
        for change in ({"drop": "lz4-1.11.1"}, {"unlisted": ["bash-5.3.20"]}, {"bad": "rsync-3.5.2nb1"},
                       {"old": ("libidn2-2.3.8", "libidn2-2.3.3")}):
            pkgs = dict(good)
            pkgs.pop(change.get("drop"), None)
            if "old" in change:
                pkgs[change["old"][1]] = pkgs.pop(change["old"][0])
            self.quarter("11.0_2026Q4", pkgs, change.get("unlisted", ()))
            if "bad" in change:
                self.web[f"{self.U}/11.0_2026Q4/All/{change['bad']}.tgz"] = b"another file"
                shutil.rmtree(os.path.join(self.d, "tools"))
            _, lines = self.run_it()
            self.assertEqual({x[4].split("/")[4] for x in lines}, {"11.0_2026Q3"}, change)

    def test_a_server_that_fails_gives_no_older_quarter(self):
        for path in ("All/pkg_summary.gz", "SHA512.bz2", "All/rsync-3.5.2.tgz"):
            for q in ("11.0_2026Q3", "11.0_2026Q4"):
                self.quarter(q, {"bash-5.3.20": [], "rsync-3.5.2": []})
            self.web[f"{self.U}/11.0_2026Q4/{path}"] = B.Unreachable("timed out")
            self.asked.clear()
            self.refused("timed out")
            self.assertFalse([u for u in self.asked if "2026Q3" in u], path)

    def test_none(self):
        self.quarter("11.0_2026Q4", {"bash-5.3": []})
        self.refused("has no package rsync")
        self.web[self.U + "/"] = b""
        self.refused("none found")


class OpenBSD(Fetch):
    S, R = "https://cdn.example/packages-stable", "https://cdn.example/packages"

    def setUp(self):
        super().setUp()
        self.key, pub = keypair(self.d)
        self.num = b"8 number"
        self.table(kind="openbsd", urls=[self.S, self.R], want=["bash", "rsync--minimal"],
                   key=base64.b64encode(b"Ed" + self.num + pub).decode())

    def packages(self, url, pkgs, num=None, edit=lambda text: text):
        """PKGS: {NAME-VERSION[-FLAVOUR]: [PATTERN:DEFAULT]}, in a signed list, EDITed after the signature."""
        text = ""
        for n, deps in pkgs.items():
            data = tar({"+CONTENTS": "@name x\n" + "".join(f"@depend dir/{d}\n" for d in deps) + "bin/x\n", "bin/x": n})
            self.web[f"{url}/{n}.tgz"] = data
            text += f"SHA256 ({n}.tgz) = {base64.b64encode(hashlib.sha256(data).digest()).decode()}\n"
        msg, sig = os.path.join(self.d, "msg"), os.path.join(self.d, "sig")
        wr(msg, text)
        subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey", self.key, "-rawin", "-in", msg, "-out", sig],
                       check=True, capture_output=True)
        with open(sig, "rb") as f:
            s = base64.b64encode(b"Ed" + (num or self.num) + f.read()).decode()
        self.web[url + "/SHA256.sig"] = f"untrusted comment: verify with x\n{s}\n{edit(text)}".encode()

    def test_stable_first(self):
        self.packages(self.S, {"rsync-3.5.3": [], "rsync-3.5.3-minimal": []})
        self.packages(self.R, {"rsync-3.5.1-minimal": [], "bash-5.3.20": ["a,-runtime:gettext-runtime-*:gettext-runtime-1.0"],
                               "bash-completion-2.17.0": [], "bash-5.3.20-static": [], "gettext-runtime-1.0": []})
        _, lines = self.run_it()
        self.assertEqual([(x[0], x[1], x[2]) for x in lines], [
            ("bash", "5.3.20", "bash-5.3.20.tgz"), ("gettext-runtime", "1.0", "gettext-runtime-1.0.tgz"),
            ("rsync", "3.5.3-minimal", "rsync-3.5.3-minimal.tgz")])
        self.assertTrue(lines[2][4].startswith(self.S))

    def test_refusals(self):
        self.packages(self.S, {"other-1": []})
        good = {"rsync-3-minimal": [], "bash-5": []}
        self.packages(self.R, {"rsync-3": [], "bash-5": []})
        self.refused("no package rsync--minimal")
        self.packages(self.R, {**good, "bash-5": ["b:gone-*:gone-1"]})
        self.refused("no package gone")
        self.packages(self.R, good, num=b"other kn")
        self.refused("signed by another key")
        self.packages(self.R, good, edit=lambda t: t.replace("bash-5", "bash-6"))
        self.refused("signature is wrong")
        self.web[self.R + "/SHA256.sig"] = b"<html>"
        self.refused("isn't a signify file")
        self.packages(self.R, good)
        self.web[self.R + "/bash-5.tgz"] = tar({"+CONTENTS": ""})
        self.refused("doesn't have the checksum")


class Words(unittest.TestCase):
    def test_versions(self):
        order = ["1.0alpha1", "1.0beta1", "1.0rc1", "1.0", "1.0nb1", "1.0nb12", "1.0a", "1.0b", "1.1", "1.9", "1.10", "2"]
        for a, b in zip(order, order[1:]):
            self.assertEqual((B.version_cmp(a, b), B.version_cmp(b, a), B.version_cmp(a, a)), (-1, 1, 0), (a, b))
        self.assertEqual(B.newest(["2.05.2.13", "5.3.20", "5.3.9"]), "5.3.20")

    def test_patterns(self):
        self.assertEqual(B.read_pattern("lz4>=1.7.3<100"), ("lz4", [(">=", "1.7.3"), ("<", "100")]))
        self.assertEqual(B.read_pattern("bash-[0-9]*"), ("bash", []))
        self.assertEqual(B.read_pattern("gettext-runtime-*"), ("gettext-runtime", []))
        for p in ("{a,b}>=1", "../x-*", "lz4"):
            with self.assertRaises(B.Refused):
                B.read_pattern(p)

    def test_usage(self):
        for args in ([], ["illumos", "/tmp"], ["freebsd"]):
            with contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(B.main(args), 2)

    def test_the_table(self):
        """Each platform.conf's fetch asks for its own platform."""
        self.assertEqual(set(B.TABLE), {"freebsd", "netbsd", "openbsd", "dragonfly"})
        for p in B.TABLE:
            self.assertIn(f'bsd_pkgs.py" {p} "', rd(os.path.join(STICK, p, "platform.conf")))
            self.assertTrue({"bash", "bash-completion", "ddrescue", "nano", "smartmontools"} < set(B.TABLE[p]["want"]), p)
            # smartctl alone of smartmontools: nothing that could start smartd.
            only = [x.rsplit("/", 1)[1] for x in B.TABLE[p]["only"]["smartmontools"]]
            self.assertLessEqual(set(only), {"smartctl", "smartctl.8", "smartctl.8.gz", "licenses"}, p)
            prefix = "usr/pkg" if p == "netbsd" else "usr/local"
            self.assertEqual(B.TABLE[p]["only"]["smartmontools"][0], prefix + "/sbin/smartctl")
        for p in ("illumos", "haiku"):
            self.assertNotIn("bsd_pkgs", rd(os.path.join(STICK, p, "platform.conf")))

    def test_the_tables_releases(self):
        """The packages are for the release that platform.conf names: raise both together."""
        rel = {p: subprocess.run(["bash", "-euc", '. "$0"; echo "$BASE_RELEASE"', os.path.join(STICK, p, "platform.conf")],
                                 check=True, capture_output=True, text=True).stdout.strip() for p in B.TABLE}
        major = {p: r.split(".")[0] for p, r in rel.items()}
        self.assertIn(f"/FreeBSD:{major['freebsd']}:", B.TABLE["freebsd"]["url"])
        # The major number alone: 11.1 rightly uses 11.0's packages.
        self.assertEqual(B.TABLE["netbsd"]["release"].split(".")[0], major["netbsd"])
        for url in B.TABLE["openbsd"]["urls"]:
            self.assertIn(f"/{rel['openbsd']}/", url)
        self.assertIn(f"/dragonfly:{'.'.join(rel['dragonfly'].split('.')[:2])}:", B.TABLE["dragonfly"]["url"])


@unittest.skipUnless(BASH, "no bash 4.2 or later here")
class NetbsdFetch(unittest.TestCase):
    """stick/netbsd/platform.conf's two callers, offline: the image's fetch, and build-rustic.sh's fetch_sets."""

    def run_it(self, call, pkgs):
        """(exit status, MEDIA, the sets in the folder, stderr); PKGS: what bsd_pkgs.py's stand-in does."""
        with tempfile.TemporaryDirectory() as d:
            media = os.path.join(d, "media")
            wr(os.path.join(media, "netbsd-key.gpg"), "key")
            stubs = {"wget": 'while [ "$1" != -O ]; do shift; done; echo x >"$2"',
                     "sha512sum": 'echo "5um  $1"',
                     "gpgv": "for s in base etc kern-GENERIC misc modules rescue comp; do\n"
                             'echo "SHA512 (NetBSD-$R/amd64/binary/sets/$s.tar.xz) = 5um"; done',
                     "python3": pkgs}
            for n, text in stubs.items():
                wr(os.path.join(d, "stub", n), f"#!/bin/sh\n{text}\n", 0o755)
            r = subprocess.run([BASH, "-euo", "pipefail", "-c",
                                'die() { echo "$*" >&2; exit 1; }; . "$1"; export R=$BASE_RELEASE; '
                                f'{call} "$2" >&2; printf "%s\\n" "${{MEDIA[@]}}"', "x",
                                os.path.join(STICK, "netbsd", "platform.conf"), media],
                               capture_output=True, text=True,
                               env={"PATH": os.path.join(d, "stub") + ":" + os.environ["PATH"]})
            sets = {n[:-len(".tar.xz")] for _, _, names in os.walk(media) for n in names if n.endswith(".tar.xz")}
            return r.returncode, [x.split("/", 1)[1] for x in r.stdout.splitlines()], sets, r.stderr

    SETS = ["base", "etc", "kern-GENERIC", "misc", "modules", "rescue"]
    FILES = [s + ".tar.xz" for s in SETS]

    def test_the_images(self):
        rc, media, sets, err = self.run_it("fetch", 'echo tools/tools.list; echo tools/bash-5.tgz')
        self.assertEqual((rc, media, sets), (0, self.FILES + ["tools.list", "bash-5.tgz"], set(self.SETS)), err)
        rc, media, _, err = self.run_it("fetch", "exit 1")
        self.assertEqual((rc, media), (1, []))
        self.assertIn("couldn't fetch the tools' packages", err)

    def test_build_rustics(self):
        """comp too, which isn't the image's, and no packages."""
        rc, media, sets, err = self.run_it("EXTRA_SETS=comp fetch_sets", "exit 1")
        self.assertEqual((rc, media, sets), (0, self.FILES, {*self.SETS, "comp"}), err)
        self.assertIn('EXTRA_SETS=comp fetch_sets "$media_dir"', rd(os.path.join(STICK, "netbsd", "build-rustic.sh")))


class Tools(unittest.TestCase):
    """tools.sh on its own, on Linux: what it unpacks, moves and leaves."""

    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.d = t.name
        self.root, self.log = os.path.join(self.d, "root"), os.path.join(self.d, "log")
        wr(os.path.join(self.root, "etc", "defaults", "rc.conf"), 'ldconfig_paths="/usr/lib/compat /usr/local/lib"\n')
        for x in ("root", "dev", "var/run", "usr/local/lib", "usr/local/share"):
            os.makedirs(os.path.join(self.root, x))
        os.makedirs(os.path.join(self.d, "in"))
        for x in ("bsd/tools.sh", "layer/usr/lib/backotter/bashrc"):
            shutil.copy(os.path.join(STICK, x), os.path.join(self.d, "in"))
        log = 'echo "${0##*/} $*" >>"$FAKE_LOG"\n'
        self.stub("uname", 'echo "$FAKE_OS"\n')
        for c in ("chown", "mount", "umount", "mount_mfs"):
            self.stub(c, log)
        # What the chroot runs writes the hints, as ldconfig does, and answers.
        # rc.conf is read by a real sh.
        self.stub("chroot", log + 'case "$*" in\n'
                  '*"$FAKE_FAIL"*) echo "no library"; exit 1 ;;\n'
                  '*/etc/defaults/rc.conf*) exec /bin/sh -c "$(echo "$4" | sed "s|/etc/defaults|$1&|")" ;;\n'
                  '*ldconfig*) echo made >"$1/var/run/$FAKE_HINTS" ;;\n'
                  '*--version*) echo "x 1" ;;\n*-ic*) echo 7 ;;\n'
                  '*showall*) printf "MODEL REGEXP: x\\n\\nTotal number of entries  :%5u\\n" "$FAKE_DRIVES" ;;\nesac\n')
        self.pkgs = []

    def stub(self, name, text):
        wr(os.path.join(self.d, "stub", name), "#!/bin/sh\n" + text, 0o755)

    def pkg(self, name, files, only="-", ext="pkg", mode="w:xz"):
        wr(os.path.join(self.d, "in", f"{name}.{ext}"), tar(files, mode))
        self.pkgs.append(f"{name} 1.0 {name}.{ext} {'0' * 64} https://x.example/{name} {only}\n")
        wr(os.path.join(self.d, "in", "tools.list"), "".join(self.pkgs))

    def run_it(self, system="FreeBSD", fail="nothing", drives="752"):
        return subprocess.run([SH, os.path.join(self.d, "in", "tools.sh"), self.root], capture_output=True, text=True,
                              env={"PATH": os.path.join(self.d, "stub") + ":" + os.environ["PATH"], "FAKE_OS": system,
                                   "FAKE_LOG": self.log, "FAKE_FAIL": fail, "FAKE_DRIVES": drives,
                                   "FAKE_HINTS": "ld.so.hints" if system == "OpenBSD" else "ld-elf.so.hints"})

    def files(self):
        out = set()
        for d, _, names in os.walk(self.root):
            out |= {os.path.relpath(os.path.join(d, n), self.root) for n in names}
        return out

    OURS = {"root/.bashrc", "usr/local/lib/backotter/bashrc", "usr/local/lib/backotter/tools.txt"}

    def test_install(self):
        os.makedirs(os.path.join(self.root, "usr/local/etc"), 0)
        self.pkg("bash", {"+MANIFEST": "", "/usr/local/bin/bash": ("x", 0o755), "/usr/local/bin/rbash": ("link", "bash"),
                          "/usr/local/include/a.h": "", "/usr/local/share/info/bash.info": "", "/usr/local/share/doc/b": "",
                          "/usr/local/share/locale/de/b.mo": "", "/usr/local/lib/libx.a": "", "/usr/local/lib/libx.la": "",
                          "/usr/local/share/man/man1/bash.1": "", "/usr/local/share/licenses/bash/GPLv3": "",
                          "/usr/local/libdata/pkgconfig/x": "", "/usr/local/etc/rc.d/rsyncd": ""})
        self.pkg("openssl", {"/usr/local/lib/libcrypto.so.17": "new", "/usr/local/lib/libssl.so.17": "", "/usr/local/bin/openssl": "",
                             "/usr/local/share/licenses/openssl/L": ""}, "usr/local/lib/libcrypto.so.17,usr/local/share/licenses")
        before = self.files()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files() - before, self.OURS | {"usr/local/" + x for x in (
            "bin/bash", "bin/rbash", "share/man/man1/bash.1", "share/licenses/bash/GPLv3", "lib/libcrypto.so.17",
            "share/licenses/openssl/L")})
        self.assertEqual(os.stat(os.path.join(self.root, "usr/local/bin/bash")).st_mode & 0o7777, 0o755)
        self.assertEqual(os.stat(os.path.join(self.root, "usr/local/etc")).st_mode & 0o7777, 0o755)
        self.assertEqual(rd(os.path.join(self.root, "root/.bashrc")), ". /usr/local/lib/backotter/bashrc\n")
        self.assertEqual(rd(os.path.join(self.root, "usr/local/lib/backotter/tools.txt")),
                         "bash 1.0 https://x.example/bash\nopenssl 1.0 https://x.example/openssl\n")
        log = rd(self.log)
        self.assertIn(f"chroot {self.root} /sbin/ldconfig /usr/local/lib\n", log)
        self.assertEqual(log.splitlines()[-1], f"umount {self.root}/dev")
        self.assertEqual(sorted(os.listdir(self.d)), ["in", "log", "root", "stub"])     # no stage left

    def test_smartctl_alone(self):
        """Of smartmontools as each system packs it, by the table's own `only`: no smartd, and nothing that
        starts it or runs daily."""
        rest = ["etc/rc.d/smartd", "etc/periodic/daily/smart", "etc/smartd.conf.sample", "etc/smartd_warning.sh",
                "share/examples/rc.d/smartd", "share/examples/smartmontools/smartd.conf", "share/smartmontools/drivedb.h",
                "sbin/smartd", "sbin/update-smart-drivedb", "share/doc/smartmontools/COPYING"]
        for p, system in (("freebsd", "FreeBSD"), ("netbsd", "NetBSD"), ("openbsd", "OpenBSD"), ("dragonfly", "DragonFly")):
            with self.subTest(p):
                self.setUp()
                prefix = "usr/pkg/" if p == "netbsd" else "usr/local/"
                only = B.TABLE[p]["only"]["smartmontools"]
                mine = [x[len(prefix):] + ("/smartmontools-7.5/GPLv2+" if x.endswith("/licenses") else "") for x in only]
                files = {n: "x" for n in mine + rest}
                pkg = p in ("freebsd", "dragonfly")
                if pkg:
                    files = {"/" + prefix + n: x for n, x in files.items()}
                elif p == "openbsd":
                    files["/etc/rc.d/smartd"] = "x"     # as it is there, outside the prefix
                before = self.files()
                self.pkg("smartmontools", files, ",".join(only), ext="pkg" if pkg else "tgz")
                r = self.run_it(system)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(self.files() - before, self.OURS | {prefix + n for n in mine})
                self.assertIn("smartctl knows 752 kinds of drives", r.stdout)
                log = rd(self.log)
                for c in ("bin/ddrescue", "sbin/smartctl"):
                    self.assertIn(f"/{prefix}{c} --version\n", log)

    def test_no_drive_database(self):
        for drives in ("0", "x"):
            self.setUp()
            self.pkg("a", {"/usr/local/bin/a": "x"})
            r = self.run_it(drives=drives)
            self.assertEqual(r.returncode, 1)
            self.assertIn("smartctl has no drive database", r.stderr)

    def test_freebsd_15s_ldconfig_paths(self):
        """They name a variable, as in its /etc/defaults/rc.conf."""
        conf = os.path.join(self.root, "etc", "defaults", "rc.conf")
        text = ('_localbase="%s"\n'
                'ldconfig_paths="/usr/lib/compat ${_localbase}/lib ${_localbase}/lib/compat/pkg"\n\t\t\t# shared library search paths\n')
        wr(conf, text % "/usr/local")
        self.pkg("a", {"/usr/local/bin/a": "x"})
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"chroot {self.root} /sbin/ldconfig /usr/local/lib\n", rd(self.log))
        os.unlink(os.path.join(self.root, "root/.bashrc"))
        wr(conf, text % "/opt")
        self.assertIn("ldconfig at boot doesn't look in /usr/local/lib (/usr/lib/compat /opt/lib", self.run_it().stderr)

    def test_netbsd_and_openbsd(self):
        """Names under the prefix, in xz or gzip; NetBSD's tar makes files of extended headers."""
        for system, prefix, mode in (("NetBSD", "usr/pkg", "w:xz"), ("OpenBSD", "usr/local", "w:gz")):
            with self.subTest(system):
                self.setUp()
                self.pkg("nano", {"+CONTENTS": "", "PaxHeader/+CONTENTS": "21 hdrcharset=BINARY\n", "bin/nano": "n",
                                  "bin/PaxHeader/nano": "21 hdrcharset=BINARY\n"}, ext="tgz", mode=mode)
                hints = os.path.join(self.root, "var/run/ld.so.hints")
                wr(hints, "the image's")
                before = self.files()
                r = self.run_it(system)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(self.files() - before, self.OURS | {prefix + "/bin/nano"})
                self.assertEqual(rd(hints), "the image's")
        self.setUp()
        self.pkg("nano", {"bin/PaxHeader/nano": "30 path=bin/a-very-long-name\n"}, ext="tgz")
        self.assertIn("can't read its long file names", self.run_it("NetBSD").stderr)

    def test_files_there_already(self):
        """The same file stays; another isn't overwritten."""
        self.pkg("a", {"/usr/local/lib/libz.so": "same", "/usr/local/lib/l": ("link", "libz.so")})
        wr(os.path.join(self.root, "usr/local/lib/libz.so"), "same")
        os.symlink("libz.so", os.path.join(self.root, "usr/local/lib/l"))
        self.assertEqual(self.run_it().returncode, 0)
        os.unlink(os.path.join(self.root, "root/.bashrc"))
        wr(os.path.join(self.root, "usr/local/lib/libz.so"), "the image's own")
        r = self.run_it()
        self.assertEqual(r.returncode, 1)
        self.assertIn("/usr/local/lib/libz.so: there is another one already", r.stderr)
        self.assertEqual(rd(os.path.join(self.root, "usr/local/lib/libz.so")), "the image's own")

    def test_refusals(self):
        self.pkg("a", {"/usr/local/bin/a": ("x", 0o4755)})
        self.assertIn("setuid or setgid", self.run_it().stderr)
        self.pkgs = []
        self.pkg("a", {"/usr/local/bin/a": "x"}, "usr/local/lib/gone.so")
        self.assertIn("a.pkg has no usr/local/lib/gone.so", self.run_it().stderr)
        self.pkgs = []
        self.pkg("a", {"/usr/local/bin/a": "x"})
        wr(os.path.join(self.d, "in", "a.pkg"), "<html>")
        self.assertIn("not a package", self.run_it().stderr)
        self.root = "/"
        self.assertIn("isn't an image's root", self.run_it().stderr)

    def test_a_tool_that_fails(self):
        """Refused, with what it said; /dev is unmounted and the hints are gone all the same."""
        for fail in ("rsync --version", "ddrescue --version", "smartctl --version", "showall", "command -v ping", "--rcfile"):
            with self.subTest(fail):
                self.setUp()
                self.pkg("a", {"/usr/local/bin/a": "x"})
                r = self.run_it(fail=fail)
                self.assertEqual(r.returncode, 1)
                self.assertIn("the tools don't work in", r.stderr)
                self.assertEqual(rd(self.log).splitlines()[-1], f"umount {self.root}/dev")
                self.assertFalse(os.path.exists(os.path.join(self.root, "var/run/ld-elf.so.hints")))


class Image(unittest.TestCase):
    """What the images' checks and manifests have for it."""

    def test_checks_and_manifest(self):
        for p in ("linux", *B.TABLE):
            checks = rd(os.path.join(STICK, p, "checks.sh")).splitlines()
            mine = [x for x in checks if x.startswith(("check user-tools ", "check menu-bash "))]
            self.assertEqual(len(mine), 2, p)
            for x in mine:
                self.assertLess(len(x), 300 if p == "freebsd" else 1000, p)
                self.assertEqual(subprocess.run([SH, "-n"], input=x, text=True).returncode, 0)
            for tool in ("bash", "nano", "rsync", "less", "ifconfig", "ping"):
                self.assertIn(f'"{tool} ', mine[0], p)
            mf = [x for x in rd(os.path.join(STICK, p, "manifest.sh")).splitlines() if x.startswith("mf user-tools ")]
            self.assertEqual(len(mf), 1, p)
            if p in B.TABLE:
                for tool in ("ddrescue", "smartctl"):
                    self.assertIn(f'"{tool} --version"', mine[0], p)
                want = {n.partition("--")[0] for n in B.TABLE[p]["want"]}
                self.assertEqual(set(mf[0].split("(")[1].split(")")[0].split("|")), want, p)

    def test_checks_fail_without_the_tools(self):
        """On an image with none of them, each check says FAIL (boot-test.py's own check function)."""
        text = rd(os.path.join(STICK, "boot-test.py"))
        func = text[text.index("check() { n=$1;"):]
        func = func[:func.index('"""')]
        with tempfile.TemporaryDirectory() as d:
            for c in ("sh", "tr", "cut"):
                os.symlink(shutil.which(c), os.path.join(d, c))
            for p in ("linux", *B.TABLE):
                mine = [x for x in rd(os.path.join(STICK, p, "checks.sh")).splitlines()
                        if x.startswith(("check user-tools ", "check menu-bash "))]
                r = subprocess.run([SH], input=func + "\n".join(mine) + "\n", text=True, capture_output=True, env={"PATH": d})
                self.assertEqual([x.split()[2] for x in r.stdout.splitlines()], ["FAIL", "FAIL"], (p, r.stdout, r.stderr))


if __name__ == "__main__":
    unittest.main()
