"""bko-backup's packages (docs/design/distribution.md, "Built (DI2)"): the .deb and the .rpm that
stick/backup-tarball.sh --kinds makes with stick/backup-package.sh.

From test_backup_bin's small set; nothing is installed.  Linux; the .deb needs dpkg-deb, and the .rpm
rpmbuild: without it those tests are skipped, and only the text of its spec is tested.
"""

import hashlib
import io
import os
import shutil
import subprocess
import sys
import tarfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_backup_bin as BB  # noqa: E402
from test_backup_bin import BASH, GET, LINUX, STICK, THREE, program, rd, sha, wr  # noqa: E402

GPL3 = "/usr/share/common-licenses/GPL-3"
DEB = LINUX and shutil.which("dpkg-deb") and os.path.exists(GPL3)
RPM = LINUX and shutil.which("rpmbuild") and os.path.exists(GPL3)
WHEN = 1767225600
DIR = "/usr/libexec/backotter"
ARCHES = (("amd64", "linux", "x86_64"), ("arm64", "linux-arm64", "aarch64"))
INSTALL, REMOVE = (os.path.join(STICK, f"backup-package-{n}.sh") for n in ("install", "remove"))
KNOWS = DIR + "/bko-backup"     # (what makes a bko-backup new enough for a package)
KEY_FILE = "/usr/share/backotter/backotter-packages.asc"
# What both packages hold: path: (mode, a link's target).
BOTH = {DIR: (0o755, ""), DIR + "/SHA256SUMS": (0o644, ""), "/usr/sbin/bko-backup": (0o777, "../libexec/backotter/bko-backup"),
        "/usr/bin/backotter-get": (0o777, "../libexec/backotter/backotter-get"),
        "/usr/share/backotter": (0o755, ""), KEY_FILE: (0o644, ""),
        **{f"{DIR}/{n}": (0o755, "") for n in ("backotter-get", *THREE)}}
KEY = "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\na made-up key\n-----END PGP PUBLIC KEY BLOCK-----\n"
LICENCE = ("GPL-3.0-or-later AND GPL-3.0-or-later WITH GCC-exception-3.1 AND LGPL-2.1-or-later AND "
           "Apache-2.0 WITH LLVM-exception AND ")
NEEDRESTART = """# BackOtter: a backup that is running isn't restarted when its package is upgraded.
$nrconf{override_rc}->{qr(^bko-backup\\.service$)} = 0;
"""


def out(*cmd):
    return subprocess.run(cmd, check=True, capture_output=True).stdout


class PackageCase(BB.SetCase):
    VERSION = "0.2.0"

    def setUp(self):
        super().setUp()
        self.out = os.path.join(self.t, "rel")
        self.key = os.path.join(self.t, "key.asc")
        wr(self.key, KEY)
        self.assertEqual(self.refresh().returncode, 0)

    def env(self, **over):
        return super().env(**{"PACKAGE_KEY": self.key, **over})

    def bytes(self, p, tag=""):
        return program("bko-backup", p, KNOWS, tag)

    def built(self, p, commit=BB.B40, tag=""):
        wr(os.path.join(self.src, p, "bko-backup"), self.bytes(p, tag), 0o755)
        wr(os.path.join(self.src, p, "bko-backup.build"), BB.build_note(self.bytes(p, tag), commit, self.VERSION))

    def again(self, version=None, tag=""):
        """The set anew, of another VERSION or other bytes."""
        self.VERSION = version or self.VERSION
        for p in self.PLATS:
            self.built(p, tag=tag)
        r = self.refresh()
        self.assertEqual(r.returncode, 0, r.stderr)

    def make(self, *args, **over):
        return subprocess.run([BASH, os.path.join(STICK, "backup-tarball.sh"), "--out", self.out] + list(args),
                              env=self.env(**over), capture_output=True, text=True, timeout=120)

    def made(self, *args, **over):
        r = self.make(*args, **over)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        return self.there()

    def there(self):
        """OUT's files with their bytes; SHA256SUMS names each of the others, and only them."""
        d = {n: rd(os.path.join(self.out, n), "rb") for n in os.listdir(self.out)}
        self.assertEqual(d["SHA256SUMS"].decode(), "".join(f"{sha(d[n])}  {n}\n" for n in sorted(d) if n != "SHA256SUMS"))
        return d

    def refuses(self, text, *args, **over):
        """Exit 2 with TEXT, and OUT as it was."""
        was = self.there() if os.path.exists(self.out) else None
        r = self.make(*args, **over)
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(text, r.stderr)
        self.assertEqual(self.there() if os.path.exists(self.out) else None, was)

    def sums(self, plat):
        return "".join(f"{sha(x)}  {n}\n" for n, x in self.files(plat).items())

    def files(self, plat):
        return {"backotter-get": rd(GET, "rb"), "bko-backup": self.bytes(plat), "bko-holt": program("bko-holt", plat),
                "rustic-bko": program("rustic-bko", plat)}

    def licence(self, data):
        t = data.decode()
        for x in ("GPL-3.0-or-later", "Apache-2.0 or MIT", "Copyright (c) 2022 Alexander Weiss",
                  "Permission is hereby granted, free of charge", "bko-backup and bko-holt", "the Rust libraries in\nrustic-bko",
                  "The Rust standard library", "GCC RUNTIME LIBRARY EXCEPTION", "GNU LESSER GENERAL PUBLIC LICENSE", "a made-up library 1.0.0",
                  "Copyright (c) 2019-2026 Frank Denis", "Copyright (c) 2006-2009 Graydon Hoare", "2009-2013 Mozilla Foundation"):
            self.assertIn(x, t)
        self.assertNotIn("aren't listed here yet", t)
        self.assertTrue(data.endswith(rd(GPL3, "rb")))


