"""stick/release_gpg.py: an .rpm's header out, its signature in, and the key file (docs/design/distribution.md,
"Built (DI6)").  The .rpm files, keys and signatures here are made up; nothing could check them.  One test
uses a real .rpm and a throwaway key, where gpg and rpm are there (Chopin).
"""

import hashlib
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
STICK = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "stick")
sys.path.insert(0, STICK)
was, sys.dont_write_bytecode = sys.dont_write_bytecode, True
import release_gpg as RG  # noqa: E402
sys.dont_write_bytecode = was

TOOL = os.path.join(STICK, "release_gpg.py")


def rd(p):
    with open(p, "rb") as f:
        return f.read()


def wr(p, data):
    with open(p, "wb") as f:
        f.write(data)
    return p


def packet(tag, body):
    """As gpg writes it: a head of the older form, and a length of two bytes."""
    return bytes([0x80 | tag << 2 | 1]) + struct.pack(">H", len(body)) + body


SIG = packet(2, b"\4\0\1\x0a" + b"s" * 500)


def key(n, name=b"BackOtter packages", algorithm=1, version=4, tag=6):
    return packet(tag, bytes([version]) + b"\0\0\0" + bytes([n, algorithm]) + b"n" * 500) + packet(13, name) + packet(2, b"\4\x13\1" + b"s" * 400)


def rpm(version="0.9.1", machine="x86_64", sign=True, payload=b"the files", **other):
    """A small .rpm with one folder, one program and one file; OTHER: tag_N=(type, count, bytes)."""
    text = {1000: "backotter", 1001: version, 1002: "1", 1004: "Backups & more", 1005: "Two\nlines", 1014: "GPL-3.0-or-later",
            1020: "https://kotter.dev/", 1022: machine, 1044: f"backotter-{version}-1.src.rpm"}
    names = [b"backotter", b"bko-backup", b"LICENSE"]
    tags = {k: (9 if k in (1004, 1005) else 6, 1, v.encode() + b"\0") for k, v in text.items()} | {
        1006: (4, 1, struct.pack(">I", 1767225600)), 1009: (4, 1, struct.pack(">I", 5000)),
        1030: (3, 3, struct.pack(">3H", 0o40755, 0o100755, 0o100644)), 1037: (4, 3, struct.pack(">3I", 0, 0, 128)),
        1116: (4, 3, struct.pack(">3I", 0, 1, 2)), 1117: (8, 3, b"".join(n + b"\0" for n in names)),
        1118: (8, 3, b"/usr/libexec/\0/usr/sbin/\0/usr/share/licenses/backotter/\0"),
        1047: (8, 1, b"backotter\0"), 1112: (4, 1, struct.pack(">I", 8)), 1113: (8, 1, f"{version}-1\0".encode()),
        1049: (8, 2, b"/bin/sh\0rpmlib(CompressedFileNames)\0"), 1048: (4, 2, struct.pack(">2I", 1280, 0x100000a)), 1050: (8, 2, b"\x003.0.4-1\0"),
        5092: (8, 1, hashlib.sha256(payload).hexdigest().encode() + b"\0")} | {int(k[4:]): v for k, v in other.items()}
    main = RG.build(63, [(k, *v) for k, v in tags.items()])
    sig = RG.build(62, [(1000, 4, 1, struct.pack(">I", len(main + payload))), (1007, 4, 1, struct.pack(">I", 9000)),
                        (1004, 7, 16, b"m" * 16), (1008, 7, 4128, bytes(4128)), (273, 6, 1, hashlib.sha256(main).hexdigest().encode() + b"\0")])
    data = RG.LEAD + bytes(92) + sig + b"\0" * (-len(sig) % 8) + main + payload
    return RG.insert(data, SIG) if sign else data


