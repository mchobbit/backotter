"""stick/release_repo.py: the lists for apt, dnf and zypper (docs/design/distribution.md, "Built (DI6)").
Small packages made here; where apt-ftparchive, dpkg-deb and rpm are there (Chopin), real ones too, and
what those programs say of them is compared with the lists, field by field.
"""

import hashlib
import io
import os
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import xml.etree.ElementTree as ET
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_release_gpg as TG  # noqa: E402  (it puts stick/ in sys.path)
from test_release_gpg import rd, wr  # noqa: E402
import release_repo as RR  # noqa: E402

TOOL = os.path.join(TG.STICK, "release_repo.py")
WHEN = 1800000000
RPM, COMMON, REPO, FILES, OTHER = (f"{{http://linux.duke.edu/metadata/{x}}}" for x in ("rpm", "common", "repo", "filelists", "other"))
EMPTY = hashlib.sha256(b"").hexdigest()


def sha(b):
    return hashlib.sha256(b).hexdigest()


def deb(version="0.9.1", arch="amd64", package="backotter", text=None):
    text = text or (f"Package: {package}\nVersion: {version}\nArchitecture: {arch}\nMaintainer: BackOtter <https://kotter.dev/>\n"
                    "Description: whole-computer backups\n More words.\n")
    out = b"!<arch>\n"
    for name, files in (("debian-binary", None), ("control.tar.xz", {"./control": text.encode()}), ("data.tar.xz", {"./usr/a": b"a"})):
        b = io.BytesIO(b"2.0\n")
        if files:
            with tarfile.open(fileobj=b, mode="w:xz") as t:
                for n, c in files.items():
                    m = tarfile.TarInfo(n)
                    m.size = len(c)
                    t.addfile(m, io.BytesIO(c))
        b = b.getvalue()
        out += f"{name:<16}{0:<12}{0:<6}{0:<6}{100644:<8}{len(b):<10}`\n".encode() + b + b"\n" * (len(b) % 2)
    return out


def tree(top):
    return {os.path.relpath(os.path.join(d, f), top): rd(os.path.join(d, f)) for d, _, fs in os.walk(top) for f in fs}


def paragraph(text):
    """{field: value, its folded lines too}."""
    out = {}
    for line in text.splitlines():
        if line[:1] == " ":
            out[k] += "\n" + line
        else:
            k, _, out[k] = line.partition(":")
    return {k: v.strip() for k, v in out.items()}