@unittest.skipUnless(DEB, "needs Linux, dpkg-deb and the GPL's text (Debian)")
class Deb(PackageCase):
    NAMES = ["backotter_0.2.0_amd64.deb", "backotter_0.2.0_arm64.deb"]

    def tar(self, name, part):
        return tarfile.open(fileobj=io.BytesIO(out("dpkg-deb", part, os.path.join(self.out, name))))

    def test_what_it_holds(self):
        self.assertEqual(sorted(self.made("--kinds", "deb")), ["SHA256SUMS"] + self.NAMES)
        want = dict(BOTH)
        for d in ("", "/etc", "/etc/needrestart", "/etc/needrestart/conf.d", "/usr", "/usr/bin", "/usr/libexec", "/usr/sbin", "/usr/share",
                  "/usr/share/doc", "/usr/share/doc/backotter"):
            want[d] = (0o755, "")
        want["/usr/share/doc/backotter/copyright"] = want["/etc/needrestart/conf.d/backotter.conf"] = (0o644, "")
        for (arch, plat, _), name in zip(ARCHES, self.NAMES):
            with self.subTest(arch=arch), self.tar(name, "--fsys-tarfile") as t, self.tar(name, "--ctrl-tarfile") as c:
                self.assertEqual({m.name.lstrip("."): (m.mode, m.linkname) for m in t.getmembers()}, want)
                self.assertEqual({m.name: m.mode for m in c.getmembers()},
                                 {".": 0o755, "./control": 0o644, "./md5sums": 0o644, "./postinst": 0o755, "./prerm": 0o755})
                self.assertEqual({(m.uid, m.gid, m.uname, m.gname, m.mtime) for m in t.getmembers() + c.getmembers()},
                                 {(0, 0, "root", "root", WHEN)})
                have = {m.name[1:]: t.extractfile(m).read() for m in t.getmembers() if m.isreg()}
                self.assertEqual({n: have[f"{DIR}/{n}"] for n in ("backotter-get", *THREE)}, self.files(plat))
                self.assertEqual(have[DIR + "/SHA256SUMS"].decode(), self.sums(plat))
                self.assertEqual(have["/etc/needrestart/conf.d/backotter.conf"].decode(), NEEDRESTART)
                self.licence(have["/usr/share/doc/backotter/copyright"])
                self.assertEqual(have[KEY_FILE].decode(), KEY)
                self.assertEqual(c.extractfile("./postinst").read(), rd(INSTALL, "rb"))
                self.assertEqual(c.extractfile("./prerm").read(), rd(REMOVE, "rb"))
                self.assertEqual(c.extractfile("./md5sums").read().decode(),
                                 "".join(f"{hashlib.md5(have[n]).hexdigest()}  {n[1:]}\n" for n in sorted(have)))
                kib = sum((len(x) + 1023) // 1024 for x in have.values())
                self.assertEqual(c.extractfile("./control").read().decode(), f"""Package: backotter
Version: 0.2.0
Architecture: {arch}
Maintainer: BackOtter <https://kotter.dev/>
Installed-Size: {kib}
Section: admin
Priority: optional
Homepage: https://kotter.dev/
Description: whole-computer backups that restore to an empty disk
 BackOtter backs up this computer with its disk layout, so that its rescue
 image can rebuild the whole system. Installing it sets up no backups:
 run "bko-backup setup" as root for that.
""")

    def test_the_same_set_gives_the_same_bytes(self):
        a = self.made("--kinds", "deb")
        for n in THREE:
            os.utime(os.path.join(self.kb, "linux-amd64", n), (1, 1))
        shutil.rmtree(self.out)
        os.mkdir(self.out)
        os.chmod(self.out, 0o2775)      # (a set-group-ID folder's own folders have that bit too)
        self.assertEqual(self.made("--kinds", "deb"), a)
        # A time that is still to come, which dpkg-deb alone would not give the files.
        self.made("--kinds", "deb", "--replace", "amd64", SOURCE_DATE_EPOCH="4102444800")
        for part in ("--fsys-tarfile", "--ctrl-tarfile"):
            with self.tar(self.NAMES[0], part) as t:
                self.assertEqual({m.mtime for m in t.getmembers()}, {4102444800})

    def test_the_tarballs_are_as_without_kinds(self):
        a = self.made()
        self.assertEqual(sorted(a), ["SHA256SUMS"] + [f"backotter-backup-0.2.0-linux-{x}.tar" for x in ("amd64", "arm64")])
        # Beside them later, and all in one run: the same files, and every line.
        b = self.made("--kinds", "deb")
        self.assertEqual({n: b[n] for n in a if n != "SHA256SUMS"}, {n: a[n] for n in a if n != "SHA256SUMS"})
        self.assertEqual(sorted(b), sorted(list(a) + self.NAMES))
        shutil.rmtree(self.out)
        self.assertEqual(self.made("--kinds", "deb,tar,deb"), b)

    def test_a_name_keeps_its_bytes(self):
        a = self.made("--kinds", "deb")
        self.again(tag="new")
        self.refuses("is there with other bytes", "--kinds", "deb")
        b = self.made("--kinds", "deb", "--replace", "amd64")
        self.assertEqual([a[n] == b[n] for n in self.NAMES], [False, True])

    def test_a_package_with_no_line_refuses(self):
        a = self.made("--kinds", "deb")
        arm = os.path.join(self.out, self.NAMES[1])
        wr(arm, "changed")
        for args in (("--kinds", "deb"), ("amd64",)):
            r = self.make(*args)
            self.assertEqual((r.returncode, "damaged or replaced" in r.stderr), (2, True), r.stderr)
        self.assertEqual(self.made("--kinds", "deb", "--replace", "arm64"), a)
        # (Its own bytes made again, a run cut short before its line: the line comes.)
        wr(os.path.join(self.out, "SHA256SUMS"), "".join(x for x in a["SHA256SUMS"].decode().splitlines(True) if "arm64" not in x))
        self.assertEqual(self.made("--kinds", "deb"), a)
        for n in ("backotter_0.1.9_amd64.deb", "backotter-0.1.9-1.x86_64.rpm", "backotter-staging_0.2.0_amd64.deb"):
            with self.subTest(n=n):
                wr(os.path.join(self.out, n), "x")
                r = self.make("amd64")
                self.assertEqual((r.returncode, f"{n} has no line in" in r.stderr), (2, True), r.stderr)
                os.remove(os.path.join(self.out, n))
        self.assertEqual(self.there(), a)

    def test_a_staging_set(self):
        stage = os.path.join(self.t, "stage")
        self.assertEqual(self.refresh(BACKUP_BIN=stage).returncode, 0)
        a = self.made("--kinds", "deb", "--set", stage, "amd64")
        self.assertEqual(sorted(a), ["SHA256SUMS", "backotter-staging_0.2.0_amd64.deb"])
        self.assertEqual(out("dpkg-deb", "-f", os.path.join(self.out, "backotter-staging_0.2.0_amd64.deb"), "Package"), b"backotter\n")
        r = subprocess.run([BASH, os.path.join(STICK, "backup-tarball.sh"), "--kinds", "deb", "--set", stage],
                           env=self.env(), capture_output=True, text=True)
        self.assertEqual((r.returncode, "say --out DIR" in r.stderr), (2, True), r.stderr)

    def test_versions_a_package_cant_have(self):
        for before in (False, True):
            for v in ("0.2.0-rc1", "0.2.0+x"):
                with self.subTest(v=v, before=before):
                    self.again(v)
                    self.refuses(f"VERSION is '{v}': a package needs X.Y.Z, digits only", "--kinds", "tar,deb")
            # (Again with something in OUT.  A tarball takes such a version.)
            self.made()

    def test_too_old_a_bko_backup(self):
        self.bytes = lambda p, tag="": program("bko-backup", p, "/usr/local/lib/backotter/bko-backup")
        self.again()
        self.refuses(f"/linux-amd64/bko-backup doesn't know {DIR}: too old for a package", "--kinds", "deb")
        self.made()

    def test_another_licence_text(self):
        for p, data in (("other", rd(GPL3, "rb") + b"\n"), ("none", None)):
            with self.subTest(p=p):
                f = os.path.join(self.t, p)
                if data:
                    wr(f, data)
                self.refuses("isn't the GPL's text", "--kinds", "deb", PACKAGE_GPL3=f)
                self.assertFalse(os.path.exists(self.out))

    def test_no_key(self):
        secret = os.path.join(self.t, "secret.asc")
        wr(secret, KEY.replace("PUBLIC", "PRIVATE"))
        both = os.path.join(self.t, "both.asc")
        wr(both, KEY + KEY.replace("PUBLIC", "PRIVATE"))
        for p in (self.t + "/none", secret, both):
            with self.subTest(p=p):
                self.refuses(f"{p} isn't there, or isn't a public key: --kinds deb needs it (docs/release-keys.md)",
                             "--kinds", "tar,deb", PACKAGE_KEY=p)
                self.assertFalse(os.path.exists(self.out))
        self.made(PACKAGE_KEY=self.t + "/none")     # (a tarball needs none)

    def test_kinds(self):
        for k in ("snap", "deb,snap", "", ",deb", "deb,", "deb rpm"):
            with self.subTest(k=k):
                self.refuses("--kinds LIST: of tar, deb and rpm", "--kinds", k)

    def test_no_rpmbuild(self):
        links = os.path.join(self.t, "path")
        os.mkdir(links)
        for d in ("/usr/bin", "/bin"):
            for n in os.listdir(d):
                if n != "rpmbuild" and not os.path.lexists(os.path.join(links, n)):
                    os.symlink(os.path.join(d, n), os.path.join(links, n))
        self.refuses("no rpmbuild here (Debian: apt-get -y install rpm), which --kinds rpm needs", "--kinds", "deb,rpm",
                     PATH=self.bin + os.pathsep + links)
        self.assertFalse(os.path.exists(self.out))

    def test_a_package_that_reads_back_wrong_isnt_made(self):
        # A dpkg-deb that puts one more file in: the file isn't in the list.
        wr(os.path.join(self.bin, "dpkg-deb"), '#!/bin/sh\nfor a; do [ "$a" != --build ] || b=1; [ -z "$b" ] || [ ! -d "$a" ] || '
           f'touch "$a/usr/sbin/extra"; done\nexec {shutil.which("dpkg-deb")} "$@"\n', 0o755)
        r = self.make("--kinds", "deb")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("> -rw-r--r-- root/root /usr/sbin/extra", r.stderr)
        self.assertIn(self.NAMES[0] + " not made", r.stderr)
        self.assertEqual(os.listdir(self.out), [])


class Spec(unittest.TestCase):
    """The .rpm's spec, without rpmbuild."""

    def test_the_spec(self):
        t = subprocess.run([BASH, "-c", '. "$1" && package_spec 0.2.0', "sh", os.path.join(STICK, "backup-package.sh")],
                           check=True, capture_output=True, text=True).stdout
        for line in ("Name: backotter", "Version: 0.2.0", "Release: 1", "AutoReqProv: no", f"%dir {DIR}", f"{DIR}/*",
                     "/usr/sbin/bko-backup", "/usr/bin/backotter-get", "%dir /usr/share/licenses/backotter", "%dir /usr/share/backotter", KEY_FILE,
                     "cp -a %{tree}/. %{buildroot}/"):
            self.assertIn("\n" + line + "\n", t)
        # (The libraries' licences are the fourth line of the committed list.)
        libs = rd(os.path.join(STICK, "licences-rustic.txt")).splitlines()[3]
        self.assertTrue(libs.startswith("licences: MIT Apache-2.0 "), libs)
        self.assertIn(f"\nLicense: {LICENCE}{libs[10:].replace(' ', ' AND ')}\n", t)
        self.assertIn(f"\n%post\n{rd(INSTALL)}%preun\n{rd(REMOVE)}%files\n", t)
        # Nothing in the two scripts or the text is a macro of rpm's.
        self.assertNotIn("%", rd(INSTALL) + rd(REMOVE) + t.split("%description\n")[1].split("%install\n")[0])


@unittest.skipUnless(RPM, "no rpmbuild (or no GPL-3 text) here: the .rpm is NOT tested")
class Rpm(PackageCase):
    NAMES = ["backotter-0.2.0-1.aarch64.rpm", "backotter-0.2.0-1.x86_64.rpm"]

    def make(self, *args, **over):
        r = super().make(*args, **over)
        if r.returncode == 0:
            self.assertNotIn("error:", r.stderr)    # (rpm's, when it can't read the host's database)
        return r

    def q(self, name, fmt):
        return out("rpm", "-qp", "--qf", fmt, os.path.join(self.out, name)).decode()

    def test_what_it_holds(self):
        self.assertEqual(sorted(self.made("--kinds", "rpm")), ["SHA256SUMS"] + self.NAMES)
        lic = "/usr/share/licenses/backotter"
        want = dict(BOTH, **{lic: (0o755, ""), lic + "/LICENSE": (0o644, "")})
        for arch, plat, m in ARCHES:
            name = f"backotter-0.2.0-1.{m}.rpm"
            with self.subTest(arch=arch):
                rows = [x.split("|") for x in self.q(name, "[%{FILENAMES}|%{FILEMODES:octal}|%{FILELINKTOS}|%{FILEUSERNAME}|"
                                                           "%{FILEGROUPNAME}|%{FILEMTIMES}\n]").splitlines()]
                self.assertEqual({r[0]: (int(r[1], 8) & 0o7777, r[2]) for r in rows}, want)
                self.assertEqual({tuple(r[3:]) for r in rows}, {("root", "root", str(WHEN))})
                self.assertEqual(self.q(name, "%{NAME}|%{VERSION}|%{RELEASE}|%{ARCH}|%{OS}|%{EPOCH}|%{LICENSE}|%{BUILDHOST}|%{BUILDTIME}"),
                                 f"backotter|0.2.0|1|{m}|linux|(none)|{LICENCE}MIT AND ISC|backotter|{WHEN}")
                needs = out("rpm", "-qp", "--requires", os.path.join(self.out, name)).decode().splitlines()
                self.assertEqual([x for x in needs if x != "/bin/sh" and not x.startswith("rpmlib(")], [])
                self.assertEqual([self.q(name, "%{" + s + "}") for s in ("POSTIN", "PREUN", "PREIN", "POSTUN", "PRETRANS", "POSTTRANS")],
                                 [rd(INSTALL).rstrip("\n"), rd(REMOVE).rstrip("\n")] + ["(none)"] * 4)
                self.assertEqual(self.q(name, "[%{TRIGGERNAME}]%{CONFIGFILES}").replace("(none)", ""), "")
                d = os.path.join(self.t, m)
                os.mkdir(d)
                subprocess.run(["sh", "-c", 'rpm2cpio "$1" | cpio -id --quiet', "sh", os.path.join(self.out, name)], check=True, cwd=d)
                self.assertEqual({n: rd(f"{d}{DIR}/{n}", "rb") for n in ("backotter-get", *THREE)}, self.files(plat))
                self.assertEqual(rd(f"{d}{DIR}/SHA256SUMS"), self.sums(plat))
                self.licence(rd(f"{d}{lic}/LICENSE", "rb"))
                self.assertEqual(rd(d + KEY_FILE), KEY)

    def test_the_same_set_gives_the_same_bytes(self):
        a = self.made("--kinds", "rpm")
        shutil.rmtree(self.out)
        self.assertEqual(self.made("--kinds", "rpm"), a)

    def test_a_failed_build_leaves_nothing(self):
        """rpmbuild keeps its script then: in this run's scratch folder, which goes."""
        def left():
            return {n for n in os.listdir("/var/tmp") if n.startswith("rpm-tmp.")}
        was = left()
        wr(os.path.join(self.bin, "cp"), f'#!/bin/sh\ncase "$*" in *BUILDROOT*) exit 1 ;; esac\nexec {shutil.which("cp")} "$@"\n', 0o755)
        r = self.make("--kinds", "rpm", "amd64")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("(%install)", r.stderr)
        self.assertEqual((os.listdir(self.out), left() - was), ([], set()))

    def test_a_staging_set_and_a_name_that_keeps_its_bytes(self):
        stage = os.path.join(self.t, "stage")
        self.assertEqual(self.refresh(BACKUP_BIN=stage).returncode, 0)
        self.assertEqual(sorted(self.made("--kinds", "rpm", "--set", stage, "amd64")),
                         ["SHA256SUMS", "backotter-staging-0.2.0-1.x86_64.rpm"])
        self.made("--kinds", "rpm")
        self.again(tag="new")
        self.refuses("is there with other bytes", "--kinds", "rpm")
        self.made("--kinds", "rpm", "--replace")


if __name__ == "__main__":
    unittest.main()