class Case(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t, self.out = t.name, os.path.join(t.name, "out")

    def run_tool(self, word, *args, out=None):
        """ARGS: bytes are put in a file first."""
        files = [wr(os.path.join(self.t, str(i)), a) for i, a in enumerate(args)]
        last = files[1:] if word == "keyring" else []
        return subprocess.run([sys.executable, TOOL, word, *(files[:1] if last else files), out or self.out, *last], capture_output=True, text=True, timeout=60)

    def made(self, *args, **kw):
        r = self.run_tool(*args, **kw)
        self.assertEqual(r.returncode, 0, r.stderr)
        return rd(kw.get("out") or self.out), r

    def refuses(self, text, *args):
        r = self.run_tool(*args)
        self.assertEqual((r.returncode, r.stdout), (2, ""), r.stderr)
        self.assertIn(text, r.stderr)
        self.assertEqual([n for n in os.listdir(self.t) if n.startswith("out")], [])


class Rpm(Case):
    def test_the_header_out(self):
        data = rpm(sign=False)
        got = self.made("header", data)[0]
        self.assertEqual(got[:4].hex(), "8eade801")
        self.assertTrue(data.endswith(got + b"the files"))

    def test_the_signature_in(self):
        before = rpm(sign=False)
        after = self.made("insert", before, SIG)[0]
        (old, start, main, _), (new, start2, main2, _) = RG.parts(before), RG.parts(after)
        self.assertEqual((after[:96], after[start2:], main2), (before[:96], before[start:], main))
        self.assertEqual(start2 % 8, 0)
        # (the region's own entry names the number of entries; the reserved room goes)
        self.assertEqual([e for e in new if e[0] != 62], sorted([e for e in old if e[0] not in (62, 1008)] + [(268, 7, len(SIG), SIG)]))
        self.assertEqual(new[0][:3], (62, 7, 16))
        self.assertEqual(struct.unpack(">IIiI", new[0][3]), (62, 7, -16 * len(new), 16))

    def test_signed_twice(self):
        self.refuses("has a signature already", "insert", rpm(), SIG)
        for tag in (267, 278, 1002, 1005):
            es, start, _, _ = RG.parts(rpm(sign=False))
            h = RG.build(62, [e for e in es if e[0] != 62] + [(tag, 7, 4, b"sign")])
            data = RG.LEAD + bytes(92) + h + b"\0" * (-len(h) % 8) + rpm(sign=False)[start:]
            self.refuses("has a signature already", "insert", data, SIG)

    def test_no_signature(self):
        for bad in (b"", b"-----BEGIN PGP SIGNATURE-----\n", SIG + SIG, SIG[:-1], SIG + b"\0", key(1), SIG[:2], SIG[:1], b"\xc2",
                    packet(2, b"\4\1\1" + b"s" * 500), packet(2, b"\4\0\x16" + b"s" * 64), packet(2, b"\3\0\1" + b"s" * 64)):
            with self.subTest(sig=bad[:8]):
                with self.assertRaises(RG.Refused):
                    RG.insert(rpm(sign=False), bad)
        self.refuses("SIG isn't one binary signature", "insert", rpm(sign=False), SIG + SIG)

    def test_cut_and_damaged(self):
        data = rpm(sign=False)
        _, start, _, stop = RG.parts(data)
        for n in range(stop):
            with self.assertRaises(RG.Refused, msg=n):
                RG.parts(data[:n])
        for at, b in ((0, b"!"), (96, b"!"), (start, b"!"), (104, b"\xff"), (108, b"\xff"), (start + 8, b"\xff"),
                      (start + 32 + 4, b"\0\0\0\x0b"), (start + 32 + 8, b"\xff"), (start + 32 + 12, b"\xff")):
            with self.assertRaises(RG.Refused, msg=at):
                RG.parts(data[:at] + b + data[at + len(b):])
        self.refuses("ends inside an rpm header", "header", data[:stop - 1])
        self.refuses("isn't an .rpm", "insert", b"!<arch>\n", SIG)

    def test_files(self):
        r = subprocess.run([sys.executable, TOOL, "header", os.path.join(self.t, "none"), self.out], capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        wr(self.out, b"other")
        self.assertEqual(self.run_tool("header", rpm()).returncode, 2)
        self.assertEqual(rd(self.out), b"other")


class Keyring(Case):
    def test_one_two_and_two_blocks(self):
        a, b = key(1), key(2)
        for text, want in ((RG.armor(a), a), (RG.armor(a + b), a + b), (RG.armor(a) + RG.armor(b), a + b),
                           (RG.armor(a).replace(b"BLOCK-----\n\n", b"BLOCK-----\nComment: one\n\n"), a)):
            got, r = self.made("keyring", text)
            self.assertEqual(got, want)
            self.assertEqual(len(r.stdout.split()), want.count(b"BackOtter packages"))
            os.unlink(self.out)
        self.assertEqual(self.made("keyring", RG.armor(a) + RG.armor(b), out=self.out + ".asc")[0], RG.armor(a) + RG.armor(b))

    def test_only_those_that_the_last_release_had(self):
        old, new, other = key(1), key(2), key(3)
        got, r = self.made("keyring", RG.armor(new + old), RG.armor(old))
        self.assertEqual((got, r.stderr), (old, ""))
        os.unlink(self.out)
        got, r = self.made("keyring", RG.armor(new + old), RG.armor(other))
        self.assertEqual(got, new + old)
        self.assertIn("share no key", r.stderr)

    def test_refused(self):
        a = RG.armor(key(1))
        i = a.index(b"\n\n") + 20
        for text, bad in (("nothing else", b""), ("nothing else", key(1)), ("nothing else", a[:-20]), ("nothing else", b"my key:\n" + a),
                          ("nothing else", a + RG.armor(key(2))[:200]), ("nothing else", a.replace(b"PUBLIC", b"PRIVATE")),
                          ("damaged", a[:i] + (b"A" if a[i:i + 1] != b"A" else b"B") + a[i + 1:]), ("damaged", a[:i] + a[i + 4:]),
                          ("RSA key of version 4", RG.armor(key(1, algorithm=22))), ("RSA key of version 4", RG.armor(key(1, version=6))),
                          ("something else", RG.armor(key(1, tag=5))), ("something else", RG.armor(key(1) + packet(7, b"secret"))),
                          ("damaged", RG.armor(key(1)[:-1])), ("another name", RG.armor(key(1) + key(2, name=b"Somebody"))),
                          ("another name", RG.armor(key(1, name=b"BackOtter packages <a@b>"))), ("another name", RG.armor(key(1) + packet(13, b"Second")))):
            with self.subTest(text=text, bad=bad[:80]):
                self.refuses(text, "keyring", bad)


def gpg_home(case):
    """A GNUPGHOME of its own, in the system's short temporary folder: its socket's path may not be long."""
    home = tempfile.mkdtemp(prefix="bko-gpg.")
    env = {**os.environ, "GNUPGHOME": home, "HOME": home, "LC_ALL": "C"}
    case.addCleanup(shutil.rmtree, home, ignore_errors=True)
    case.addCleanup(subprocess.run, ["gpgconf", "--kill", "all"], env=env)
    return env


def real_rpm(folder, version, machine, env):
    """A small .rpm by rpmbuild, unsigned, with one of each thing that the lists tell."""
    spec = f"""Name: backotter
Version: {version}
Release: 1
Summary: Backups & <more>
License: GPL-3.0-or-later AND MIT
URL: https://kotter.dev/
AutoReqProv: no
Requires: coreutils >= 1:2.0-1, tar
%description
Two "lines" & more,
with a break.
%install
mkdir -p %{{buildroot}}/usr/share/backotter %{{buildroot}}/usr/sbin %{{buildroot}}/etc %{{buildroot}}/var/log
echo {version} >%{{buildroot}}/usr/share/backotter/a; echo b >%{{buildroot}}/usr/sbin/bko-backup; echo c >%{{buildroot}}/etc/b.conf; echo >%{{buildroot}}/var/log/b.log
%post
true
%files
/usr/share/backotter
/usr/sbin/bko-backup
/etc/b.conf
%ghost /var/log/b.log
"""
    wr(os.path.join(folder, "s.spec"), spec.encode())
    subprocess.run(["rpmbuild", "-bb", "--quiet", "--target", f"{machine}-linux", "--define", f"_topdir {folder}/rb", "--define", f"_dbpath {folder}/db",
                    os.path.join(folder, "s.spec")], env=env, check=True, capture_output=True, timeout=120)
    return os.path.join(folder, "rb", "RPMS", machine, f"backotter-{version}-1.{machine}.rpm")


@unittest.skipUnless(all(map(shutil.which, ("gpg", "gpgv", "rpmbuild", "rpmkeys"))), "needs gpg and rpm")
class Real(Case):
    def test_rpm_takes_the_signature(self):
        env = gpg_home(self)
        run = lambda *a: subprocess.run(a, env=env, capture_output=True, text=True, timeout=300)  # noqa: E731
        p = lambda n: os.path.join(self.t, n)  # noqa: E731
        for _ in range(2):
            self.assertEqual(run("gpg", "--batch", "--yes", "--passphrase", "", "--quick-generate-key", "BackOtter packages", "rsa3072", "sign", "never").returncode, 0)
        fprs = [x.split(":")[9] for x in run("gpg", "--list-keys", "--with-colons").stdout.splitlines() if x.startswith("fpr")]
        self.assertEqual(len(fprs), 2)
        for i, f in enumerate(fprs):
            wr(p(f"{i}.asc"), run("gpg", "--armor", "--export", f).stdout.encode())
            r = run(sys.executable, TOOL, "keyring", p(f"{i}.asc"), p(f"ring{i}"))
            self.assertEqual((r.returncode, r.stdout), (0, f + "\n"), r.stderr)
            self.assertEqual(rd(p(f"ring{i}")), subprocess.run(["gpg", "--export", f], env=env, capture_output=True).stdout)
        both = run("gpg", "--armor", "--export").stdout.encode()
        wr(p("both.asc"), both)
        self.assertEqual(run(sys.executable, TOOL, "keyring", p("both.asc"), p("first.asc"), p("0.asc")).returncode, 0)
        self.assertEqual(rd(p("first.asc")), rd(p("0.asc")))
        # (rpm gets both keys out of what the tool writes.)
        self.assertEqual(run(sys.executable, TOOL, "keyring", p("both.asc"), p("two.asc")).returncode, 0)
        os.mkdir(p("db2"))
        self.assertEqual(run("rpmkeys", "--dbpath", p("db2"), "--import", p("two.asc")).returncode, 0)
        self.assertEqual(len(run("rpm", "--dbpath", p("db2"), "-qa", "gpg-pubkey*").stdout.split()), 2)
        plain = real_rpm(self.t, "0.9.1", "x86_64", env)
        self.assertEqual(run(sys.executable, TOOL, "header", plain, p("h")).returncode, 0)
        self.assertEqual(run("gpg", "-u", fprs[0], "--digest-algo", "SHA512", "--output", p("h.sig"), "--detach-sign", p("h")).returncode, 0)
        self.assertEqual([run("gpgv", "--keyring", p(f"ring{i}"), p("h.sig"), p("h")).returncode == 0 for i in (0, 1)], [True, False])
        r = run(sys.executable, TOOL, "insert", plain, p("h.sig"), p("signed.rpm"))
        self.assertEqual(r.returncode, 0, r.stderr)
        for i in (0, 1):
            db = p(f"db{i}")
            os.mkdir(db)
            self.assertEqual(run("rpmkeys", "--dbpath", db, "--import", p(f"{i}.asc")).returncode, 0)
            r = run("rpmkeys", "--dbpath", db, "-Kv", p("signed.rpm"))
            lines = r.stdout.splitlines()[1:]
            self.assertEqual(r.returncode == 0 and all(x.endswith(": OK") for x in lines), i == 0, r.stdout)
            self.assertIn("RSA/SHA512 Signature", r.stdout)
        q = "[%{FILENAMES} %{FILEDIGESTS}\n]%{NAME} %{VERSION} %{SHA256HEADER}"
        self.assertEqual(*(run("rpm", "--dbpath", p("db0"), "-qp", "--qf", q, f).stdout for f in (plain, p("signed.rpm"))))


if __name__ == "__main__":
    unittest.main()