class Case(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.t, self.out = t.name, os.path.join(t.name, "out")
        self.files = {f"backotter_{v}_{a}.deb": deb(v, a) for v in ("0.9.2", "0.10.0") for a in ("amd64", "arm64")} | {
            f"backotter-{v}-1.{m}.rpm": TG.rpm(v, m) for v in ("0.9.2", "0.10.0") for m in ("x86_64", "aarch64")}

    def put(self, files, folder="in"):
        d = os.path.join(self.t, folder)
        os.makedirs(d, exist_ok=True)
        return [wr(os.path.join(d, n), b) for n, b in files.items()]

    def run_tool(self, paths, out=None):
        return subprocess.run([sys.executable, TOOL, "--when", str(WHEN), "--out", out or self.out, *paths], capture_output=True, text=True, timeout=60)

    def made(self, paths, out=None):
        r = self.run_tool(paths, out)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        return tree(out or self.out)

    def refuses(self, files, *texts, paths=()):
        r = self.run_tool([*self.put(files), *paths])
        self.assertEqual((r.returncode, r.stdout), (2, ""), r.stderr)
        for x in texts:
            self.assertIn(x, r.stderr)
        self.assertEqual(len(r.stderr.splitlines()), len(texts), r.stderr)
        self.assertEqual([n for n in os.listdir(self.t) if n.startswith("out")], [])


class Lists(Case):
    def check(self, got, debs, rpms):
        """Each list names the others with their sums, and the packages in order.  DEBS and RPMS: {architecture: [version]}."""
        paths = {"deb/dists/stable/Release"}
        release = got["deb/dists/stable/Release"].decode()
        self.assertIn("\nDate: Fri, 15 Jan 2027 08:00:00 GMT\nArchitectures: amd64 arm64\nComponents: main\n", release)
        for a, versions in debs.items():
            d = f"main/binary-{a}"
            b = got[f"deb/dists/stable/{d}/Packages"]
            paths |= {f"deb/dists/stable/{d}/Packages", f"deb/dists/stable/{d}/by-hash/SHA256/{sha(b)}"}
            self.assertEqual(got[f"deb/dists/stable/{d}/by-hash/SHA256/{sha(b)}"], b)
            self.assertIn(f"\n {sha(b)} {len(b)} {d}/Packages\n", release)
            ps = [paragraph(x) for x in b.decode().split("\n\n") if x]
            self.assertEqual([(p["Version"], p["Architecture"]) for p in ps], [(v, a) for v in versions])
            for p in ps:
                data = got["deb/" + p["Filename"]]
                paths.add("deb/" + p["Filename"])
                self.assertEqual((p["SHA256"], p["Size"], p["Filename"]), (sha(data), str(len(data)), f"pool/backotter_{p['Version']}_{a}.deb"))
        for m, versions in rpms.items():
            d, sums = f"rpm/{m}/", []
            paths |= {f"{d}repodata/repomd.xml"} | {f"{d}backotter-{v}-1.{m}.rpm" for v in versions}
            md = ET.fromstring(got[f"{d}repodata/repomd.xml"])
            self.assertEqual([x.get("type") for x in md.findall(f"{REPO}data")], ["primary", "filelists", "other"])
            for x, space in zip(md.findall(f"{REPO}data"), (COMMON, FILES, OTHER)):
                path = d + x.find(f"{REPO}location").get("href")
                paths.add(path)
                b = got[path]
                self.assertEqual((x.findtext(f"{REPO}checksum"), x.findtext(f"{REPO}size"), x.findtext(f"{REPO}timestamp")), (sha(b), str(len(b)), str(WHEN)))
                self.assertEqual(path, f"{d}repodata/{sha(b)}-{x.get('type')}.xml")
                top = ET.fromstring(b)
                self.assertEqual(top.get("packages"), str(len(versions)))
                self.assertEqual([p.find(f"{space}version").attrib for p in top], [{"epoch": "0", "ver": v, "rel": "1"} for v in versions])
                sums.append([p.get("pkgid") or p.findtext(f"{COMMON}checksum") for p in top])
            self.assertEqual(sums, [[sha(got[f"{d}backotter-{v}-1.{m}.rpm"]) for v in versions]] * 3)
        self.assertEqual(set(got), paths)

    def test_all(self):
        both = ["0.9.2", "0.10.0"]
        got = self.made(self.put(self.files))
        self.check(got, {"amd64": both, "arm64": both}, {"x86_64": both, "aarch64": both})

    def test_an_architecture_without_packages(self):
        got = self.made(self.put({n: b for n, b in self.files.items() if "amd64" in n or "x86_64" in n}))
        self.check(got, {"amd64": ["0.9.2", "0.10.0"], "arm64": []}, {"x86_64": ["0.9.2", "0.10.0"], "aarch64": []})
        self.assertEqual(got[f"deb/dists/stable/main/binary-arm64/by-hash/SHA256/{EMPTY}"], b"")

    def test_same_bytes(self):
        """In any order, from any folder, and in one that had a killed run's leftovers."""
        a = self.made(self.put(self.files))
        os.makedirs(os.path.join(self.t, "again.part", "deb", "old"))
        b = self.made(self.put(self.files, "elsewhere")[::-1], os.path.join(self.t, "again"))
        self.assertEqual(a, b)
        self.assertEqual(sorted(os.listdir(self.t)), ["again", "elsewhere", "in", "out"])

    def test_links_or_copies(self):
        paths = self.put(self.files)
        link = os.path.join(self.t, "in", "link")
        os.rename(paths[0], link)
        os.symlink(link, paths[0])
        self.made(paths)
        pool = os.path.join(self.out, "deb", "pool", os.path.basename(paths[0]))
        self.assertFalse(os.path.islink(pool))
        self.assertTrue(os.path.samefile(pool, link))
        os.utime(paths[1], (5, 5))
        other = os.path.join(self.t, "other")
        with mock.patch.object(os, "link", side_effect=OSError(18, "another file system")):
            RR.make(other, RR.repositories(paths, WHEN))
        self.assertEqual(tree(other), tree(self.out))
        copy = os.path.join(other, "deb", "pool", os.path.basename(paths[1]))
        self.assertFalse(os.path.samefile(copy, paths[1]))
        self.assertEqual(os.stat(copy).st_mtime, 5)

    def test_an_rpm_in_full(self):
        more = dict(tag_1049=(8, 2, b"tar\0rpmlib(X)\0"), tag_1048=(4, 2, struct.pack(">2I", 12, 0x100000a)), tag_1050=(8, 2, b"1:2.0-3\x003.0-1\0"))
        got = self.made(self.put({"backotter-0.9.1-1.x86_64.rpm": TG.rpm(**more)}))
        p = ET.fromstring(next(b for n, b in got.items() if n.startswith("rpm/x86_64") and n.endswith("-primary.xml")))[0]
        data = got["rpm/x86_64/backotter-0.9.1-1.x86_64.rpm"]
        f = p.find(f"{COMMON}format")
        self.assertEqual([p.findtext(COMMON + x) for x in ("name", "arch", "summary", "description", "url")],
                         ["backotter", "x86_64", "Backups & more", "Two\nlines", "https://kotter.dev/"])
        self.assertEqual(p.find(f"{COMMON}size").attrib, {"package": str(len(data)), "installed": "5000", "archive": "9000"})
        self.assertEqual(p.find(f"{COMMON}time").attrib, {"file": str(WHEN), "build": "1767225600"})
        r = f.find(f"{RPM}header-range")
        self.assertEqual(data[int(r.get("start")):int(r.get("end"))], TG.RG.header(data))
        self.assertEqual([x.attrib for x in f.find(f"{RPM}requires")], [{"name": "tar", "flags": "GE", "epoch": "1", "ver": "2.0", "rel": "3"}])
        self.assertEqual([x.text for x in f.findall(f"{COMMON}file")], ["/usr/sbin/bko-backup"])
        fl = ET.fromstring(next(b for n, b in got.items() if n.startswith("rpm/x86_64") and n.endswith("-filelists.xml")))[0]
        self.assertEqual([(x.text, x.get("type")) for x in fl.findall(f"{FILES}file")],
                         [("/usr/libexec/backotter", "dir"), ("/usr/sbin/bko-backup", None), ("/usr/share/licenses/backotter/LICENSE", None)])


class Refuses(Case):
    def test_names(self):
        names = ("backotter_0.9.1_i386.deb", "backotter-0.9.1-2.x86_64.rpm", "backotter-0.9.1-1.amd64.rpm", "backotter_0.9_amd64.deb", "SHA256SUMS",
                 "backotter-backup-0.9.1-linux-amd64.tar", "backotter-live-linux-0.9.1-amd64.img")
        self.refuses({n: b"" for n in names}, *(f"{n} isn't the name of" for n in names))

    def test_twice(self):
        self.refuses(self.files, "backotter_0.9.2_amd64.deb is given twice",
                     paths=self.put({"backotter_0.9.2_amd64.deb": self.files["backotter_0.9.2_amd64.deb"]}, "elsewhere"))

    def test_another_inside(self):
        d, r = "backotter_0.9.1_amd64.deb", "backotter-0.9.1-1.x86_64.rpm"
        for name, data, says in ((d, deb("0.9.2"), "backotter 0.9.2 amd64"), (d, deb(arch="arm64"), "backotter 0.9.1 arm64"), (d, deb(package="other"), "other 0.9.1 amd64"),
                                 (r, TG.rpm("0.9.2"), "backotter 0.9.2 1 x86_64"), (r, TG.rpm(machine="aarch64"), "backotter 0.9.1 1 aarch64"),
                                 (r, TG.rpm(tag_1002=(6, 1, b"2\0")), "backotter 0.9.1 2 x86_64"), (r, TG.rpm(tag_1000=(6, 1, b"other\0")), "other 0.9.1 1 x86_64"),
                                 (r, TG.rpm(tag_1003=(4, 1, b"\0\0\0\1")), "1:backotter 0.9.1 1 x86_64")):
            with self.subTest(says=says):
                self.refuses({name: data}, f"says inside that it is \"{says}\"")
                shutil.rmtree(os.path.join(self.t, "in"))

    def test_unsigned_cut_damaged(self):
        d, r = deb(), TG.rpm()
        self.refuses({"backotter-0.9.1-1.x86_64.rpm": TG.rpm(sign=False), "backotter-0.9.1-1.aarch64.rpm": TG.rpm(machine="aarch64")[:-1],
                      "backotter_0.9.1_amd64.deb": d[:-1], "other": b""},
                     "it isn't signed", "cut or damaged", "it isn't a whole .deb", "isn't the name of")
        shutil.rmtree(os.path.join(self.t, "in"))
        for name, data, cuts in (("backotter_0.9.1_amd64.deb", d, range(0, len(d), 7)), ("backotter-0.9.1-1.x86_64.rpm", r, range(0, len(r), 37))):
            p = self.put({name: data})
            for n in cuts:
                wr(p[0], data[:n])
                with self.assertRaises(RR.RM.Refused, msg=(name, n)):
                    RR.repositories(p, WHEN)
        for bad in (b"", d.replace(b"control.tar.xz", b"control.tar.gz"), d + d[8:], d[:56] + b"-60       " + d[66:], deb(text="Package: backotter\n")):
            p = self.put({"backotter_0.9.1_amd64.deb": bad})
            with self.assertRaises(RR.RM.Refused, msg=bad[:70]):
                RR.repositories(p, WHEN)

    def test_out_is_there(self):
        os.mkdir(self.out)
        r = self.run_tool(self.put(self.files))
        self.assertEqual((r.returncode, os.listdir(self.out)), (2, []))
        self.assertIn("is there already", r.stderr)

    def test_no_file(self):
        self.assertEqual(self.run_tool([os.path.join(self.t, "backotter_0.9.1_amd64.deb")]).returncode, 1)


@unittest.skipUnless(all(map(shutil.which, ("apt-ftparchive", "dpkg-deb", "rpmbuild", "rpm"))), "needs apt-ftparchive, dpkg-deb and rpm")
class Real(Case):
    def sh(self, *a, **kw):
        return subprocess.run(a, capture_output=True, text=True, check=True, timeout=120, env={**os.environ, "HOME": self.t, "LC_ALL": "C"}, **kw).stdout

    def test_debs(self):
        d = os.path.join(self.t, "tree")
        os.makedirs(os.path.join(d, "DEBIAN"))
        wr(os.path.join(d, "a"), b"a")
        paths = []
        for v, a in (("0.9.1", "amd64"), ("0.9.1", "arm64"), ("0.9.2", "amd64")):
            wr(os.path.join(d, "DEBIAN", "control"), f"""Package: backotter
Version: {v}
Architecture: {a}
Maintainer: BackOtter <https://kotter.dev/>
Installed-Size: 1
Section: admin
Priority: optional
Homepage: https://kotter.dev/
Description: whole-computer backups: all
 Two lines,
 with a break.
""".encode())
            paths.append(os.path.join(self.t, f"backotter_{v}_{a}.deb"))
            self.sh("dpkg-deb", "--root-owner-group", "-Zxz", "--build", d, paths[-1])
        self.made(paths)
        deb, dist = os.path.join(self.out, "deb"), os.path.join(self.out, "deb", "dists", "stable")
        for a in ("amd64", "arm64"):
            theirs = [paragraph(x) for x in self.sh("apt-ftparchive", "--arch", a, "packages", "pool", cwd=deb).split("\n\n") if x]
            ours = [paragraph(x) for x in rd(os.path.join(dist, "main", f"binary-{a}", "Packages")).decode().split("\n\n") if x]
            for x in theirs:
                for k in ("MD5sum", "SHA1", "SHA512"):      # (SHA256 is enough for every apt)
                    x.pop(k, None)
            self.assertEqual(sorted(theirs, key=lambda x: x["Version"]), ours)
            self.assertEqual(len(ours), {"amd64": 2, "arm64": 1}[a])
        theirs, ours = (paragraph(x) for x in (self.sh("apt-ftparchive", "release", ".", cwd=dist), rd(os.path.join(dist, "Release")).decode()))
        self.assertEqual([x.split() for x in theirs["SHA256"].splitlines() if x.endswith("/Packages")], [x.split() for x in ours["SHA256"].splitlines()])

    def test_rpms(self):
        env = {**os.environ, "HOME": self.t}
        paths = [os.path.join(self.t, f"backotter-{v}-1.{m}.rpm") for v, m in (("0.9.1", "x86_64"), ("0.9.1", "aarch64"), ("0.9.2", "x86_64"))]
        for p in paths:
            v, m = os.path.basename(p)[10:15], p.split(".")[-2]
            wr(p, TG.RG.insert(rd(TG.real_rpm(self.t, v, m, env)), TG.SIG))
        self.made(paths)
        db = os.path.join(self.t, "nodb")
        for p in paths:
            q = lambda *a: self.sh("rpm", "--dbpath", db, "--nosignature", "-qp", *a, p)  # noqa: E731
            m, data = p.split(".")[-2], rd(p)
            rows = {k: next(x for x in ET.parse(os.path.join(self.out, "rpm", m, "repodata", n)).getroot() if sha(data) in (x.get("pkgid"), x.findtext(f"{COMMON}checksum")))
                    for n in os.listdir(os.path.join(self.out, "rpm", m, "repodata")) for k in ("primary", "filelists") if k in n}
            x = rows["primary"]
            f, ver = x.find(f"{COMMON}format"), x.find(f"{COMMON}version")
            ours = [x.findtext(COMMON + k) for k in ("name", "arch", "summary", "description", "url")] + [ver.get(k) for k in ("epoch", "ver", "rel")] + \
                [x.find(f"{COMMON}time").get("build")] + [x.find(f"{COMMON}size").get(k) for k in ("installed", "archive")] + \
                [f.findtext(RPM + k) for k in ("license", "buildhost", "sourcerpm", "group")]
            self.assertEqual("|".join(ours), q("--qf", "%{NAME}|%{ARCH}|%{SUMMARY}|%{DESCRIPTION}|%{URL}|%{EPOCHNUM}|%{VERSION}|%{RELEASE}|%{BUILDTIME}|%{SIZE}|%{ARCHIVESIZE}|"
                                                       "%{LICENSE}|%{BUILDHOST}|%{SOURCERPM}|%{GROUP}"))
            for what in ("provides", "requires"):
                sign = {"EQ": "=", "GE": ">="}
                ours = [e.get("name") + (f" {sign[e.get('flags')]} " + (f"{e.get('epoch')}:" if e.get("epoch") != "0" else "") + f"{e.get('ver')}-{e.get('rel')}" if e.get("flags") else "")
                        for e in f.find(RPM + what)]
                self.assertEqual(ours, [y for y in q(f"--{what}").splitlines() if not y.startswith("rpmlib(")])
                self.assertGreater(len(ours), 1)
            ours = [(y.text, y.get("type")) for y in rows["filelists"].findall(f"{FILES}file")]
            theirs = [y.split() for y in q("--qf", r"[%{FILENAMES} %{FILEMODES:perms} %{FILEFLAGS}\n]").splitlines()]
            self.assertEqual(ours, [(n, "dir" if perms[0] == "d" else "ghost" if int(fl) & 64 else None) for n, perms, fl in theirs])
            self.assertEqual({t for _, t in ours}, {"dir", "ghost", None})
            self.assertEqual([y.text for y in f.findall(f"{COMMON}file")], ["/etc/b.conf", "/usr/sbin/bko-backup"])


if __name__ == "__main__":
    unittest.main()
