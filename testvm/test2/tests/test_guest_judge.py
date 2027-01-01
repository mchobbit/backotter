"""K3's tests: the judge (no host, no VM).  Each rule family has a positive and a negative
case; #18, #19 and #20 are replays of what those defects looked like.  Mount lists come from the
corpus (holt/tests/corpus/*/src.json), the rest from tests/fixtures/guest/ and hand-made hook output in
the scripts' format."""

import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from t2lib import guest_judge as J  # noqa: E402

REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
CORPUS = os.path.join(REPO, "holt", "tests", "corpus")
FX = os.path.join(HERE, "fixtures", "guest")
POLICY = {"free_note_pct": 80, "free_fail_pct": 90, "boot_free_min_mib": 200}


def fx(name):
    with open(os.path.join(FX, name), encoding="utf-8") as f:
        return f.read()


def sec(*parts):
    """Hook output from ("file PATH", "lines") and ("cmd NAME", "lines") pairs, with === end."""
    out = []
    for head, body in parts:
        out.append(f"=== {head}")
        out.append(body)
    out.append(J.END)
    return J.parse_sections("\n".join(out) + "\n")


def checks(**rules):
    return {"pm": "apt", "fw": "bios", "established": True, "rules": dict({"source": "S-apt", "loader": "L-grub", "kernel": "K-deb", "boot": "B-lin", "mounts": "M-lin"}, **rules)}


def src(rule, s):
    return J.judge_image(s, checks(source=rule), POLICY, updates=1)["image:sources"]


def ld(rule, s):
    return J.judge_image(s, checks(loader=rule), POLICY, updates=1)["image:loader"]


class Sections(unittest.TestCase):
    def test_parse(self):
        s = J.parse_sections("=== file /etc/x\na\nb\n=== cmd y\nc\n=== end\n")
        self.assertEqual(s.file("/etc/x"), ["a", "b"])
        self.assertEqual(s.cmd("y"), ["c"])
        self.assertTrue(s.ended)

    def test_empty_and_cut_off_hooks(self):
        self.assertEqual(J.check_hook("", ("x",)), (False, "empty output"))
        ok, why = J.check_hook("=== cmd x\na\n", ("x",))
        self.assertFalse(ok)
        self.assertIn("cut off", why)
        ok, why = J.check_hook("=== cmd x\na\n=== end\n", ("y",))
        self.assertFalse(ok)
        self.assertIn("no section y", why)
        self.assertEqual(J.check_hook("=== cmd x\na\n=== end\n", ("x",)), (True, None))

    def test_output_after_the_end_is_cut_off(self):
        self.assertFalse(J.parse_sections("=== end\n=== cmd x\n").ended)


class Sources(unittest.TestCase):
    """#19: a guest's package sources, rule by rule."""

    def test_apt_19_devuan_without_security_is_a_fail(self):
        s = sec(("file /etc/apt/sources.list", "deb http://deb.devuan.org/merged excalibur main"))
        n = src("S-apt", s)
        self.assertEqual(n.v, "FAIL")
        self.assertEqual(n.lines, ["no -security suite in apt's sources"])

    def test_apt_with_security(self):
        s = sec(("file /etc/apt/sources.list.d/d.list", "deb http://x/merged excalibur main\ndeb http://x/merged excalibur-security main"))
        self.assertEqual(src("S-apt", s).v, "PASS")

    def test_apt_deb822_and_disabled_stanzas(self):
        body = "Types: deb\nURIs: http://deb.debian.org/debian\nSuites: bookworm bookworm-updates\n\nEnabled: no\nTypes: deb\nURIs: http://security\nSuites: bookworm-security\n"
        self.assertEqual(src("S-apt", sec(("file /etc/apt/sources.list.d/d.sources", body))).v, "FAIL")
        body2 = "Types: deb\nURIs: http://deb.debian.org/debian\nSuites: bookworm\n\nTypes: deb\nURIs: http://security\nSuites: bookworm-security\n"
        self.assertEqual(src("S-apt", sec(("file /etc/apt/sources.list.d/d.sources", body2))).v, "PASS")

    def test_apt_snapshot_and_dvd(self):
        body = "Types: deb\nURIs: https://snapshot.ubuntu.com/ubuntu/20260101T000000Z/\nSuites: noble noble-security\n"
        self.assertIn("snapshot.ubuntu.com", src("S-apt", sec(("file /etc/apt/sources.list.d/ubuntu.sources", body))).lines[0])
        self.assertIn("install DVD", src("S-apt", sec(("file /etc/apt/sources.list", "deb cdrom:[x]/ bookworm main"))).lines[0])

    def test_updates_zero_is_skip(self):
        s = sec(("file /etc/apt/sources.list", "deb cdrom:[x]/ bookworm main"))
        for u in (0, None):
            n = J.judge_image(s, checks(), POLICY, updates=u)["image:sources"]
            self.assertEqual(n.v, "SKIP")
            self.assertEqual(n.why, J.U0)

    def test_dnf(self):
        ok = sec(("file /etc/yum.repos.d/fedora-updates.repo", "[updates]\nenabled=1\n[updates-debuginfo]\nenabled=0"))
        bad = sec(("file /etc/yum.repos.d/fedora-updates.repo", "[updates]\nenabled=0"))
        self.assertEqual(src("S-dnf", ok).v, "PASS")
        self.assertEqual(src("S-dnf", bad).v, "FAIL")
        vault = sec(("file /etc/yum.repos.d/rocky.repo", "[baseos]\nenabled=1\nbaseurl=https://dl.rockylinux.org/vault/rocky/10.0/BaseOS"))
        live = sec(("file /etc/yum.repos.d/rocky.repo", "[baseos]\nenabled=1\nmirrorlist=https://mirrors.rockylinux.org/x"))
        self.assertEqual(src("S-dnf", vault).v, "FAIL")
        self.assertEqual(src("S-dnf", live).v, "PASS")

    def test_pacman(self):
        ok = sec(("file /etc/pacman.d/mirrorlist", "Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch"))
        arch = sec(("file /etc/pacman.d/mirrorlist", "Server = https://archive.archlinux.org/repos/2026/10/01/$repo/os/$arch"))
        self.assertEqual(src("S-pac", ok).v, "PASS")
        self.assertEqual(src("S-pac", arch).v, "FAIL")
        self.assertEqual(src("S-pac", sec(("file /etc/pacman.d/mirrorlist", "#Server = x"))).v, "FAIL")

    def test_pacman_artix_endeavour_cachy(self):
        art = sec(("file /etc/os-release", 'ID=artix'), ("file /etc/pacman.d/mirrorlist", "Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch"))
        self.assertIn("no Artix mirror", src("S-pac", art).lines[0])
        eos = sec(("file /etc/os-release", 'ID=endeavouros'), ("file /etc/pacman.d/mirrorlist", "Server = https://x"))
        self.assertIn("endeavouros-mirrorlist", src("S-pac", eos).lines[0])
        eos2 = sec(("file /etc/os-release", 'ID=endeavouros'), ("file /etc/pacman.d/mirrorlist", "Server = https://x"),
                   ("file /etc/pacman.d/endeavouros-mirrorlist", "Server = https://y"))
        self.assertEqual(src("S-pac", eos2).v, "PASS")
        c = sec(("file /etc/os-release", 'ID=cachyos'), ("file /etc/pacman.d/mirrorlist", "Server = https://x"))
        self.assertIn("cachyos-mirrorlist", src("S-pac", c).lines[0])
        # Garuda (garuda.md GA3): chaotic-aur's mirrorlist, on by default, needs a Server too
        ga = sec(("file /etc/os-release", 'ID=garuda'), ("file /etc/pacman.d/mirrorlist", "Server = https://x"),
                 ("file /etc/pacman.d/chaotic-mirrorlist", "#Server = https://y"))
        self.assertEqual(src("S-pac", ga).lines, ["no Server in /etc/pacman.d/chaotic-mirrorlist"])
        ga2 = sec(("file /etc/os-release", 'ID=garuda'), ("file /etc/pacman.d/mirrorlist", "Server = https://x"),
                  ("file /etc/pacman.d/chaotic-mirrorlist", "Server = https://y"))
        self.assertEqual(src("S-pac", ga2).v, "PASS")

    def test_zypper(self):
        ok = sec(("file /etc/zypp/repos.d/o.repo", "[o]\nenabled=1\nbaseurl=http://download.opensuse.org/tumbleweed/repo/oss/"))
        hist = sec(("file /etc/zypp/repos.d/o.repo", "[o]\nenabled=1\nbaseurl=http://download.opensuse.org/history/20261030/tumbleweed/repo/oss/"))
        dvd = sec(("file /etc/zypp/repos.d/o.repo", "[o]\nenabled=1\nbaseurl=dvd:/?devices=/dev/sr0"))
        self.assertEqual(src("S-zyp", ok).v, "PASS")
        self.assertEqual(src("S-zyp", hist).v, "FAIL")
        self.assertEqual(src("S-zyp", dvd).v, "FAIL")

    def test_moss(self):
        self.assertEqual(src("S-moss", sec(("file /etc/moss/repo.d/a.kdl", 'version "stream/unstable"'))).v, "PASS")
        self.assertEqual(src("S-moss", sec(("file /etc/moss/repo.d/a.kdl", '  version "tag/2026-11-02-unstable-stream"'))).v, "FAIL")

    def test_apk(self):
        osr = ("file /etc/os-release", "ID=alpine\nVERSION_ID=3.24.1")
        self.assertEqual(src("S-apk", sec(osr, ("file /etc/apk/repositories", "https://dl-cdn.alpinelinux.org/alpine/v3.24/main"))).v, "PASS")
        self.assertEqual(src("S-apk", sec(osr, ("file /etc/apk/repositories", "https://dl-cdn.alpinelinux.org/alpine/v3.22/main"))).v, "FAIL")
        self.assertEqual(src("S-apk", sec(("file /etc/apk/repositories", "#nothing"))).v, "FAIL")

    def test_xbps(self):
        self.assertEqual(src("S-xbps", sec(("file /usr/share/xbps.d/00-repository-main.conf", "repository=https://repo-default.voidlinux.org/current/musl"))).v, "PASS")
        self.assertEqual(src("S-xbps", sec(("file /usr/share/xbps.d/x.conf", "# nothing"))).v, "FAIL")

    def test_portage(self):
        """gentoo.sh's guests: the binhost, make.conf's getbinpkg, the gentoo repository's sync-uri."""
        bins = ("file /etc/portage/binrepos.conf/gentoo.conf",
                "[gentoo]\npriority = 1\nsync-uri = https://distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64")
        make = ("file /etc/portage/make.conf", 'COMMON_FLAGS="-O2 -pipe"\nFEATURES="${FEATURES} getbinpkg binpkg-request-signature"')
        repo = ("file /usr/share/portage/config/repos.conf",
                "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = /var/db/repos/gentoo\nsync-uri = rsync://rsync.gentoo.org/gentoo-portage")
        self.assertEqual(src("S-portage", sec(bins, make, repo)).v, "PASS")
        self.assertEqual(src("S-portage", sec(make, repo)).lines, ["no binary package host in /etc/portage/binrepos.conf"])
        nobin = ("file /etc/portage/make.conf", 'FEATURES="${FEATURES} -getbinpkg binpkg-request-signature"')
        self.assertEqual(src("S-portage", sec(bins, nobin, repo)).lines, ["make.conf's FEATURES has no getbinpkg"])
        self.assertEqual(src("S-portage", sec(bins, make)).lines, ["no sync-uri for the gentoo repository"])
        # /etc/portage/repos.conf over the default: a gentoo section there without a sync-uri
        # leaves the default's.
        self.assertEqual(src("S-portage", sec(bins, make, repo, ("file /etc/portage/repos.conf/gentoo.conf", "[gentoo]\nauto-sync = no"))).v, "PASS")

    def test_nix(self):
        self.assertEqual(src("S-nix", sec(("file /etc/nixos/configuration.nix", 'nix.nixPath = [ "nixpkgs=https://channels.nixos.org/nixos-26.05/nixexprs.tar.xz" ];'))).v, "PASS")
        self.assertEqual(src("S-nix", sec(("file /etc/nixos/configuration.nix", 'nix.nixPath = [ "nixpkgs=https://releases.nixos.org/x" ];'))).v, "FAIL")

    def test_freebsd(self):
        repo = 'FreeBSD-ports: {\n  url: "pkg+https://pkg.FreeBSD.org/${ABI}/quarterly",\n  enabled: yes\n}\n'
        ok = sec(("file /etc/pkg/FreeBSD.conf", repo), ("cmd pkgbase", "no"))
        self.assertEqual(src("S-fbsd", ok).v, "PASS")
        off = sec(("file /etc/pkg/FreeBSD.conf", repo), ("file /usr/local/etc/pkg/repos/FreeBSD.conf", "FreeBSD-ports: { enabled: no }"), ("cmd pkgbase", "no"))
        self.assertEqual(src("S-fbsd", off).v, "FAIL")
        pb = sec(("file /etc/pkg/FreeBSD.conf", repo), ("cmd pkgbase", "yes"))
        self.assertIn("base repository", src("S-fbsd", pb).lines[0])
        pb2 = sec(("file /etc/pkg/FreeBSD.conf", repo + 'FreeBSD-base: {\n url: "x",\n enabled: yes\n}\n'), ("cmd pkgbase", "yes"))
        self.assertEqual(src("S-fbsd", pb2).v, "PASS")

    def test_ghostbsd(self):
        ok = sec(("file /etc/pkg/GhostBSD.conf", 'GhostBSD_base: {\n url: "https://pkg.ghostbsd.org/x",\n enabled: yes\n}\n'))
        self.assertEqual(src("S-gbsd", ok).v, "PASS")
        self.assertEqual(src("S-gbsd", sec(("file /etc/pkg/FreeBSD.conf", 'FreeBSD: {\n url: "x",\n enabled: yes\n}\n'))).v, "FAIL")

    def test_the_other_bsds_ips_haiku(self):
        self.assertEqual(src("S-hbsd", sec(("file /etc/hbsd-update.conf", "dnsrec=x.y"))).v, "PASS")
        self.assertEqual(src("S-hbsd", sec(("file /etc/hbsd-update.conf", "# none"))).v, "FAIL")
        nb = sec(("file /usr/pkg/etc/pkgin/repositories.conf", "https://cdn.netbsd.org/x"), ("file /usr/pkg/etc/sysupgrade.conf", 'RELEASEDIR="x"'))
        self.assertEqual(src("S-nbsd", nb).v, "PASS")
        self.assertEqual(len(src("S-nbsd", sec(("file /usr/pkg/etc/pkgin/repositories.conf", "# none"))).lines), 2)
        self.assertEqual(src("S-obsd", sec(("file /etc/installurl", "https://cdn.openbsd.org/pub/OpenBSD"))).v, "PASS")
        self.assertEqual(src("S-obsd", sec(("file /etc/installurl", ""))).v, "FAIL")
        dr = 'Avalon: {\n url: "https://x",\n enabled: yes\n}\n'
        self.assertEqual(src("S-dfly", sec(("file /usr/local/etc/pkg/repos/df-latest.conf", dr))).v, "PASS")
        self.assertEqual(src("S-dfly", sec(("cmd x", ""))).v, "FAIL")
        # dragonfly6's own df-latest.conf (T3.8): bare urls, one block enabled
        bare = ('Avalon: {\n\turl\t\t: https://mirror-master.dragonflybsd.org/dports/${ABI}/LATEST,\n'
                '\tmirror_type\t: NONE,\n\tpriority\t: 0,\n\tenabled\t\t: yes\n}\n'
                'MUUG: {\n\turl\t\t: https://muug.ca/mirror/dragonflybsd/dports/${ABI}/LATEST,\n\tenabled\t\t: no\n}\n')
        self.assertEqual(src("S-dfly", sec(("file /usr/local/etc/pkg/repos/df-latest.conf", bare))).v, "PASS")
        self.assertEqual(J._enabled_repos(J._pkg_repos(sec(("file /usr/local/etc/pkg/repos/df-latest.conf", bare)))),
                         {"Avalon": {"url": "https://mirror-master.dragonflybsd.org/dports/X/LATEST", "enabled": True}})
        self.assertEqual(src("S-dfly", sec(("file /usr/local/etc/pkg/repos/df-latest.conf", bare.replace("yes", "no")))).v, "FAIL")
        self.assertEqual(src("S-ips", sec(("cmd pkg-publisher", "omnios origin online F https://pkg.omnios.org/r151058/core/"))).v, "PASS")
        self.assertEqual(src("S-ips", sec(("cmd pkg-publisher", ""))).v, "FAIL")
        self.assertEqual(src("S-haiku", sec(("cmd pkgman-repos", "HaikuPorts"))).v, "PASS")
        self.assertEqual(src("S-haiku", sec(("cmd pkgman-repos", ""))).v, "FAIL")

    # mageia10's urpmi.cfg after its first boot, and the DVD install's before it (first-boot.txt)
    MGA = ("{\n}\n\nCore\\ Release  {\n  key-ids: 80420f66\n  mirrorlist: $MIRRORLIST\n  with-dir: media/core/release\n}\n\n"
           "Core\\ Release\\ Debug  {\n  ignore\n  mirrorlist: $MIRRORLIST\n  with-dir: media/debug/core/release\n}\n\n"
           "Core\\ Updates  {\n  key-ids: 80420f66\n  mirrorlist: $MIRRORLIST\n  update\n  with-dir: media/core/updates\n}\n")
    MGA_DVD = ("{\n}\n\nCore\\ Release\\ (Installer) cdrom://x86_64/media/core {\n  key-ids: 80420f66\n}\n\n"
               "Nonfree\\ Release\\ (Installer) cdrom://x86_64/media/nonfree {\n  ignore\n  key-ids: 80420f66\n}\n")

    def test_mga_media(self):
        def lines(cfg, *more):
            return src("S-mga", sec(("file /etc/urpmi/urpmi.cfg", cfg), *more)).lines or []
        no_r, no_u = (J.MGA_NO_MEDIUM % n for n in J.MGA_MEDIA)
        self.assertEqual(src("S-mga", sec(("file /etc/urpmi/urpmi.cfg", self.MGA))).v, "PASS")
        self.assertEqual(src("S-mga", sec(("cmd x", ""))).lines, [J.MGA_NO_CFG])
        self.assertEqual(lines(self.MGA_DVD), [no_r, no_u, J.MGA_LOCAL_MEDIUM])
        self.assertEqual(lines(self.MGA + self.MGA_DVD), [J.MGA_LOCAL_MEDIUM])
        ignored = self.MGA_DVD.replace("  key-ids: 80420f66\n", "  ignore\n")
        self.assertEqual(lines(self.MGA + ignored), [])
        self.assertEqual(lines(self.MGA.replace("  update\n", "  ignore\n")), [no_u])
        self.assertEqual(lines(self.MGA.replace("Core\\ Release  {", "Core\\ Release cdrom://x86_64/media/core {")), [no_r, J.MGA_LOCAL_MEDIUM])
        for local in ("/mnt/dvd", "file:///mnt/dvd", "'file:///mnt/dvd'"):
            x = self.MGA.replace("Core\\ Release  {", f"Core\\ Release {local} {{")
            self.assertEqual(lines(x), [no_r, J.MGA_LOCAL_MEDIUM], local)
            self.assertEqual(lines(self.MGA + f"DVD {local} {{\n  ignore\n}}\n"), [], local)
        # option values may be quoted, once
        for q in "'\"":
            self.assertEqual(lines(self.MGA.replace("$MIRRORLIST", f"{q}$MIRRORLIST{q}")), [])
            self.assertEqual(lines(self.MGA.replace("$MIRRORLIST", f"{q}https://x/list{q}")), [])
        self.assertEqual(lines(self.MGA.replace("$MIRRORLIST", "''$MIRRORLIST''")), [no_r, no_u])
        url = self.MGA.replace("Core\\ Release  {\n  key-ids: 80420f66\n  mirrorlist: $MIRRORLIST", "Core\\ Release https://ftp.fau.de/m {\n  x: y")
        self.assertEqual(lines(url), [])

    def test_mga_dnf_repositories(self):
        def lines(repo):
            return src("S-mga", sec(("file /etc/urpmi/urpmi.cfg", self.MGA), ("file /etc/yum.repos.d/mageia.repo", repo))).lines or []
        no_r, no_u = (J.MGA_DNF_NO_REPO % k for k in J.MGA_DNF_REPOS)
        # (section names of the tests' own: the rule goes by the URLs)
        rel, upd = ("[%s]\nbaseurl=https://x/media/core/%s/\n" % (n, k) for n, k in (("a", "release"), ("b", "updates")))
        self.assertEqual(lines(rel + "enabled=1\n" + upd + "enabled=1\n[t]\nenabled=0"), [])
        self.assertEqual(lines(rel + upd), [])
        for off in ("0", "false", "No", "OFF"):
            self.assertEqual(lines(rel + f"enabled={off}\n" + upd), [no_r], off)
        for on in ("1", "True", "yes", "ON"):
            self.assertEqual(lines(rel + f"enabled={on}\n" + upd + f"enabled={on}"), [], on)
        self.assertEqual(lines("[main]\nbaseurl=https://x/media/core/release/ https://x/media/core/updates/"), [no_r, no_u])
        self.assertEqual(lines(rel), [no_u])
        self.assertEqual(lines("[other]\nbaseurl=https://x/media/nonfree/release/\nenabled=1"), [no_r, no_u])
        self.assertEqual(lines(rel + upd.replace("updates", "updates_testing")), [no_u])
        ml = "mirrorlist=https://www.mageia.org/mirrorlist/?release=$releasever&arch=x86_64&section=core&repo=%s\n"
        self.assertEqual(lines("[a]\n" + ml % "release" + "[b]\n" + ml % "updates"), [])
        self.assertEqual(lines("[a]\n" + ml.replace("core", "tainted") % "release" + "[b]\n" + ml % "updates"), [no_r])
        self.assertEqual(lines("[a-debuginfo]\n" + ml % "release" + "[b]\n" + ml % "updates"), [no_r])
        self.assertEqual(lines("[a]\n" + ml.replace("x86_64", "SRPMS") % "release" + "[b]\n" + ml % "updates"), [no_r])
        # a mirror's host name isn't the repository's
        self.assertEqual(lines("[a]\nbaseurl=https://opensource.debug.x/media/core/release/\n" + upd), [])
        self.assertEqual(lines("[a]\nbaseurl=file:///mnt/media/core/release\n" + upd), [no_r, J.MGA_DNF_LOCAL])
        for more in (" file:///mnt/dvd", ",/mnt/dvd", "\n  cdrom://x", "\n\tfile:///mnt/dvd?a=b"):
            self.assertEqual(lines(rel.rstrip("\n") + more + "\n" + upd), [J.MGA_DNF_LOCAL], more)
        self.assertEqual(lines(rel + upd + "[dvd]\nbaseurl=/mnt/dvd\nenabled=0"), [])

    def test_mga_dnf_without_a_repo_file(self):
        def lines(listing):
            return src("S-mga", sec(("file /etc/urpmi/urpmi.cfg", self.MGA), ("cmd mga-dnf", listing))).lines or []
        self.assertEqual(lines(""), [])
        self.assertEqual(lines("repo x.repo"), [])
        for x in ("dnf dnf", "dnf dnf5", "repo x.repo\ndnf dnf\ndnf dnf5"):
            self.assertEqual(lines(x), [J.MGA_DNF_NO_FILE], x)

    def test_mga_collector(self):
        """check-image.sh's S-mga arm on a made root, with and without dnf."""
        path = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "guest", "check-image.sh")
        with open(path, encoding="utf-8") as f:
            t = f.read()
        arm = "if has_rule S-mga; then" + t.split("if has_rule S-mga; then", 1)[1].split("\nfi\n", 1)[0] + "\nfi\n"
        with tempfile.TemporaryDirectory() as d:
            repos, bin_ = os.path.join(d, "etc/yum.repos.d"), os.path.join(d, "bin")
            os.makedirs(repos)
            os.makedirs(bin_)
            for n in ("mageia-x86_64.repo", "other.repo"):
                with open(os.path.join(repos, n), "w", encoding="utf-8") as f:
                    f.write("[x]\nenabled=1\n")
            def run():
                fns = "\n".join(x for x in t.splitlines() if x.startswith(("has_rule()", "qt()", "emit()", "cmd()")))
                p = subprocess.run(["/bin/sh", "-c", fns + f"\nRULES=S-mga\nPATH={bin_}:/usr/bin:/bin\n"
                                    + arm.replace("/etc/", d + "/etc/") + "echo '=== end'\n"],
                                   capture_output=True, text=True, check=True)
                return J.parse_sections(p.stdout)
            s = run()
            self.assertEqual(s.cmd("mga-dnf"), ["repo mageia-x86_64.repo", "repo other.repo"])
            self.assertEqual(list(s.files), [repos + "/mageia-x86_64.repo"])
            dnf5 = os.path.join(bin_, "dnf5")
            with open(dnf5, "w", encoding="utf-8") as f:
                f.write("#!/bin/sh\n")
            os.chmod(dnf5, 0o755)
            self.assertEqual(run().cmd("mga-dnf")[-1], "dnf dnf5")

    def test_no_rule(self):
        n = J.judge_image(sec(("cmd x", "")), checks(source="S-none"), POLICY, updates=1)["image:sources"]
        self.assertEqual((n.v, n.why), ("SKIP", J.NO_RULE))


GRUB = """set default="0"
menuentry 'Debian' {
\tlinux\t/vmlinuz-6.1.0-54-amd64 root=UUID=x ro
}
submenu 'Advanced' {
  menuentry 'x' {
\tlinux\t/vmlinuz-6.1.0-9-amd64 root=UUID=x ro
  }
}
"""


class Loader(unittest.TestCase):
    def test_grub_first_is_newest(self):
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", GRUB))).v, "PASS")

    def test_grub_first_is_old(self):
        bad = GRUB.replace("6.1.0-54", "X").replace("6.1.0-9", "6.1.0-54").replace("X", "6.1.0-9")
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", bad))).v, "FAIL")

    def test_grub_default_points_elsewhere(self):
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", GRUB.replace('"0"', '"1"')))).v, "FAIL")

    def test_grub_saved_entry(self):
        cfg = GRUB.replace('set default="0"', 'set default="${saved_entry}"')
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", cfg), ("file /boot/grub/grubenv", "saved_entry=0"))).v, "PASS")
        env = "saved_entry=Advanced>Debian with Linux 6.1.0-9-amd64"
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", cfg), ("file /boot/grub/grubenv", env))).v, "FAIL")

    def test_grub_health_check_fallback_default(self):
        # MicroOS (t2v-20261117T1639-dc6b): 05_health_check's "set default=1"
        # only applies after a failed boot; the default is 00_header's "0".
        cfg = ('if [ "${next_entry}" ] ; then\n   set default="${next_entry}"\nelse\n   set default="0"\nfi\n'
               "### BEGIN /etc/grub.d/05_health_check ###\n"
               'if [ "${health_checker_flag}" -ge 1 ]; then\n'
               '          menuentry "Previous boot failed; booting snapshot ${snapshot}" { true; }\n'
               "          set default=1\nfi\n"
               "### END /etc/grub.d/05_health_check ###\n"
               "### BEGIN /etc/grub.d/10_linux ###\n" + GRUB.split("\n", 1)[1]
               + "### END /etc/grub.d/10_linux ###\n")
        self.assertEqual(ld("L-grub", sec(("file /boot/grub2/grub.cfg", cfg))).v, "PASS")
        # A "set default=1" anywhere else still counts.
        late = cfg + "### BEGIN /etc/grub.d/40_custom ###\nset default=1\n### END /etc/grub.d/40_custom ###\n"
        self.assertEqual(ld("L-grub", sec(("file /boot/grub2/grub.cfg", late))).v, "FAIL")

    def test_grub_named_kernels_have_no_version(self):
        cfg = 'set default="0"\nmenuentry a {\n linux /vmlinuz-linux root=x\n}\n'
        self.assertEqual(ld("L-grub", sec(("file /boot/grub/grub.cfg", cfg))).v, "PASS")
        self.assertEqual(ld("L-grub", sec(("cmd x", ""))).v, "FAIL")

    def test_bls(self):
        ent = "abc-6.17.1-200.fc44.x86_64.conf\nabc-7.0.4-200.fc44.x86_64.conf\nabc-0-rescue-1.conf"
        ok = sec(("cmd bls-entries", ent), ("file /boot/grub2/grubenv", "saved_entry=abc-7.0.4-200.fc44.x86_64"))
        bad = sec(("cmd bls-entries", ent), ("file /boot/grub2/grubenv", "saved_entry=abc-6.17.1-200.fc44.x86_64"))
        self.assertEqual(ld("L-bls", ok).v, "PASS")
        self.assertEqual(ld("L-bls", bad).v, "FAIL")
        self.assertEqual(ld("L-bls", sec(("cmd bls-entries", ""))).v, "FAIL")

    def test_sd_18_pop_without_default(self):
        s = sec(("cmd sd-entries", "Pop_OS-current.conf\nPop_OS-oldkern.conf"), ("file /boot/efi/loader/loader.conf", "timeout 3"))
        n = ld("L-sd", s)
        self.assertEqual(n.v, "FAIL")
        self.assertIn("old entry", n.lines[0])

    def test_sd_with_default(self):
        s = sec(("cmd sd-entries", "Pop_OS-current.conf\nPop_OS-oldkern.conf"), ("file /boot/efi/loader/loader.conf", "default Pop_OS-current"))
        self.assertEqual(ld("L-sd", s).v, "PASS")

    def test_sd_glob_and_one_entry(self):
        s = sec(("cmd sd-entries", "aerynos-6.17.conf"), ("file /efi/loader/loader.conf", 'default "aerynos*"'))
        self.assertEqual(ld("L-sd", s).v, "PASS")
        # endeavouros: no default at all; one entry is harmless
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", "x.conf"), ("file /efi/loader/loader.conf", "timeout 3"))).v, "PASS")
        s = sec(("cmd sd-entries", "aerynos-6.17.conf"), ("file /efi/loader/loader.conf", "default nothing*"))
        self.assertEqual(ld("L-sd", s).v, "FAIL")

    def test_sd_without_default_boots_its_first_by_id(self):
        """EndeavourOS (t2v-20261117T1501-13fa): systemd-boot sorts ids newest first by the UAPI
        version order, in which "K-fallback.conf" is older than "K.conf"; the fallback isn't chosen."""
        eos = "e4705-7.1.8-arch1-3-fallback.conf\ne4705-7.1.8-arch1-3.conf"
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", eos), ("file /efi/loader/loader.conf", "timeout 5"))).v, "PASS")
        # the newest kernel's fallback over an older kernel's entry: still the old-entry finding
        two = "e4705-7.1.8-arch1-3.conf\ne4705-7.1.9-arch1-1-fallback.conf"
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", two), ("file /efi/loader/loader.conf", "timeout 5"))).v, "FAIL")
        # a boot counter isn't part of the id, and an entry with no tries left sorts last
        spent = "e4705-7.1.9-arch1-1-fallback+0-3.conf\ne4705-7.1.8-arch1-3.conf"
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", spent), ("file /efi/loader/loader.conf", "timeout 5"))).v, "PASS")

    def test_uapi_vercmp(self):
        for a, b in (("M-7.1.8-arch1-3-fallback.conf", "M-7.1.8-arch1-3.conf"), ("6.9", "6.10"), ("1.0~rc1", "1.0"),
                     ("1.0", "1.0.1"), ("1.0", "1.0^p1"), ("1.0^p1", "1.0.1"), ("a-1", "a.1"), ("abc", "abd"), ("1", "1a"),
                     ("a", "1")):
            self.assertEqual((J.uapi_vercmp(a, b), J.uapi_vercmp(b, a)), (-1, 1), (a, b))
        self.assertEqual(J.uapi_vercmp("x-1.conf", "x-1.conf"), 0)

    def test_limine(self):
        ok = "default_entry: 1\n/Omarchy\n  protocol: linux\n"
        self.assertEqual(ld("L-limine", sec(("file /boot/limine.conf", ok))).v, "PASS")
        self.assertEqual(ld("L-limine", sec(("file /boot/limine.conf", "default_entry: 3\n/One\n"))).v, "FAIL")

    PVE_IDS = "DC2E-D3A8\nDC2E-F00D"

    def pve(self, esps, boot=("7.0.14-28-pve",), ids=PVE_IDS):
        """check-image.sh's L-pve sections: ESPS {ID: (kernels, entries, default)} or "missing"."""
        lines = [f"boot {k}" for k in boot]
        for u, e in esps.items():
            if isinstance(e, str):
                lines.append(f"{u} {e}")
                continue
            lines.append(f"{u} mode systemd-boot")
            lines += [f"{u} kernel {k}" for k in e[0]] + [f"{u} entry {n}" for n in e[1]]
            lines += [f"{u} default {e[2]}"] if e[2] else []
        parts = [("cmd pve-esps", "\n".join(lines))]
        if ids is not None:
            parts.insert(0, ("file /etc/kernel/proxmox-boot-uuids", ids))
        return ld("L-pve", sec(*parts))

    def test_pve_esps_in_sync(self):
        """Proxmox VE (proxmox.md): every ESP in proxmox-boot-uuids holds the same kernels and
        entries, the newest /boot kernel among them, and loader.conf's default matches one."""
        k = ["7.0.14-28-pve"]
        e = ["proxmox-7.0.14-28-pve", "memtest86+x64.efi"]
        one = {"DC2E-D3A8": (k, e, "proxmox-*")}
        self.assertEqual(self.pve(one, ids="DC2E-D3A8").v, "PASS")
        two = dict(one, **{"DC2E-F00D": (k, e, "proxmox-*")})
        self.assertEqual(self.pve(two).v, "PASS")
        # an old kernel kept on both, the newest still everywhere
        old = {u: (k + ["7.0.2-6-pve"], e + ["proxmox-7.0.2-6-pve"], "proxmox-*") for u in two}
        self.assertEqual(self.pve(old, boot=("7.0.2-6-pve", "7.0.14-28-pve")).v, "PASS")
        # the second disk's ESP missed a refresh
        stale = dict(one, **{"DC2E-F00D": (["7.0.2-6-pve"], ["proxmox-7.0.2-6-pve", "memtest86+x64.efi"], "proxmox-*")})
        self.assertEqual(self.pve(stale).lines, [J.PVE_KERNELS, J.PVE_ENTRIES, J.PVE_NEWEST, J.PVE_NEWEST_ENTRY])
        # /boot has a kernel no ESP got
        self.assertEqual(self.pve(two, boot=("7.0.14-28-pve", "7.0.15-1-pve")).lines, [J.PVE_NEWEST, J.PVE_NEWEST_ENTRY])
        # one entry lost on one ESP
        self.assertEqual(self.pve(dict(one, **{"DC2E-F00D": (k, e[:1], "proxmox-*")})).lines, [J.PVE_ENTRIES])
        self.assertEqual(self.pve(dict(one, **{"DC2E-F00D": "missing"})).lines, [J.PVE_MISSING])
        self.assertEqual(self.pve(dict(one, **{"DC2E-F00D": "unreadable"})).lines, [J.PVE_UNREADABLE])
        self.assertEqual(self.pve({u: (k, e, "nothing*") for u in two}).lines, [J.PVE_DEFAULT])
        s = sec(("file /etc/kernel/proxmox-boot-uuids", "DC2E-D3A8"),
                ("cmd pve-esps", "boot 7.0.14-28-pve\nDC2E-D3A8 mode systemd-boot\nDC2E-D3A8 kernel 7.0.14-28-pve no-initrd\n"
                                 "DC2E-D3A8 entry proxmox-7.0.14-28-pve"))
        self.assertEqual(ld("L-pve", s).lines, [J.PVE_NO_INITRD])
        self.assertEqual(self.pve(one, ids=None).lines, ["no /etc/kernel/proxmox-boot-uuids"])
        self.assertEqual(self.pve({}, ids="# nothing").lines, [J.PVE_NO_ESP])

    ZBM_SHA = "d4c2af93db661730e74d923c712a699c3d9f05681329c4db4d3ca2bfb6cdf84b"
    ZBM_OK = ("image VMLINUZ-BACKUP.EFI {s}\nimage VMLINUZ.EFI {s}\nroot zroot/ROOT/void\nrunning 7.2.15_1\nhostid 00bab10c\n"
              "bootfs zroot/ROOT/void\nbe zroot/ROOT/void kernel 6.18.63_1\nbe zroot/ROOT/void kernel 7.2.15_1\n"
              "be zroot/ROOT/void-6.18 kernel 6.18.63_1").format(s=ZBM_SHA)

    def zbm(self, body, pins=True):
        c = checks(loader="L-zbm")
        if pins:
            c["zbm_images"] = {"VMLINUZ.EFI": self.ZBM_SHA, "VMLINUZ-BACKUP.EFI": self.ZBM_SHA}
        return J.judge_image(sec(("cmd zbm", body)), c, POLICY, updates=1)["image:loader"]

    def test_zbm(self):
        """ZFSBootMenu (zfsbootmenu.md): the ESP's EFI/ZBM images are the builder's, each boot
        environment's /boot has kernels with their initramfs, BE void (the bootfs) runs its newest
        kernel, and hostid is ZBM's 00bab10c."""
        self.assertEqual(self.zbm(self.ZBM_OK).v, "PASS")
        self.assertEqual(self.zbm(self.ZBM_OK, pins=False).v, "PASS")
        other = "0" * 64
        self.assertEqual(self.zbm(self.ZBM_OK.replace(f"VMLINUZ.EFI {self.ZBM_SHA}", f"VMLINUZ.EFI {other}")).lines,
                         ["EFI/ZBM/VMLINUZ.EFI isn't the builder's image (its SHA-256 changed)"])
        self.assertEqual(self.zbm(self.ZBM_OK.replace(f"VMLINUZ.EFI {self.ZBM_SHA}", f"VMLINUZ.EFI {other}"), pins=False).lines,
                         [J.ZBM_IMAGES_DIFFER])
        self.assertEqual(self.zbm(self.ZBM_OK.replace(f"image VMLINUZ-BACKUP.EFI {self.ZBM_SHA}\n", "")).lines,
                         ["no EFI/ZBM/VMLINUZ-BACKUP.EFI on the ESP"])
        no_esp = "\n".join(x for x in self.ZBM_OK.splitlines() if not x.startswith("image ")) + "\nesp unmounted"
        self.assertEqual(self.zbm(no_esp).lines, [J.ZBM_NO_ESP])
        self.assertEqual(self.zbm(self.ZBM_OK.replace("kernel 6.18.63_1\nbe zroot/ROOT/void kernel 7.2.15_1",
                                                      "kernel 6.18.63_1\nbe zroot/ROOT/void kernel 7.2.15_1 no-initrd")).lines,
                         [J.ZBM_BE_NO_INITRAMFS])
        self.assertEqual(self.zbm(self.ZBM_OK.replace("be zroot/ROOT/void-6.18 kernel 6.18.63_1", "be zroot/ROOT/void-6.18 none")).lines,
                         [J.ZBM_BE_NO_KERNEL])
        self.assertEqual(self.zbm(self.ZBM_OK.replace("be zroot/ROOT/void-6.18 kernel 6.18.63_1", "be zroot/ROOT/void-6.18 unreadable")).lines,
                         [J.ZBM_BE_UNREADABLE])
        # the clone booted (ZBM's menu, or a changed bootfs), or the older series running
        self.assertEqual(self.zbm(self.ZBM_OK.replace("bootfs zroot/ROOT/void\n", "bootfs zroot/ROOT/void-6.18\n")).lines,
                         [J.ZBM_NOT_BOOTFS])
        self.assertEqual(self.zbm(self.ZBM_OK.replace("running 7.2.15_1", "running 6.18.63_1")).lines, [J.ZBM_NOT_NEWEST])
        self.assertEqual(self.zbm(self.ZBM_OK.replace("hostid 00bab10c", "hostid 1e3c938e")).lines, [J.ZBM_HOSTID_WRONG])
        self.assertEqual(self.zbm("root -\nrunning 7.2.15_1\nhostid 00bab10c", pins=False).lines,
                         [J.ZBM_NO_IMAGE, J.ZBM_NO_BE, J.ZBM_NOT_BOOTFS])

    def test_fbsd(self):
        self.assertEqual(ld("L-fbsd", sec(("file /boot/loader.conf", 'zfs_load="YES"'), ("cmd zfs-boot", "root zroot/ROOT/default\nbootfs zroot/ROOT/default"))).v, "PASS")
        self.assertEqual(ld("L-fbsd", sec(("file /boot/loader.conf", 'kernel="kernel.old"'))).v, "FAIL")
        self.assertEqual(ld("L-fbsd", sec(("cmd zfs-boot", "root zroot/ROOT/default\nbootfs zroot/ROOT/old"))).v, "FAIL")

    def test_nbsd(self):
        cfg = "menu=Boot normally:boot\nmenu=Boot old:boot onetbsd\ndefault=1"
        self.assertEqual(ld("L-nbsd", sec(("file /boot.cfg", cfg))).v, "PASS")
        self.assertEqual(ld("L-nbsd", sec(("file /boot.cfg", cfg.replace("default=1", "default=2")))).v, "FAIL")
        self.assertEqual(ld("L-nbsd", sec(("file /boot.cfg", cfg.replace("default=1", "default=9")))).v, "FAIL")
        self.assertEqual(ld("L-nbsd", sec(("cmd x", ""))).v, "PASS")   # no /boot.cfg: the loader's own default

    def test_obsd_dfly(self):
        self.assertEqual(ld("L-obsd", sec(("cmd x", ""))).v, "PASS")
        self.assertEqual(ld("L-obsd", sec(("file /etc/boot.conf", "boot /bsd.sp"))).v, "FAIL")
        self.assertEqual(ld("L-dfly", sec(("file /boot/loader.conf", "x=1"))).v, "PASS")
        self.assertEqual(ld("L-dfly", sec(("file /boot/loader.conf", 'kernel="old"'))).v, "FAIL")

    def test_ill(self):
        good = "a;u;;;1;static;100\nb;u;NR;/;1;static;200"
        bad = "a;u;NR;/;1;static;100\nb;u;;;1;static;200"
        self.assertEqual(ld("L-ill", sec(("cmd beadm", good))).v, "PASS")
        self.assertEqual(ld("L-ill", sec(("cmd beadm", bad))).v, "FAIL")

    def test_none(self):
        self.assertEqual(ld("L-none", sec(("cmd x", ""))).v, "SKIP")


class Free(unittest.TestCase):
    DF = ("Filesystem     1024-blocks      Used Available Capacity Mounted on\n"
          "/dev/vda3         13453016   1448976  11298880      12% /\n"
          "tmpfs              1000000   1000000         0     100% /run/foo\n"
          "/dev/loop3           10000     10000         0     100% /snap/core/1\n"
          "/dev/vda1           964900     89644    808888      10% /boot\n")

    def free(self, df):
        return J.judge_image(sec(("cmd df", df)), checks(), POLICY, 1)["image:free"]

    def test_pseudo_filesystems_dont_count(self):
        self.assertEqual(self.free(self.DF).v, "PASS")

    def test_full_and_note(self):
        n = self.free(self.DF.replace("      12% /", "      91% /", 1))
        self.assertEqual(n.v, "FAIL")
        self.assertIn("/ is at least 90% full", n.lines[0])
        n = self.free(self.DF.replace("      12% /", "      85% /", 1))
        self.assertEqual(n.v, "PASS")
        self.assertIn("85%", n.why)

    def test_boot_room(self):
        n = self.free(self.DF.replace("964900     89644    808888", "964900    800000    100000"))
        self.assertEqual(n.v, "FAIL")
        self.assertIn("/boot has under", n.lines[0])

    def test_haiku_two_line_df(self):
        t = ("\x1b[1mVolume\x1b[0m\n Type        Total      Free      Flags   Used%  Device\n"
             "\x1b[1m/boot             \x1b[0m\n        bfs   16.0 GiB  13.4 GiB QAM-P-W    16% /dev/disk/scsi/2/0/0/0  \n"
             "\x1b[1m/boot/system      \x1b[0m\n  packagefs          0         0 QAM-P--   100%     \n")
        rows = J.parse_df(t.splitlines())
        self.assertEqual(rows[0][:2], ("/boot", 16))
        self.assertEqual(len(rows), 1)

    def test_nothing_parsable(self):
        self.assertEqual(self.free("Filesystem\n").v, "FAIL")

    def test_small_or_read_only_by_design(self):
        """steamos3's 64 MiB efi-A and kdelinux's erofs /usr (t2v-20261227T2020-69ee,
        t2v-20261228T0135-35e2): limits.json classes those lines, and no other of theirs."""
        with open(os.path.join(REPO, "testvm", "test2", "guest", "limits.json"), encoding="utf-8") as f:
            limits = json.load(f)
        head = "=== cmd df\nFilesystem 1024-blocks Used Available Capacity Mounted on\n"
        root = "/dev/vda2 62910428 18379552 42693664 31% /\n"
        for name, row, more in (
                ("steamos3", "/dev/nvme0n1p3 65390 824 64566 2% /efi\n",
                 "/dev/nvme0n1p3 65390 64000 1390 98% /efi\n"),
                ("kdelinux", "/sysroot/system/kde-linux_202611270255.erofs 7736456 7736456 0 100% /usr\n",
                 "/sysroot/system/kde-linux_202611270255.erofs 7736456 7736456 0 100% /usr\n"
                 "/dev/vda1 4188132 4100000 88132 98% /boot\n")):
            for rows, want in ((root + row, "LIMIT"), (root + more, "FAIL")):
                d = J.judge_free(J.parse_sections(head + rows), POLICY)
                self.assertEqual(d.v, "FAIL", (name, rows))
                got = J.apply_limits({"image:free": d.v}, {"image:free": d}, limits[name])
                self.assertEqual(got["image:free"], want, (name, d.lines))


class Kernels(unittest.TestCase):
    # K-slackware also needs check-image.sh's slackware-boot: the loader boots the newest kernel.
    SLACK_OK = "kernel vmlinuz-generic-6.12.58 100 aa\nmap 200"

    def k(self, rule, listing, *more, **kw):
        c = checks(kernel=rule)
        c.update(kw)
        return J.judge_image(sec(("cmd kernels", listing), *more), c, POLICY, 1)["image:kernels"]

    @staticmethod
    def mga(*vers, initrds=True, vmlinuz=None, initrd=None):
        """check-image.sh's K-mga listing, the links at the last of VERS."""
        top = vers[-1]
        return "\n".join([f"/boot/vmlinuz-{v}" + ("" if initrds else " no-initrd") for v in vers]
                         + [f"link vmlinuz {vmlinuz or 'vmlinuz-' + top}", f"link initrd.img {initrd or 'initrd-' + top + '.img'}"])

    def test_mga_initrds_and_links(self):
        """Mageia (mageia.md): each vmlinuz-K's initrd-K.img, and both links at the newest K."""
        old, new = "6.18.9-desktop-1.mga10", "6.18.60-desktop-1.mga10"
        ok = self.k("K-mga", self.mga(old, new))
        self.assertEqual((ok.v, ok.why), ("PASS", "2 kernels"))
        self.assertEqual(self.k("K-mga", self.mga(old, new, vmlinuz="/boot/vmlinuz-" + new)).v, "PASS")
        self.assertEqual(self.k("K-mga", self.mga(old, new, initrds=False)).lines, [J.MGA_NO_INITRD])
        for bad in ("vmlinuz-" + old, "-"):
            self.assertEqual(self.k("K-mga", self.mga(old, new, vmlinuz=bad)).lines, [J.MGA_LINK % "vmlinuz"])
        self.assertEqual(self.k("K-mga", self.mga(old, new, initrd=f"initrd-{old}.img")).lines, [J.MGA_LINK % "initrd.img"])
        self.assertEqual(self.k("K-mga", f"/boot/vmlinuz-{new}").lines, [J.MGA_LINK % "vmlinuz", J.MGA_LINK % "initrd.img"])
        self.assertEqual(self.k("K-mga", "link vmlinuz -\nlink initrd.img -").lines, ["no kernel found"])

    def test_each_rules_limit(self):
        for rule, limit in J.KERNELS_MAX.items():
            end = "-pve" if rule == "K-pve" else ""   # (K-pve's names are a rule of their own)
            if rule == "K-mga":   # (its links are checked too: test_mga_initrds_and_links)
                self.assertEqual(self.k(rule, self.mga(*(f"6.18.{i}" for i in range(limit)))).v, "PASS")
                self.assertEqual(self.k(rule, self.mga(*(f"6.18.{i}" for i in range(limit + 1)))).lines,
                                 ["more kernels than the updater keeps"])
                continue
            if rule == "K-uki":   # (each UKI needs its version: class Uki)
                continue
            more = [("cmd slackware-boot", self.SLACK_OK)] if rule == "K-slackware" else []
            self.assertEqual(self.k(rule, "\n".join(f"k{i}{end}" for i in range(limit)), *more).v, "PASS", rule)
            self.assertEqual(self.k(rule, "\n".join(f"k{i}{end}" for i in range(limit + 1)), *more).v, "FAIL", rule)

    def test_slackware_boots_the_newest_kernel(self):
        """Slackware (slackware.md): LILO's map written after the newest kernel, or ELILO's ESP copy
        identical to it; without slackware-boot the kernel is unverified."""
        two = "/boot/vmlinuz-huge-6.12.58\n/boot/vmlinuz-generic-6.12.58"
        self.assertEqual(self.k("K-slackware", two, ("cmd slackware-boot", self.SLACK_OK)).v, "PASS")
        stale = self.k("K-slackware", two, ("cmd slackware-boot", "kernel vmlinuz-generic-6.12.58 300 aa\nmap 200"))
        self.assertEqual((stale.v, stale.lines), ("FAIL", [J.SLACK_MAP_STALE]))
        esp = self.k("K-slackware", two, ("cmd slackware-boot", "kernel vmlinuz-generic-6.12.58 100 aa\n"
                                                                 "kernel vmlinuz-generic-6.6.1 50 bb\nesp-image vmlinuz bb"))
        self.assertEqual((esp.v, esp.lines), ("FAIL", [J.SLACK_ESP_STALE]))
        self.assertEqual(self.k("K-slackware", two).v, "FAIL")

    def test_no_kernel(self):
        self.assertEqual(self.k("K-deb", "").v, "FAIL")

    def test_an_entry_overrides(self):
        self.assertEqual(self.k("K-pac", "a\nb\nc", kernels_max=3).v, "PASS")

    def test_anduinos_needs_each_kernels_dracut_image(self):
        """AnduinOS (anduinos.md A3): check-image.sh marks a vmlinuz-K without dracut's initrd.img-K."""
        two = "/boot/vmlinuz-7.0.0-38-generic\n/boot/vmlinuz-7.0.0-43-generic"
        self.assertEqual(self.k("K-anduinos", two).v, "PASS")
        bad = self.k("K-anduinos", "/boot/vmlinuz-7.0.0-38-generic\n/boot/vmlinuz-7.0.0-43-generic no-initrd")
        self.assertEqual((bad.v, bad.lines), ("FAIL", [J.NO_INITRD]))
        # the mark is K-anduinos's alone
        self.assertEqual(self.k("K-deb", "/boot/vmlinuz-7.0.0-43-generic no-initrd").v, "PASS")

    def test_pika_needs_each_kernels_booster_image(self):
        """PikaOS (pikaos.md): check-image.sh marks a vmlinuz-K without booster's booster.img-K."""
        two = "/boot/vmlinuz-7.1.8-pikaos\n/boot/vmlinuz-7.3.3-pikaos"
        self.assertEqual(self.k("K-pika", two).v, "PASS")
        bad = self.k("K-pika", "/boot/vmlinuz-7.1.8-pikaos\n/boot/vmlinuz-7.3.3-pikaos no-booster")
        self.assertEqual((bad.v, bad.lines), ("FAIL", [J.NO_BOOSTER]))
        self.assertEqual(self.k("K-anduinos", "/boot/vmlinuz-7.3.3-pikaos no-booster").v, "PASS")

    def test_sdbu_needs_each_kernels_esp_copy(self):
        """Aeon (aeon.md): /usr/lib/modules/KVER/ with a vmlinuz, marked when sdbootutil's ESP copy is missing."""
        two = "/usr/lib/modules/7.3.3-1-default/\n/usr/lib/modules/7.3.4-1-default/"
        self.assertEqual(self.k("K-sdbu", two).v, "PASS")
        bad = self.k("K-sdbu", "/usr/lib/modules/7.3.3-1-default/\n/usr/lib/modules/7.3.4-1-default/ no-esp")
        self.assertEqual((bad.v, bad.lines), ("FAIL", [J.NO_ESP]))
        self.assertEqual(self.k("K-pac", "/usr/lib/modules/7.3.4-1-default/ no-esp").v, "PASS")

    def test_abroot_needs_a_kernel_in_each_root(self):
        """Vanilla OS (vanillaos.md V5): "LABEL vmlinuz-K" per kernel in the init LV, "LABEL none"."""
        two = "vos-a vmlinuz-7.3.3+deb14-amd64\nvos-b vmlinuz-7.3.3+deb14-amd64"
        self.assertEqual(self.k("K-abroot", two).v, "PASS")
        bad = self.k("K-abroot", "vos-a vmlinuz-7.3.3+deb14-amd64\nvos-b none")
        self.assertEqual((bad.v, bad.lines), ("FAIL", ["no kernel in init/vos-b/"]))
        one = self.k("K-abroot", "vos-a vmlinuz-7.3.3+deb14-amd64")
        self.assertEqual((one.v, one.lines), ("FAIL", [J.ABROOT_ROOTS]))
        many = "\n".join(f"vos-{r} vmlinuz-7.{i}" for r in "ab" for i in range(J.ABROOT_KERNELS_PER_ROOT + 1))
        self.assertEqual(self.k("K-abroot", many).lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.k("K-abroot", many, kernels_max=3).v, "PASS")
        self.assertEqual(self.k("K-abroot", "").v, "FAIL")

    def test_pve_kernels_are_proxmoxs(self):
        """Proxmox VE (proxmox.md): /boot/vmlinuz-K, every K Proxmox's own (-pve)."""
        two = "/boot/vmlinuz-7.0.2-6-pve\n/boot/vmlinuz-7.0.14-28-pve"
        self.assertEqual(self.k("K-pve", two).v, "PASS")
        bad = self.k("K-pve", two + "\n/boot/vmlinuz-6.12.57+deb13-amd64")
        self.assertEqual((bad.v, bad.lines), ("FAIL", [J.NOT_PVE]))
        self.assertEqual(self.k("K-deb", "/boot/vmlinuz-6.12.57+deb13-amd64").v, "PASS")


class ZfsCache(unittest.TestCase):
    FS = "UUID=x /boot/efi vfat umask=0 0 1\n"
    LIST = "bpool/BOOT/ubuntu /boot\nrpool/ROOT/ubuntu /\nbpool none"

    def z(self, *extra):
        s = sec(("file /etc/fstab", self.FS), ("cmd zfs-list", self.LIST), *extra)
        return J.judge_image(s, checks(mounts="M-zfs"), POLICY, 1)["image:zfs-cache"]

    def test_20_ubuntu26_zfs_without_the_cache(self):
        n = self.z(("cmd zfs-list-cache", ""))
        self.assertEqual((n.v, n.lines), ("FAIL", ["no /etc/zfs/zfs-list.cache/bpool"]))

    def test_with_the_cache(self):
        self.assertEqual(self.z(("cmd zfs-list-cache", "bpool\nrpool")).v, "PASS")

    def test_no_fstab_mount_under_zfs(self):
        s = sec(("file /etc/fstab", "UUID=x /boot ext4 d 0 2"), ("cmd zfs-list", "rpool/ROOT/d /"), ("cmd zfs-list-cache", ""))
        self.assertEqual(J.judge_image(s, checks(mounts="M-zfs"), POLICY, 1)["image:zfs-cache"].v, "PASS")

    def test_only_on_zfs_guests(self):
        self.assertNotIn("image:zfs-cache", J.judge_image(sec(("cmd x", "")), checks(), POLICY, 1))


def reading(boot="", fstab="ok 1", mounts="format mountinfo", kernel=""):
    return sec(("cmd boot-state", boot), ("cmd fstab-check", fstab), ("cmd mounts", mounts), ("cmd kernel", kernel))


MI_OK = ("format mountinfo\n"
         "22 1 8:3 / / rw - ext4 /dev/vda3 rw\n"
         "23 22 0:5 / /proc rw - proc proc rw\n"
         "24 22 8:1 / /boot rw - ext4 /dev/vda1 rw\n")
RUN = "running 6.1.0-54-amd64\ninstalled 6.1.0-54-amd64\ninstalled 6.1.0-9-amd64"


class Standing(unittest.TestCase):
    """A line in both boots is standing (LIMIT); new after the update, FAIL."""

    def after(self, a, b, **rules):
        return J.judge_after(b, a, checks(**rules))

    def test_clean(self):
        r = self.after(reading("init systemd\nstate running", kernel=RUN, mounts=MI_OK), reading("init systemd\nstate running", kernel=RUN, mounts=MI_OK))
        self.assertTrue(all(r[n].v == "PASS" for n in J.AFTER_NEEDS))

    def test_new_failed_unit_is_fail(self):
        r = self.after(reading("init systemd\nstate degraded\nfailed foo.service", kernel=RUN), reading("init systemd\nstate running", kernel=RUN))
        self.assertEqual(r["after:failed-units"].v, "FAIL")
        self.assertEqual(r["after:failed-units"].new, ["failed foo.service"])
        self.assertEqual(r["after:boot-state"].v, "FAIL")

    def test_standing_unit_is_limit(self):
        a = reading("init systemd\nstate degraded\nfailed foo.service", kernel=RUN)
        r = self.after(a, a)
        self.assertEqual(r["after:failed-units"].v, "LIMIT")
        self.assertEqual(r["after:failed-units"].standing, ["failed foo.service"])

    def test_gone_after_the_update_is_nothing(self):
        r = self.after(reading("init systemd\nstate running", kernel=RUN), reading("init systemd\nstate degraded\nfailed x", kernel=RUN))
        self.assertEqual(r["after:failed-units"].v, "PASS")

    def test_bsd_down_newsyslog(self):
        c = checks(boot="B-bsd", mounts="M-bsd", kernel="K-fbsd")
        b = reading("down newsyslog\nok 12 services checked", kernel="k 15.1-RELEASE\nr 15.1-RELEASE", mounts="format mount-p\nzroot/ROOT/default / zfs rw 0 0")
        r = J.judge_after(b, b, c)
        self.assertEqual(r["after:boot-state"].v, "LIMIT")
        self.assertEqual(r["after:boot-state"].standing, ["down newsyslog"])
        self.assertEqual(r["after:failed-units"].v, "SKIP")
        a = reading("down newsyslog\ndown sshd\nok 12 services checked", kernel="k 15.1-RELEASE\nr 15.1-RELEASE", mounts="format mount-p\nzroot/ROOT/default / zfs rw 0 0")
        r = J.judge_after(b, a, c)
        self.assertEqual((r["after:boot-state"].v, r["after:boot-state"].new), ("FAIL", ["down sshd"]))

    def test_illumos_smf_lines(self):
        c = checks(boot="B-ill", mounts="M-ill", kernel="K-ill")
        body = "down lrc:/etc/rc2_d/S20sysetup\ndown svc:/network/cloud-init:default\nok 90 services checked"
        s = sec(("cmd boot-state", body), ("cmd fstab-check", "ok 0"), ("cmd mounts", "format vfstab-p\nrpool/ROOT/o - / zfs - no rw"),
                ("cmd kernel", "see beadm-after"), ("cmd beadm-after", "a;u;NR;/;1;static;200"))
        r = J.judge_after(s, s, c)
        self.assertEqual(r["after:boot-state"].v, "LIMIT")
        self.assertEqual(len(r["after:boot-state"].standing), 2)

    def test_artix_s6(self):
        s = reading("init s6-rc\nstate degraded\nfailed dbus-log\nfailed dbus-srv\nfailed elogind", kernel=RUN)
        r = J.judge_after(s, s, checks())
        self.assertEqual(r["after:failed-units"].v, "LIMIT")
        self.assertEqual(r["after:failed-units"].standing, ["failed dbus-log", "failed dbus-srv", "failed elogind"])

    def test_openbsd_and_alpinebsd_formats(self):
        c = checks(boot="B-obsd", mounts="M-bsd", kernel="K-obsd")
        s = reading("down sndiod\nok 5 daemons checked", mounts="format mount\n/dev/sd0a on / type ffs (local)", kernel="match yes")
        self.assertEqual(J.judge_after(s, s, c)["after:boot-state"].standing, ["down sndiod"])
        c = checks(boot="B-alpbsd", mounts="M-bsd", kernel="K-alpbsd")
        s = reading("down dropbear-log\nok 7 services checked", mounts="format mount\n/dev/dk1 on / type ffs (local)", kernel="match yes")
        self.assertEqual(J.judge_after(s, s, c)["after:boot-state"].standing, ["down dropbear-log"])

    def test_a_check_that_printed_nothing_is_no_all_clear(self):
        bsd = checks(boot="B-bsd", mounts="M-bsd", kernel="K-fbsd")
        good = reading("down newsyslog\nok 12 services checked", kernel="k 15.1\nr 15.1", mounts="format mount-p\nzroot/ROOT/default / zfs rw 0 0")
        for boot, c in (("B-bsd", bsd), ("B-obsd", checks(boot="B-obsd", mounts="M-bsd", kernel="K-obsd")), ("B-ill", checks(boot="B-ill", mounts="M-ill", kernel="K-ill"))):
            s = reading("", kernel="match yes", mounts="format mount\n/dev/sd0a on / type ffs (local)")
            self.assertEqual(J.after_lines(s, c)["after:boot-state"], [J.NO_SERVICE_LIST], boot)
        lin = checks()
        self.assertIn(J.NO_STATE, J.after_lines(reading("init openrc", kernel=RUN), lin)["after:boot-state"])
        self.assertEqual(J.after_lines(reading(kernel=RUN, mounts="format mountinfo"), lin)["after:shadow"], [J.NO_MOUNTS])
        self.assertEqual(J.after_lines(reading(kernel=RUN, fstab=""), lin)["after:fstab"], [J.NO_FSTAB_OK])

    def test_an_error_line_says_it_all(self):
        s = reading("error service -e listed nothing", kernel="k 15\nr 15", mounts="format mount-p\nz / zfs rw 0 0")
        self.assertEqual(J.after_lines(s, checks(boot="B-bsd", mounts="M-bsd", kernel="K-fbsd"))["after:boot-state"], ["error service -e listed nothing"])

    def test_the_merge_gate_stops_tools_that_went_silent(self):
        c = checks(boot="B-bsd", mounts="M-bsd", kernel="K-fbsd")
        b = reading("down newsyslog\nok 12 services checked", kernel="k 15\nr 15", mounts="format mount-p\nz / zfs rw 0 0")
        a = reading("", kernel="k 15\nr 15", mounts="format mount-p")
        ok, why, new = J.merge_gate(b, a, c)
        self.assertFalse(ok)
        self.assertTrue(any(J.NO_SERVICE_LIST in x for x in new))
        self.assertTrue(any(J.NO_MOUNTS in x for x in new))

    def test_b_none_is_skip(self):
        s = reading("", kernel="", mounts="format none", fstab="ok boot volume mounted")
        r = J.judge_after(s, s, checks(boot="B-none", mounts="M-haiku", kernel="K-haiku"))
        for n in ("after:boot-state", "after:failed-units", "after:shadow", "after:newest-kernel"):
            self.assertEqual(r[n].v, "SKIP", n)
        self.assertEqual(r["after:fstab"].v, "PASS")

    def test_a_probes_one_reading_is_all_standing(self):
        s = reading("init systemd\nstate degraded\nfailed x", kernel=RUN)
        r = J.judge_after(None, s, checks())
        self.assertEqual(r["after:failed-units"].v, "LIMIT")

    def test_fstab_unmounted(self):
        r = J.judge_after(reading(kernel=RUN), reading(kernel=RUN, fstab="ok 0\nfstab mount /srv not mounted"), checks())
        self.assertEqual(r["after:fstab"].v, "FAIL")

    def test_classed_new_line_is_limit(self):
        cl = {"after:failed-units": {"lines": ["failed x"], "why": "w"}}
        r = J.judge_after(reading(kernel=RUN), reading("failed x\ninit systemd", kernel=RUN), checks(), cl)
        self.assertEqual(r["after:failed-units"].v, "LIMIT")


class RealLogLines(unittest.TestCase):
    """known-lines.json against lines from real update.logs on the hosts, numbers as normalize leaves them."""

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            cls.known = json.load(f)

    def left(self, pm, raw):
        return J.sweep_lines({"update": raw + "\n"}, J.known_filter(self.known, pm), [])

    CHATTER = {
        "guix": ["substitute: \x1b[Klooking for substitutes on 'https://bordeaux.guix.gnu.org'... 100.0%",
                 "\x1b[K guix-cli                                    1.0MiB/s 00:00 | 384KiB transferred",
                 "\x1b[K 42% \u2595\u2588\u2588\u2588\u2588\u258c                         \u258f",
                 "building /gnu/store/b82cggd14k9d8k12kzga8spikk6zbs29-config.scm.drv...", "66 items will be downloaded",
                 "applying 2 grafts for curl-minimal-8.14.1 ...", "building CA certificate bundle...",
                 "warning: 'uv' is deprecated, use '(@ (gnu packages build-tools) uv)' instead",
                 "shepherd: Service user-homes has been started.",
                 "\x1b[K libgit2-1.9.7                             204.0MiB/s 00:00 | 384KiB transferred",
                 "\x1b[K libgit2-1.9.7-debug                         1.2GiB/s 00:00 | 512KiB transferred",
                 # guix15's and guix15-bios's serial consoles (GuestTest2 t2v-20261118T2038-21eb): the
                 # initrd Guile's Boehm GC warnings in 16-byte pieces, kernel lines between them
                 "GC Warning: pthread_getattr_np or pthread_attr_g[    1.000199] init[1]: segfault at 3fff00 ip 00000000004d4953 "
                 "sp 00007ffe9695bbf0 error 4 in guile[d4953,401000+201000] likely on CPU 0 (core 0, socket 0)",
                 "etstack failed f[    1.002764] Code: 8b 05 d1 ec 34 00 48 83 c4 28 c3 0f 1f 40 00 48 8b 05 c1 ec 34 00 48 2d 00 01 00 00 "
                 "48 89 05 b4 ec 34 00 48 8b 05 ad ec 34 00 <0f> b6 38 e8 65 a5 ff ff 48 8b 44 24 08 48 8b 15 99 ec 34 00 48 05",
                 "or main thread", "GC Warning: Could not open /proc/stat",
                 "GC Warning: pthr[    0.896150] PM:   Magic number: 2:195:652",
                 "ead_getattr_np o[    0.897034] PM: genpd: Disabling unused power domains",
                 "r pthread_attr_g[    0.905318] Write protecting the kernel read-only data: 38912k",
                 "etstack failed f[    0.909719] Freeing unused kernel image (rodata/data gap) memory: 1100K",
                 "GC Warning: pthr[    2.188468] init[1]: segfault at 3fff00 ip 00000000004d4953 sp 00007ffe6acddb80 error 4 "
                 "in guile[d4953,401000+201000] likely on CPU 0 (core 0, socket 0)",
                 "ead_getattr_np or pthread_attr_getstack failed for main thread",
                 "GC Warning: pthread_getattr_np or pthread_attr_getstack failed for main thread",
                 "[    0.919128] init[1]: segfault at 3fff00 ip 00000000004d5593 sp 00007ffca7250cf0 error 4 in guile[d5593,401000+202000] "
                 "likely on CPU 1 (core 1, socket 0)",
                 "[    0.919281] Code: 8b 05 71 01 35 00 48 83 c4 28 c3 0f 1f 40 00 48 8b 05 61 01 35 00 48 2d 00 01 00 00 48 89 05 54 01 35 "
                 "00 48 8b 05 4d 01 35 00 <0f> b6 38 e8 65 a5 ff ff 48 8b 44 24 08 48 8b 15 39 01 35 00 48 05",
                 # ... syslogd's echo of them, the next kernel line glued on, and the getty prompt's
                 "2026-11-18 20:56:46 localhost linux: [    1.163892] init[1]: segfault at 3fff00 ip 00000000004d5593 sp 00007ffef9984fd0 "
                 "error 4 in guile[d5593,401000+202000] likely on CPU 1 (core 1, socket 0)[    2.826518] parport0: PC-style at 0x378, "
                 "irq 7 [PCSPP,TRISTATE]",
                 "2026-11-18 21:36:09 localhost linux: [    0.919281] Code: 8b 05 71 01 35 00 48 83 c4 28 c3 0f 1f 40 00 48 8b 05 61 01 35 00 "
                 "48 2d 00 01 00 00 48 89 05 54 01 35 00 48 8b 05 4d 01 35 00 <0f> b6 38 e8 65 a5 ff ff 48 8b 44 24 08 48 8b 15 39 01 35 00 "
                 "48 05[    2.599722] input: PC Speaker as /devices/platform/pcspkr/input/input3",
                 "guix15-bios login: [ 1033.413555] shepherd[1]: Terminating system log service.",
                 # CONFIG_PM_TRACE_RTC's chance matches after its Magic number line, a different device
                 # or source line each boot (guix15-bios's serial.log, GuestTest2 t2v-20261119T1434-e089)
                 "[    1.136567] PM:   hash matches drivers/base/power/main.c:1424", "[    1.041482] pci 0000:00:03.0: hash matches",
                 "[    1.041482] pci 0000:00:1f.3: hash matches", "[    1.041482] serial8250 serial8250: hash matches",
                 "2026-11-19 15:02:11 localhost linux: [    1.041482] pci 0000:00:1f.3: hash matches"],
        "apt": ["Get:1 http://deb.debian.org/debian trixie/main amd64 bash amd64 5.2.37-2 [1,234 kB]", "Unpacking bash (5.2.37-2) over (5.2.37-1) ...",
                "Reading package lists... Done", "base-files is already the newest version (13.8).", "Found linux image: /boot/vmlinuz-6.12.57+deb13-amd64",
                # in-guest.sh's Linux.apt: an apt-get update try that failed and was tried again (neon24, 2026-11-20)
                "in-guest: apt-get update failed (try 3 of 60): E: Failed to fetch https://archive.neon.kde.org/user/dists/noble/InRelease  "
                "502  Bad Gateway [IP: 1.2.3.4 443]",
                "in-guest: apt-get update failed (try 1 of 60): Err:5 https://archive.neon.kde.org/user noble InRelease 504 Gateway Time-out "
                "[IP: 2a01:4f8::1 443]"],
        "dnf": ["[ 1/42] Upgrading NetworkManager-1:1.52.0 100% |   2.1 MiB/s |   3.4 MiB |  00m02s", "[ 3/9] Installing hunspell-en-AU-0:2.1 100% |   1.0 MiB/s |  10.0 KiB |  00m00s",
                "[12/42] Removing NetworkManager-1:1.50.0 100% |   0.0 B/s |   0.0 B |  00m00s", "Erasing          : kernel-6.12.0-55.el10_0.x86_64    4/9",
                " libmount   x86_64   2.40.2-10.el10   baseos   153 k", "replacing ethtool x86_64 2:6.15-1.fc44 anaconda 1.4 MiB", ">>> Finished %post scriptlet: audit-1:4.1.2-1.fc44.x86_64"],
        "pacman": ["upgrading brotli...", "( 3/12) upgrading brotli", "(10/12) installing zstd", "( 1/9) Applying kernel sysctl settings...",
                   "core/ca-certificates-mozilla 3.116-1 3.117-1 0.00 MiB 0.38 MiB",
                   # Arch's grub upgrade (endeavouros-grub, GuestTest2 t2v-20261118T0617-4a11), and the
                   # grub-install and grub-mkconfig in-guest.sh's Linux.pacman then runs
                   ":: To use the new features provided in this GRUB update, it is recommended",
                   "   to install it to the MBR or UEFI. Due to potential configuration",
                   "   incompatibilities, it is advised to run both, installation and generation",
                   "   of configuration:", "     # grub-install ...", "     # grub-mkconfig -o /boot/grub/grub.cfg",
                   "Installing for x86_64-efi platform.", "Installing for i386-pc platform.", "Installation finished. No error reported.",
                   "Generating grub configuration file ...", "Found linux image: /boot/vmlinuz-linux",
                   "Found initrd image: /boot/initramfs-linux.img",
                   "Found fallback initrd image(s) in /boot:  initramfs-linux-fallback.img",
                   "Warning: os-prober will not be executed to detect other bootable partitions.",
                   "Systems on them will not be added to the GRUB boot configuration.",
                   "Check GRUB_DISABLE_OS_PROBER documentation entry.",
                   "Adding boot menu entry for UEFI Firmware Settings ...", "done",
                   # 2.16's 31_efi_bootnext (endeavouros-grub, grub 2.14-1 -> 2.16-1 on a snapshot VM)
                   "Adding boot menu entry for EFI BootNext: UEFI PXEv4 (MAC:525400123456) (Boot0002)",
                   "Adding boot menu entry for EFI BootNext: EFI Internal Shell (Boot0006)",
                   "Warning: os-prober is not installed; EFI BootNext entries will not be filtered against detected OSes, "
                   "so non-OS entries (e.g. firmware updaters) may appear in the menu.",
                   # a stalled mirror's file, which in-guest.sh's fetched() retries (endeavouros-grub,
                   # GuestTest2 t2v-20261119T1434-e089)
                   "error: failed retrieving file 'breeze-6.8.3-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : "
                   "Operation too slow. Less than 1 bytes/sec transferred the last 10 seconds",
                   "error: failed retrieving file 'protobuf-36.1-1-x86_64.pkg.tar.zst.sig' from geo.mirror.pkgbuild.com : "
                   "Operation too slow. Less than 1 bytes/sec transferred the last 10 seconds",
                   "error: failed retrieving file 'core.db' from mirror.rackspace.com : Operation too slow. "
                   "Less than 1 bytes/sec transferred the last 10 seconds"],
        "apk": ["( 1/9) Upgrading alpine-base (3.24.1-r0 -> 3.24.2-r0)", "(10/19) Installing openssl (3.5.0-r0)", "OK: 123.4 MiB in 42 packages"],
        "zypper": ["( 1/8) Installing: firewalld-2.3.1-1.1.noarch [..",
                   # a preload one mirror lacks, and the refresh line the gpg-key lines cut off
                   # (tumbleweed, leap16: GuestTest2 t2v-20261119T1434-e089)
                   'Preloading: diffutils-3.12-2.1.x86_64.rpm [Error: "The requested URL returned error: 404", trying next mirror.]',
                   'Preloading: ncurses-utils-6.6.20261107-117.1.x86_64.rpm [Error: "The requested URL returned error: 404", trying next mirror.]',
                   "Retrieving repository 'openSUSE-Tumbleweed-Non-Oss' metadata [...", "Retrieving repository 'repo-oss (16.1)' metadata [..",
                   "Retrieving repository 'repo-openh264 (16.1)' metadata [.", "Retrieving repository 'repo-oss (16.1)' metadata ["],
        # aeon's and microos's (transactional-update's zypper)
        "tukit": ['Preloading: libostree-1-1-2026.7-1.1.x86_64.rpm [Error: "The requested URL returned error: 404", trying next mirror.]',
                  "Retrieving repository 'openSUSE-Tumbleweed-Oss' metadata [....", "Preloading: Aeon-release-20261117-4407.1.x86_64.rpm [done]"],
        "xbps": ["gzip-1.14_1.x86_64-musl.xbps: [84KB 100%] 1234KB/s ETA: 00m00s", "gzip-1.14_1: verifying RSA signature...", "gzip-1.14_1: updated successfully."],
        "freebsd": ["[ 7/120] Extracting FreeBSD-acct-15.1p1: .......... done", "[3/9] Upgrading curl-8.15.0...", "Fetching meta.conf: . done", "/rescue/zdb"],
        "dragonfly": ["[1/3] Deinstalling bind-tools-9.20.1...", "in-guest: base system: make buildworld (12:01:02)"],
        "moss": ["Installed systemd-libs", "ngtcp2 1.15.0-1 -> 1.16.0-1"],
        # solus49's (S1's install and vm-update --try, docs/design/solus.md)
        "eopkg": ["\x1b[32mUpdating repository: Solus\x1b[0m", "Downloaded eopkg-index.xml.xz.sha1sum", "Solus repository information is up-to-date.",
                  "No packages to upgrade.", "Cleaning package cache /var/cache/eopkg/packages...", "Removing cache file /var/cache/eopkg/installdb.cache...",
                  "\x1b[33mInstalling 1 / 633\x1b[0m", "\x1b[01;32mInstalling libgcc, version 15.2.0, release 95", "Package libgcc found in repository Solus",
                  "\x1b[0m\x1b[36mUpgraded libgcc", "\x1b[36mExtracting the files of openssh-server\x1b[0m (100%) [complete]",
                  "pcre2-10.49-18-1-x86_64.eopkg  (509.2 KB)  3%      0.00 --/- [--:--:--]", "nghttp2-1.70.0-20-1-x86_64.eopkg [cached]",
                  "\x1b[33mTotal size of package(s): 2.57 GB\x1b[0m", "\x1b[33mDownloading 2 package resources (0 cached)\x1b[0m"],
        # mageia10's (M2's vm-update --try, chopin-20261201T073341Z-1233ef2b, docs/design/mageia.md)
        "urpmi": ['medium "Core Updates" is up-to-date',
                  "    $MIRRORLIST: media/core/updates/urpmi-8.137-1.1.mga10.noarch.rpm",
                  "    $MIRRORLIST: media/core/release/zstd-1.5.7-3.mga10.x86_64.rpm",
                  "    $MIRRORLIST: media/core/updates/media_info/20261130-141652-synthesis.hdlist.cz",
                  "        0% of 14MiB completed, ETA = 4m8s, speed = 60KiB                       ",
                  "        83% of 127MiB completed, ETA = 24s, speed = 1.4MiB",
                  "installing perl-5.42.0-3.mga10.x86_64.rpm urpmi-8.137-1.1.mga10.noarch.rpm from /var/cache/urpmi/rpms",
                  "installing" + " lib64exiv2_28-0.28.9-1.mga10.x86_64.rpm" * 12 + " from /var/cache/urpmi/rpms",
                  "Preparing...                     #############################################",
                  "      6/7: urpmi                 #############################################",
                  "  216/241: kernel-desktop-6.18.60-1.mga10", "                                 #############################################",
                  "      1/6: removing urpmi-8.136-2.mga10.noarch", "     6/6: removing glibc-6:2.42-9.mga10.x86_64",
                  "      2/7: perl-Error " + "#" * 45, "      3/7: lib64Qt6WaylandEglClientHwIntegration6",
                  "You should restart your computer for glibc, kernel-desktop-6.18.60-1.mga10", "restarting urpmi",
                  "The following packages:\n  cpupower-6.18.60-1.mga10.x86_64\n  python3-six-1.16.0-8.mga10.noarch\n"
                  'are now orphaned, if you wish to remove them, you can use "urpme --auto-orphans"',
                  # grub2-common's %posttrans install.sh
                  "Installing for x86_64-efi platform.", "Installation finished. No error reported.",
                  # remove-old-kernels -a -m -n 2
                  " System: Mageia release 10 (Official) for x86_64 | Kernels in /boot/:2 | AUTO:1 | KEEP:2  ", " ==> kernel-desktop",
                  " 1   : Keep  :     : kernel-desktop-6.18.60-1.mga10-1-1.mga10.x86_64 Tue Dec  1 07:32:39 2026 ",
                  " 2   : Keep  : U   : kernel-desktop-6.18.35-1.mga10-1-1.mga10.x86_64 Tue Dec  1 06:59:33 2026 ",
                  "               U = In use now"],
        # gentoo's (G1's vm-update --try, docs/design/gentoo.md)
        "portage": [">>> Emerging binary (2 of 9) net-misc/curl-8.17.0-r1::gentoo", ">>> Installing (2 of 9) net-misc/curl-8.17.0-r1::gentoo",
                    ">>> Jobs: 2 of 9 complete, 1 running                Load avg: 3.05, 2.10, 1.08",
                    "[binary   U  ] net-misc/curl-8.17.0-r1-1 [8.16.0] USE=\"http2* http3* quic*\"", "[ebuild     U  ] sys-boot/grub-2.16-r1 [2.14-r5]",
                    "Calculating dependencies  ... done!", "Packages installed:   312", "dev-build/meson-format-array",
                    " * IMPORTANT: 23 news items need reading for repository 'gentoo'.",
                    "--2026-11-12 11:52:01--  https://distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64/sys-devel/gettext/gettext-0.26-1.gpkg.tar",
                    "  3000K .......... .......... .......... .......... .......... 52% 1.21M 2s",
                    "  4050K .......... ..........100% 8.43M=0.3s",
                    "!!! The following binary packages have been ignored due to non matching USE:",
                    "    =net-libs/nghttp2-1.70.0 -systemd xml", "      Using --binpkg-respect-use=y will silence this warning.",
                    # a USE flag with a number in it (GuestTest2 t2v-20261122T2116-b591's gentoo)
                    "    =dev-python/pygments-2.21.0 python_targets_python3_13",
                    # in-guest.sh's Linux.portage: upgrades the binhost has no build of yet, left for the next update
                    "in-guest: held back, no build for this guest on the binhost yet: dev-libs/glib-2.88.4",
                    "in-guest: held back, that version alone, as other builds need a newer one than installed: sys-libs/glibc-2.44-r9",
                    "in-guest: held back, no build for this guest on the binhost yet: app-crypt/gpgme-2.3.1 dev-python/platformdirs-4.13.5",
                    # sys-boot/grub's pkg_postinst on an upgrade: in-guest.sh's Linux.portage does
                    # both (GuestTest2 t2v-20261118T0027-d7c8, grub 2.14-r5 -> 2.16-r1)
                    " * For information on how to configure GRUB2 please refer to the guide:",
                    " *     https://wiki.gentoo.org/wiki/GRUB2_Quick_Start",
                    " * Re-run grub-install to update installed boot code!", " * Re-run grub-mkconfig to update grub.cfg!",
                    # ... and its grub-install and grub-mkconfig (2.16's 31_efi_bootnext lists the VM's NVRAM)
                    "Installing for x86_64-efi platform.", "Installation finished. No error reported.",
                    "Generating grub configuration file ...", "Found theme: /boot/grub/themes/gentoo_glass/theme.txt",
                    "Found linux image: /boot/vmlinuz-6.18.63-gentoo-dist-bin", "Found initrd image: /boot/initramfs-6.18.63-gentoo-dist-bin.img",
                    "Adding boot menu entry for EFI BootNext: UEFI PXEv4 (MAC:525400123456) (Boot0002)",
                    "Adding boot menu entry for EFI BootNext: EFI Internal Shell (Boot0006)",
                    "Warning: os-prober is not installed; EFI BootNext entries will not be filtered against detected OSes, "
                    "so non-OS entries (e.g. firmware updaters) may appear in the menu."],
        "nix": ["copying path '/nix/store/abc-foo-1.0' from 'https://cache.nixos.org'...", "building '/nix/store/abc-foo.drv'..."],
        "netbsd": ["Removed obsolete file /usr/lib/libunbound.so.8.1"],
        "openbsd": ["Installing patch 002_aesgmac", "Get/Verify syspatch78-002_aesgmac.tgz"],
        "haiku": ["100% brotli-1.1.0-3-x86_64.hpkg [234.1 KiB]", "upgrade package brotli-1.1.0-2 to 1.1.0-3 from repository HaikuPorts"],
        # kinoite44's (B4's --try and its staged upgrade to :45, docs/design/bazzite.md)
        "rpm-ostree": ["Pulling manifest: ostree-unverified-registry:quay.io/fedora/fedora-kinoite:45",
                       "Importing: ostree-unverified-registry:quay.io/fedora/fedora-kinoite:45 (digest: sha256:"
                       "6942ebd1efac34b3e09b44406313048baf481e380de74f0c0d19d25d3a028826)",
                       "ostree chunk layers already present: 9", "ostree chunk layers needed: 56 (2.7 GB)",
                       "[1/56] Fetching ostree chunk a3c0f99e1253fe268a6 (121.1 MB)...done", "Staging deployment...done",
                       'Run "systemctl reboot" to start a reboot', "No upgrade available."],
        # vanilla3's (V5's vm-update --try and make-vanilla.sh's abroot upgrade, docs/design/vanillaos.md)
        "abroot": ["\x1b[30;46m\x1b[30;46m INFO \x1b[0m\x1b[0m \x1b[96m\x1b[96mChecking for system updates...\x1b[0m\x1b[0m",
                   " INFO  No update available.", " INFO  Upgrade completed successfully.",
                   "in-guest: ABRoot: no newer image, nothing changed",
                   'time="2026-11-14T06:53:50Z" level=warning msg="The storage \'driver\' option should be set in '
                   '/usr/share/containers/storage.conf. A driver was picked automatically."',
                   "\x1b[1G\x1b[2K04b611312aea [0/874 B]                                  0% ",
                   "4f4fb700ef54 [0 B/32 B]                                 0% ", "1d11d440c939 [0/446 MB]                                 0% ",
                   "34a272c5652f [0/58 kB]       ■■■■■■■■■■■■■■■■■■■■■■■■■ 100% ",
                   "\x1b[96m\x1b[96mSync in progress\x1b[0m\x1b[0m \x1b[90m[\x1b[0m\x1b[97m000000\x1b[0m\x1b[90m/\x1b[0m\x1b[97m164155\x1b[0m"
                   "\x1b[90m]\x1b[0m ████████████████████████████████████ \x1b[38;2;255;0;0m  0%\x1b[0m | 0s",
                   "Syncing < file list ... done [000000/164155] ███████████████████████   0% | 11s",
                   "Syncing <00-0012.d/class.xml [128027/164155] ████████████████████████  78% | 36s",
                   "STEP 1/5: FROM ghcr.io/vanilla-os/gnome@sha256:f1be77e7c9e939d8d3a08a1682e797b60cd134b07217a001ae369067726e414c",
                   "STEP 2/5: LABEL ABRoot.BaseImageDigest=sha256:f1be77e7c9e939d8d3a08a1682e797b60cd134b07217a001ae369067726e414c",
                   "STEP 3/5: LABEL maintainer='Generated by ABRoot'", "STEP 4/5: LABEL ABRoot.root=vos-b", "STEP 5/5: RUN true",
                   "COMMIT abroot-5232473c-54ab-4f4d-9ef3-bce8c752861d", "--> bf9f8c400859",
                   "bf9f8c400859da15783b73aaf68ad63f0b7b73512685d1f91ca91e715a5d5ff9",
                   "Successfully tagged localhost/abroot-5232473c-54ab-4f4d-9ef3-bce8c752861d:latest",
                   "[INFO  netavark::firewall] Using nftables firewall driver",
                   "Generating grub configuration file ...", "Adding boot menu entry for UEFI Firmware Settings ...", "done",
                   "Warning: os-prober will not be executed to detect other bootable partitions.",
                   "Systems on them will not be added to the GRUB boot configuration.", "Check GRUB_DISABLE_OS_PROBER documentation entry.",
                   "umount: /var/lib/os-prober/mount/: not found", "update-initramfs: Generating /boot/initrd.img-7.3.3+deb14-amd64"],
    }

    def test_each_package_managers_chatter_goes(self):
        for pm, lines in self.CHATTER.items():
            for x in lines:
                self.assertEqual(self.left(pm, x), [], (pm, x))

    REAL_ERRORS = {
        "guix": ["guix system: error: aborting reconfiguration because commit 230aa373f315 of channel 'guix' is not a descendant of 9f1e7d1c2b3a",
                 "guix/build/syscalls.scm:2503:8: In procedure terminal-window-size:", "building /gnu/store/abc-foo.drv failed",
                 "error: build of `/gnu/store/abc-foo.drv' failed", "guix system: warning: Failing to do that may downgrade your system!",
                 # a kernel line with an error word glued to a piece of the GC warnings, another
                 # process's segfault, a fault in libguile, a Code: line without the probe's bytes
                 "GC Warning: pthr[    0.896150] BUG: kernel NULL pointer dereference, address: 0000000000000000",
                 "ead_getattr_np o[    0.897034] Kernel panic - not syncing: Attempted to kill init! exitcode=0x0000000b",
                 "r pthread_attr_g[    0.905318] WARNING: CPU: 0 PID: 1 at mm/memory.c:1234 do_page_fault+0x12/0x34",
                 "etstack failed f[    0.909719] EXT4-fs error (device vda2): ext4_lookup:1859: inode #2: comm init: deleted inode referenced: 12",
                 "GC Warning: Coul[    0.909719] Out of memory: Killed process 1 (init)",
                 "GC Warning: pthread_getattr_np or pthread_attr_g[    1.000199] shepherd[1]: segfault at 0 ip 00007f0000001234 "
                 "sp 00007ffe9695bbf0 error 4 in libc.so.6[7f0000000000+28000] likely on CPU 0 (core 0, socket 0)",
                 "[    1.000199] init[1]: segfault at 0 ip 00007f0000001234 sp 00007ffe9695bbf0 error 4 in libguile-3.0.so.1.7.0[7f0000000000+28000]",
                 "[    1.002764] Code: 48 89 e5 41 57 41 56 41 55 41 54 53 48 83 ec 18 48 8b 05 c1 ec 34 00 <0f> 0b 48 c7 c7 00 00 00 00 e8 00 00",
                 "2026-11-18 20:56:46 localhost linux: [    1.163892] init[1]: segfault at 3fff00 ip 00000000004d5593 sp 00007ffef9984fd0 "
                 "error 4 in guile[d5593,401000+202000] likely on CPU 1 (core 1, socket 0)[    2.826518] I/O error, dev vda, sector 2048 op 0x0:(READ)",
                 "guix15 login: [ 1033.413555] shepherd[1]: Service guix-daemon failed to start.",
                 # PM's own errors, and anything else after a device's name
                 "[    1.041482] PM: Device 0000:00:1f.3 failed to resume async: error -110",
                 "[    1.041482] pci 0000:00:03.0: hash matches, BAR 0: failed to assign",
                 "[    1.136567] PM:   hash matches drivers/base/power/main.c:1424 (error -5)"],
        "nix": ["error: builder for '/nix/store/abc-foo.drv' failed with exit code 1", "error: Cannot build '/nix/store/abc-foo.drv'.", "building '/nix/store/abc.drv' failed"],
        "apt": ["The following packages have unmet dependencies:", "Reading package lists... Error!",
                # a failed try's own lines: in-guest.sh prints only its summary (the last try's whole)
                "Err:5 https://archive.neon.kde.org/user noble InRelease", "  502  Bad Gateway [IP: 1.2.3.4 443]",
                "E: The repository 'https://archive.neon.kde.org/user noble InRelease' no longer has a Release file.",
                "in-guest: apt-get update failed", "in-guest: apt-get dist-upgrade failed (try 1 of 60): E: x"],
        "dragonfly": ["in-guest: base system: make buildworld failed"],
        "freebsd": ["Fetching foo-1.0.pkg: size mismatch, cannot continue"],
        "pacman": ["error: failed to commit transaction (conflicting files)", "grub-install: error: cannot find EFI directory.",
                   "in-guest: warning: grub 2:2.12-3 -> grub 2:2.14-1, and GRUB is not installed again: "
                   "no EFI/*/grubx64.efi in a vfat ESP mounted at /efi, /boot/efi or /boot",
                   "/usr/bin/grub-mkconfig: line 280: /boot/grub/grub.cfg.new: No such file or directory",
                   # a download that fails another way than too slowly
                   "error: failed retrieving file 'core.db' from geo.mirror.pkgbuild.com : SSL certificate problem: certificate has expired",
                   "error: failed retrieving file 'breeze-6.8.3-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : "
                   "The requested URL returned error: 404"],
        "dnf": ["Error: Transaction test error:"],
        "portage": ["!!! Fetch failed for sys-devel/gettext-0.26-1, continuing...", ">>> Failed to emerge sys-boot/grub-2.16-r1",
                    " * ERROR: sys-boot/grub-2.16-r1::gentoo failed (compile phase):",
                    ">>> Jobs: 1 of 9 complete, 1 failed                Load avg: 3.05, 2.10, 1.08",
                    " * IMPORTANT: config file '/etc/default/grub' needs updating."],
        "zypper": ["Retrieving: foo-1.0.rpm [Error: not found]",
                   'Preloading: kernel-default-7.3.4-1.1.x86_64.rpm [Error: "end of response with 175875867 bytes missing", trying next mirror.]',
                   'Preloading: diffutils-3.12-2.1.x86_64.rpm [Error: "The requested URL returned error: 404"]',
                   "Retrieving repository 'repo-oss (16.1)' metadata [...error]",
                   "Retrieving repository 'repo-oss (16.1)' metadata [.....Repository 'repo-oss (16.1)' is invalid."],
        "tukit": ['Preloading: kernel-default-7.3.4-1.1.x86_64.rpm [Error: "end of response with 175875867 bytes missing", trying next mirror.]',
                  "Retrieving repository 'openSUSE-Tumbleweed-Oss' metadata [...error]"],
        "eopkg": ["Failed to record path /lib32", "Failed handler 'system-presets', please consult the log file: /var/log/usysconf.log",
                  "File conflicts:", "Not removing conflicted file : /usr/bin/envsubst", "System error. Program terminated.",
                  "Installed file /usr/lib64/libheif does not exist on system [Probably you manually deleted]"],
        # (the dracut[E] and gfxmenu lines are the --try log's; the others show the patterns' edges)
        "urpmi": ["dracut[E]: Module 'systemd-udevd' depends on module 'systemd', which can't be installed", "/boot/gfxmenu doesn't exist",
                  "Installation failed:", "installing urpmi-8.137-1.1.mga10.noarch.rpm failed",
                  "installing" + " lib64exiv2_28-0.28.9-1.mga10.x86_64.rpm" * 3 + " failed: bad signature",
                  "    6/7: urpmi error: unpacking of archive failed", "error: 6/7: urpmi",
                  "    6/7: error", "    6/7: failed", "    6/7: error:", "    6/7: removing failed", "    6/7: aborted",
                  "    6/7: error       " + "#" * 45, "    6/7: urpmi " + "#" * 19,
                  "grub2-install: error: cannot find EFI directory.", "The following packages have bad signatures:",
                  "    $MIRRORLIST: media/core/updates/urpmi-8.137-1.1.mga10.noarch.rpm failed",
                  'medium "Core Updates" is not up-to-date', 'unable to update medium "Core Updates"'],
        "rpm-ostree": ["error: Creating importer: failed to invoke method OpenImage: reading manifest 44 in quay.io/fedora/fedora-kinoite: manifest unknown",
                       "[3/56] Fetching ostree chunk 7ef9932682b330f4496 (70.1 MB)...failed",
                       "in-guest: step: ostree: deployment 7afcf66486b5600eac1bb112d6c054f57b4972189465e60d026c15f6551a4b71 staged, "
                       "in place of 10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6"],
        "abroot": ["in-guest: abroot upgrade failed (1)", "in-guest: ABRoot's abroot.json, and no abroot",
                   "in-guest: step: ABRoot: upgraded the other root; grub.cfg's default is 0, was 1",
                   " ERROR  Failed to pull the image", " INFO  Rolling back the upgrade",
                   'time="2026-11-14T06:53:50Z" level=error msg="reading blob sha256:04b611312aea: unexpected EOF"',
                   "umount: /var/lib/os-prober/mount/: target is busy.", "update-initramfs: failed for /boot/initrd.img-7.3.3+deb14-amd64 with 1.",
                   "Error: committing container for step {Env:[] Command:run Args:[true]}: no space left on device",
                   "STEP 5/5: RUN lpkg --unlock && apt-get install -y foo"],
    }

    def test_a_real_error_is_never_dropped(self):
        for pm, lines in self.REAL_ERRORS.items():
            for x in lines:
                self.assertEqual(len(self.left(pm, x)), 1, (pm, x))

    def test_urpmi_install_line_past_the_cut(self):
        """normalize's 300 characters: a long install line's failure words are cut off with the
        rest, so the line goes; a short one's stay (known-lines.json's urpmi says so)."""
        rpm = " lib64exiv2_28-0.28.9-1.mga10.x86_64.rpm"
        self.assertEqual(self.left("urpmi", "installing" + rpm * 12 + " failed: bad signature"), [])
        self.assertEqual(len(self.left("urpmi", "installing" + rpm * 3 + " failed: bad signature")), 1)
        self.assertEqual(len(self.left("urpmi", "installing" + rpm * 12 + " failed: bad signature\nInstallation failed:")), 1)

    # guix15-bios's GRUB reads the store from the Btrfs @gnu subvolume, so its kernel lines name
    # /@gnu/store, never /gnu/store (its serial.log, every run since 2026-11-19).
    GUIX_BIOS_CMDLINE = ("Command line: BOOT_IMAGE=/@gnu/store/NrrmNsnhNkviNlqibhsrcaNlmdbNaN-linux-libre-N.N.N/bzImage "
                         "root=guixroot gnu.system=/var/guix/profiles/system-N-link gnu.load=/var/guix/profiles/system-N-link/boot "
                         "console=ttyN console=ttySN,NnN")

    def guix_serial_left(self, raw):
        return J.sweep_lines({"serial": raw + "\n"}, J.known_filter(self.known, "guix"), [])

    def test_guix_bios_kernel_lines_under_at_gnu_store_go(self):
        self.assertEqual(self.guix_serial_left(self.GUIX_BIOS_CMDLINE), [])
        self.assertEqual(self.guix_serial_left("[    0.000000] Kernel " + self.GUIX_BIOS_CMDLINE[0].lower()
                                               + self.GUIX_BIOS_CMDLINE[1:]), [])
        # another kernel version and hash, raw as the console prints it
        self.assertEqual(self.guix_serial_left(
            "[    0.000000] Command line: BOOT_IMAGE=/@gnu/store/9rrm4snh1kvi2lqibhsrca7lmdb0a3-linux-libre-6.17.9/bzImage "
            "root=guixroot gnu.system=/var/guix/profiles/system-12-link gnu.load=/var/guix/profiles/system-12-link/boot "
            "console=tty0 console=ttyS0,115200n8"), [])

    def test_guix_at_gnu_store_errors_stay(self):
        for x in ("error: build of `/@gnu/store/abc-linux-libre-6.17.9.drv' failed",
                  "guix system: error: cannot open /@gnu/store/abc-linux-libre-6.17.9/bzImage",
                  "building /@gnu/store/abc-foo.drv failed"):
            self.assertEqual(len(self.guix_serial_left(x)), 1, x)
        # the rule is guix's alone
        self.assertEqual(len(J.sweep_lines({"serial": self.GUIX_BIOS_CMDLINE + "\n"},
                                           J.known_filter(self.known, "apt"), [])), 1)

    # guix gc and downloads name store items, and a package's name can hold an error word
    # (rust-quick-error, guix15 t2v-20261124T0448-74bc): only a word of its own keeps a line judged.
    def test_guix_error_words_in_store_names_go(self):
        for x in ("[1.2 MiB] deleting '/gnu/store/i1zz2iqzp3v4c5li6z7xd8dsckx9-rust-quick-error-2.0.1.tar.gz.drv'",
                  "[12.3 GiB] deleting '/gnu/store/i1zz2iqzp3v4c5li6z7xd8dsckx9-rust-quick-error-2.0.1.tar.gz.drv'",
                  "substituting /gnu/store/i1zz2iqzp3v4c5li6z7xd8dsckx9-rust-quick-error-2.0.1...",
                  "\x1b[K rust-quick-error-2.0.1                      1.0MiB/s 00:00 | 24KiB transferred",
                  "building /gnu/store/i1zz2iqzp3v4c5li6z7xd8dsckx9-rust-error-chain-0.12.4.drv...",
                  "building rust_failed_thing.cannot.Error-1.0..."):
            self.assertEqual(self.left("guix", x), [], x)
            self.assertEqual(self.guix_serial_left(x), [], x)

    def test_guix_real_errors_stay_next_to_store_names(self):
        for x in ("error: build of `/gnu/store/abc-rust-quick-error-2.0.1.drv' failed",
                  "guix system: error: cannot open /gnu/store/abc-linux-libre-6.17.9/bzImage",
                  "build of /gnu/store/abc-rust-quick-error-2.0.1.drv failed",
                  "build of /gnu/store/abc-foo.drv failed.",
                  "cannot build derivation `/gnu/store/abc-rust-quick-error-2.0.1.drv': 3 dependencies couldn't be built",
                  "Error: /gnu/store/abc-foo is missing",
                  "building profile failed...", "building error-chain: Error..."):
            self.assertEqual(len(self.left("guix", x)), 1, x)
            self.assertEqual(len(self.guix_serial_left(x)), 1, x)

    # nix's rules have the same guard: nixos2605 copies /nix/store/<hash>-libgpg-error-1.55.
    def test_nix_error_words_in_store_names_go(self):
        for x in ("copying path '/nix/store/0g1lfp4hr5p6h7lyhd8vrx9v0zzcgfqc-libgpg-error-1.55' from 'https://cache.nixos.org'...",
                  "building '/nix/store/0g1lfp4hr5p6h7lyhd8vrx9v0zzcgfqc-rust-quick-error-2.0.1.drv'...",
                  "copying path '/nix/store/0g1lfp4hr5p6h7lyhd8vrx9v0zzcgfqc-rust-error-chain-0.12.4' from 'https://cache.nixos.org'...",
                  "building '/nix/store/0g1lfp4hr5p6h7lyhd8vrx9v0zzcgfqc-python3.13-failed_thing-cannot.Error-1.0.drv'..."):
            self.assertEqual(self.left("nix", x), [], x)

    def test_nix_real_errors_stay_next_to_store_names(self):
        for x in ("error: builder for '/nix/store/abc-rust-quick-error-2.0.1.drv' failed with exit code 1",
                  "error: Cannot build '/nix/store/abc-foo.drv'.",
                  "building '/nix/store/abc.drv' failed",
                  "error: 1 dependencies of derivation '/nix/store/abc-quick-error.drv' failed to build",
                  "copying path '/nix/store/abc-libgpg-error-1.55' from 'https://cache.nixos.org' failed",
                  "building '/nix/store/abc-error-chain.drv' failed.",
                  "Error: /nix/store/abc-foo is missing"):
            self.assertEqual(len(self.left("nix", x)), 1, x)

    # in-guest.sh's retry loops (2026-11-20): a try tried again is one line, its retry line and
    # the line that made it one; the try's own lines never reach the log.
    RETRY_LINES = {
        "apt": ["in-guest: a download failed: apt-get again in 30 s (1 of 10): E: Failed to fetch "
                "https://ppa.launchpadcontent.net/x/y/ubuntu/pool/main/y.deb  503  Service Unavailable [IP: 1.2.3.4 443]",
                "in-guest: another apt holds apt's lock: apt-get again in 30 s (2 of 10): E: Could not get lock "
                "/var/lib/apt/lists/lock. It is held by process 2213 (apt-get)",
                "in-guest: flatpak update failed: again in 30 s (3 of 10): error: While pulling runtime/io.elementary.Platform/"
                "x86_64/8.2 from remote appcenter: Curl error: Timeout was reached",
                "in-guest: the snap store didn't answer: snap refresh again in 30 s (1 of 10): - Download snap \"hwctl\" (131) "
                "from channel \"latest/stable\" (Get \"https://api.snapcraft.io/api/v1/snaps/download/x_131.snap\": "
                "read: connection reset by peer)"],
        "pacman": ["in-guest: a download failed: pacman again in 30 s (1 of 10): error: failed retrieving file "
                   "'breeze-6.8.3-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : The requested URL returned error: 404"],
        "rpm-ostree": ["in-guest: a download failed: rpm-ostree again in 30 s (1 of 10): error: Importing: Unencapsulating "
                       "base: Reading large regfile: unexpected end of file"],
        "xbps": ["in-guest: a download failed: xbps-install again in 30 s (1 of 10): ERROR: [trans] failed to download "
                 "`gawk-5.4.2_1' package from `https://repo-default.voidlinux.org/current': Input/output error"],
        "guix": ["in-guest: a download failed: guix pull again in 60 s (1 of 20): guix pull: error: Git error: SSL error: syscall failure: ",
                 "in-guest: a download failed: guix system again in 60 s (4 of 20): substitution of "
                 "/gnu/store/0123abcd-linux-libre-6.17.12 failed"],
        "dragonfly": ["in-guest: a download failed: pkg upgrade again in 60 s (1 of 10): pkg: An error occurred while fetching package",
                      "in-guest: git ls-remote https://github.com/DragonFlyBSD/DragonFlyBSD.git failed: again in 30 s (1 of 10): "
                      "fatal: unable to access 'https://github.com/DragonFlyBSD/DragonFlyBSD.git/': Could not resolve host: github.com",
                      "in-guest: the shallow clone of https://github.com/DragonFlyBSD/DragonFlyBSD.git failed: again in 60 s (2 of 5): "
                      "fatal: early EOF"],
        "portage": ["in-guest: emerge --sync failed: again in 60 s (1 of 4): !!! Manifest mismatch for metadata/Manifest.gz",
                    "in-guest: the binhost's index wasn't fetched: again in 60 s (1 of 9): !!! [gentoo] Error fetching binhost package info"],
        "snap": ["in-guest: the snap store didn't answer: snap refresh --list again in 30 s (1 of 10): - Monitoring snaps "
                 "(Post \"https://api.snapcraft.io/v2/snaps/refresh\": net/http: request canceled)"],
        "ips": ["in-guest: pkg update couldn't reach a publisher's repository (try 1 of 10): WARNING: Errors were encountered "
                "when attempting to retrieve package",
                "in-guest: pkg refresh --full failed (try 2 of 10): Unable to contact valid package repository: "
                "https://pkg.openindiana.org/hipster/",
                "in-guest: pkg refresh --full couldn't reach a publisher's repository (try 3 of 10): Framework stall:"],
    }

    def test_in_guest_retry_lines_go_for_their_guests(self):
        """Each retry line goes for its own package manager's guests only; the summary-less old
        form, the giving-up lines and the try's own error lines stay."""
        for pm, lines in self.RETRY_LINES.items():
            for x in lines:
                self.assertEqual(self.left(pm, x), [], (pm, x))
                for other in ("apt", "pacman", "ips") if pm != "apt" else ("pacman", "ips"):
                    if other != pm:
                        self.assertEqual(len(self.left(other, x)), 1, (other, x))
        for pm, x in (("apt", "in-guest: a download failed: apt-get again in 30 s (1 of 10)"),
                      ("apt", "in-guest: flatpak update failed"), ("apt", "in-guest: snap refresh failed"),
                      ("pacman", "error: failed retrieving file 'x.pkg.tar.zst' from m : The requested URL returned error: 404"),
                      ("portage", "!!! Manifest mismatch for metadata/Manifest.gz"),
                      ("ips", "in-guest: a publisher's repository can't be reached"), ("ips", "in-guest: pkg update failed (1)"),
                      ("snap", "in-guest: snap refresh --no-wait failed"),
                      ("dragonfly", "in-guest: git ls-remote https://github.com/DragonFlyBSD/DragonFlyBSD.git refs/tags/v6.4.2^{} kept failing")):
            self.assertEqual(len(self.left(pm, x)), 1, (pm, x))

    # Kernel lines of the guix guests' last init moments (their serial logs, t2v-20261118T2038-21eb).
    GUIX_KERNEL = ["PM:   Magic number: 2:195:652", "PM:   hash matches drivers/base/power/main.c:1424", "pci 0000:00:1f.3: hash matches",
                   "clk: Disabling unused clocks", "evm: HMAC attrs: 0x1",
                   "Freeing unused kernel image (initmem) memory: 4308K", "Run /init as init process",
                   "sr 1:0:0:0: Attached scsi generic sg0 type 5", "ata2: found unknown device (class 0)",
                   "init[1]: segfault at 3fff00 ip 00000000004d5593 sp 00007ffca7250cf0 error 4 in guile[d5593,401000+202000] "
                   "likely on CPU 1 (core 1, socket 0)",
                   "Code: 8b 05 71 01 35 00 48 83 c4 28 c3 0f 1f 40 00 48 8b 05 61 01 35 00 48 2d 00 01 00 00 48 89 05 54 01 35 00 48 8b 05 "
                   "4d 01 35 00 <0f> b6 38 e8 65 a5 ff ff 48 8b 44 24 08 48 8b 15 39 01 35 00 48 05"]

    @staticmethod
    def fifo_cuts(msg, kernel, cuts):
        """The console as the 16550 leaves it: MSG's line in 16-byte FIFO loads, a timestamped KERNEL
        line written at each load boundary in CUTS (the multiples of 16 inside it)."""
        out, at = "", 0
        for c in sorted(cuts):
            out += msg[at:c] + f"[    0.905318] {kernel}\r\n"
            at = c
        return out + msg[at:] + "\r\n"

    def test_guix_gc_warnings_go_however_the_fifo_cuts_them(self):
        """Every way the FIFO can cut each GC warning, with any kernel line between the pieces, is
        dropped; with an error line between them, that glued-on line alone stays."""
        import itertools
        for msg in ("GC Warning: pthread_getattr_np or pthread_attr_getstack failed for main thread", "GC Warning: Could not open /proc/stat"):
            bounds = range(16, len(msg), 16)
            for n in range(len(bounds) + 1):
                for cuts in itertools.combinations(bounds, n):
                    for k in self.GUIX_KERNEL:
                        raw = self.fifo_cuts(msg, k, cuts)
                        self.assertEqual(self.left("guix", raw), [], (msg, cuts, k))
                    for bad in ("BUG: kernel NULL pointer dereference, address: 0000000000000000",
                                "EXT4-fs error (device vda2): ext4_lookup:1859: inode #2: comm init: bad extra_isize 1",
                                "systemd-udevd[123]: segfault at 0 ip 00007f0000001234 sp 00007ffe9695bbf0 error 4 in libc.so.6[7f0000000000+28000]"):
                        if cuts:
                            self.assertEqual(len(self.left("guix", self.fifo_cuts(msg, bad, cuts[:1]))), 1, (msg, cuts, bad))

    def test_a_wrapped_package_list_goes_with_its_header(self):
        raw = "The following packages will be upgraded:\n  base-files bash\n  busybox dpkg\n1 upgraded, 0 newly installed\n  indented after the list\n"
        self.assertEqual([x["line"] for x in self.left("apt", raw)], ["indented after the list"])

    def test_an_unmet_list_stays(self):
        raw = "The following packages have unmet dependencies:\n libfoo : Depends: bar but it is not installable\n"
        self.assertEqual(len(self.left("apt", raw)), 2)

    def test_rpm_ostrees_package_lists_go(self):
        raw = ("Upgraded:\n  7zip 26.04-1.fc44 -> 26.04-1.fc45\n  NetworkManager 1:1.56.1-2.fc44 -> 1:1.58.1-3.fc45\n"
               "Removed:\n  foo-1.0-1.fc44.x86_64\nAdded:\n  bar-2.0-1.fc45.x86_64\n")
        self.assertEqual(self.left("rpm-ostree", raw), [])

    def test_pkgs_list_too(self):
        raw = "Installed packages to be UPGRADED:\n\tcurl: 8.14 -> 8.15 [FreeBSD]\n\tzstd: 1.5.6 -> 1.5.7 [FreeBSD]\n"
        self.assertEqual(self.left("freebsd", raw), [])

    def test_the_run_folders_boot_line_goes(self):
        self.assertEqual(self.left("apt", "12:00:01 boot: SSH_PORT=40123 RAM_DIR=/mnt/bko-ram/vm-update.g/.vm-update-run.xyz /home/m/c/ab12/testvm/vm-run --ram --keep g.qcow2"), [])


class NewestKernel(unittest.TestCase):
    def k(self, rule, body):
        return J.newest_kernel_lines(body.splitlines(), rule, sec(("cmd beadm-after", body)))

    def test_gentoo_is_debians_rule(self):
        self.assertEqual(self.k("K-gentoo", "running 6.18.63-gentoo-dist-bin\ninstalled 6.18.63-gentoo-dist-bin"), [])
        self.assertEqual(self.k("K-gentoo", "running 6.18.63-gentoo-dist-bin\ninstalled 6.18.63-gentoo-dist-bin\ninstalled 6.18.64-gentoo-dist-bin"),
                         [J.NOT_NEWEST])
        self.assertEqual(self.k("K-gentoo", "running 6.18.63-gentoo-dist-bin\ninstalled 6.18.64-gentoo-dist-bin"), [J.NO_MODULES])

    def test_anduinos_is_debians_rule(self):
        self.assertEqual(self.k("K-anduinos", "running 7.0.0-43-generic\ninstalled 7.0.0-38-generic\ninstalled 7.0.0-43-generic"), [])
        self.assertEqual(self.k("K-anduinos", "running 7.0.0-38-generic\ninstalled 7.0.0-38-generic\ninstalled 7.0.0-43-generic"),
                         [J.NOT_NEWEST])
        self.assertEqual(self.k("K-anduinos", "running 7.0.0-38-generic\ninstalled 7.0.0-43-generic"), [J.NO_MODULES])

    def test_mga_is_debians_rule(self):
        two = "installed 6.18.35-desktop-1.mga10\ninstalled 6.18.60-desktop-1.mga10"
        self.assertEqual(self.k("K-mga", "running 6.18.60-desktop-1.mga10\n" + two), [])
        self.assertEqual(self.k("K-mga", "running 6.18.35-desktop-1.mga10\n" + two), [J.NOT_NEWEST])
        self.assertEqual(self.k("K-mga", "running 6.18.10-desktop-1.mga10\n" + two), [J.NO_MODULES])

    def test_sdbu_is_debians_rule(self):
        self.assertEqual(self.k("K-sdbu", "running 7.3.4-1-default\ninstalled 7.3.4-1-default"), [])
        self.assertEqual(self.k("K-sdbu", "running 7.3.3-1-default\ninstalled 7.3.3-1-default\ninstalled 7.3.4-1-default"),
                         [J.NOT_NEWEST])

    def test_pika_is_debians_rule(self):
        self.assertEqual(self.k("K-pika", "running 7.3.3-pikaos\ninstalled 7.1.8-pikaos\ninstalled 7.3.3-pikaos"), [])
        self.assertEqual(self.k("K-pika", "running 7.1.8-pikaos\ninstalled 7.1.8-pikaos\ninstalled 7.3.3-pikaos"), [J.NOT_NEWEST])
        self.assertEqual(self.k("K-pika", "running 7.1.8-pikaos\ninstalled 7.3.3-pikaos"), [J.NO_MODULES])

    def test_abroot_the_default_root_must_boot(self):
        body = "running 7.3.3+deb14-amd64\ninstalled 7.3.3+deb14-amd64\npresent vos-b\ndefault vos-b"
        self.assertEqual(self.k("K-abroot", body), [])
        # an upgrade swapped grub.cfg, and the old root booted all the same
        self.assertEqual(self.k("K-abroot", body.replace("default vos-b", "default vos-a")), [J.ABROOT_NOT_DEFAULT])
        self.assertEqual(self.k("K-abroot", body.replace("installed 7.3.3", "installed 7.3.4")), [J.NO_MODULES])
        self.assertEqual(self.k("K-abroot", body.replace("\ndefault vos-b", "")),
                         ["kernel unverified: no present or default root"])

    def test_pve_is_debians_rule(self):
        self.assertEqual(self.k("K-pve", "running 7.0.14-28-pve\ninstalled 7.0.14-28-pve\ninstalled 7.0.2-6-pve"), [])
        self.assertEqual(self.k("K-pve", "running 7.0.2-6-pve\ninstalled 7.0.14-28-pve\ninstalled 7.0.2-6-pve"),
                         [J.NOT_NEWEST])

    def test_version_sort(self):
        self.assertEqual(self.k("K-deb", RUN), [])
        self.assertEqual(self.k("K-deb", "running 6.1.0-9-amd64\ninstalled 6.1.0-54-amd64\ninstalled 6.1.0-9-amd64"), [J.NOT_NEWEST])
        self.assertEqual(self.k("K-fed", "running 7.0.4\ninstalled 7.0.4\ninstalled 6.17.1"), [])

    def test_ostree_running_against_installed_says_nothing(self):
        # /usr/lib/modules is the booted deployment's alone: the rule is which deployment booted
        body = "running 7.3.3-200.fc44.x86_64\ninstalled 7.3.3-200.fc44.x86_64\nbooted ab12.0\ndefault ab12.0"
        self.assertEqual(self.k("K-ostree", body), [])
        self.assertEqual(self.k("K-ostree", body.replace("booted ab12.0", "booted cd34.1")), [J.OSTREE_NOT_DEFAULT])
        self.assertEqual(self.k("K-ostree", "running 7.3.3\ninstalled 7.3.3\nbooted ab12.0"),
                         ["kernel unverified: rpm-ostree status gave no booted or default deployment"])
        self.assertEqual(self.k("K-ostree", "running 7.3.3\ninstalled 7.2.9\nbooted ab12.0\ndefault ab12.0"), [J.NO_MODULES])

    def test_ostree_same_commit_pair_tells_by_serial(self):
        # kinoite44's fresh pair: one commit, two serials; booting .1 when .0 is the default is a finding
        self.assertEqual(self.k("K-ostree", "running 7.3.3\ninstalled 7.3.3\nbooted ab12.1\ndefault ab12.0"),
                         [J.OSTREE_NOT_DEFAULT])

    def test_ostree_the_staged_deployment_must_boot(self):
        steps = ["ostree: deployment ef56 staged, in place of ab12"]
        run = "running 7.3.3\ninstalled 7.3.3\n"
        k = lambda body: J.newest_kernel_lines((run + body).splitlines(), "K-ostree", None, steps)
        self.assertEqual(k("booted ef56.0\ndefault ef56.0"), [])
        # ostree-finalize-staged never wrote it: the old one is still the default and boots
        self.assertEqual(k("booted ab12.1\ndefault ab12.1"), [J.OSTREE_NOT_STAGED])
        # it was written, but the rollback booted
        self.assertEqual(k("booted ab12.1\ndefault ef56.0"), [J.OSTREE_NOT_DEFAULT, J.OSTREE_NOT_STAGED])
        # other steps say nothing about the deployment
        self.assertEqual(J.newest_kernel_lines((run + "booted ab12.1\ndefault ab12.1").splitlines(), "K-ostree", None,
                                               ["purging casper"]), [])

    def test_ostree_grubenv_keys(self):
        body = "running 7.3.3\ninstalled 7.3.3\nbooted ab12.0\ndefault ab12.0\n"
        self.assertEqual(self.k("K-ostree", body + "grubenv-key default"), [J.GRUBENV_KEY["default"]])
        self.assertEqual(self.k("K-ostree", body + "grubenv-key next_entry\ngrubenv-key default"),
                         [J.GRUBENV_KEY["default"], J.GRUBENV_KEY["next_entry"]])

    def test_ostree_after_an_update_where_the_old_deployment_booted(self):
        # The round B7's K-fed passed: the pre-update reading is clean, the update staged ef56, and the
        # reboot came up in the old deployment.  The line is new, so the merge gate blocks it.
        c = checks(source="S-none", loader="L-bls", kernel="K-ostree")
        before = reading("init systemd\nstate running", kernel="running 7.3.3\ninstalled 7.3.3\nbooted ab12.1\ndefault ab12.1",
                         mounts=MI_OK)
        steps = ["ostree: deployment ef56 staged, in place of ab12"]
        r = J.judge_after(before, before, c, steps=steps)
        self.assertEqual(r["after:newest-kernel"].v, "FAIL")
        self.assertEqual(r["after:newest-kernel"].new, [J.OSTREE_NOT_STAGED])
        ok, why, new = J.merge_gate(before, before, c, steps=steps)
        self.assertFalse(ok)
        self.assertEqual(new, ["after:newest-kernel: " + J.OSTREE_NOT_STAGED])
        # a probe (one reading) has no update to judge against
        self.assertEqual(J.judge_after(None, before, c)["after:newest-kernel"].v, "PASS")
        self.assertTrue(J.merge_gate(before, before, c)[0])

    def test_match_forms(self):
        for rule in ("K-pac", "K-apk", "K-nix", "K-obsd", "K-nbsd", "K-dfly", "K-alpbsd"):
            self.assertEqual(self.k(rule, "match yes"), [], rule)
            self.assertEqual(self.k(rule, "match no"), [J.NOT_NEWEST], rule)

    def test_freebsd(self):
        self.assertEqual(self.k("K-fbsd", "k 15.1-RELEASE-p3\nr 15.1-RELEASE-p3"), [])
        self.assertEqual(self.k("K-fbsd", "k 15.1-RELEASE-p4\nr 15.1-RELEASE-p3"), [J.NOT_NEWEST])

    def test_illumos(self):
        self.assertEqual(self.k("K-ill", "a;u;;;1;static;100\nb;u;NR;/;1;static;200"), [])
        self.assertEqual(self.k("K-ill", "a;u;NR;/;1;static;100\nb;u;;;1;static;200"), [J.NOT_NEWEST])

    def test_illumos_pkg_backup_be_is_not_the_newest(self):
        # omnios58 after an in-place pkg update (t2v-20261117T1639-dc6b): pkg's backup clone is
        # the newest BE, the updated one still boots
        after = ("omnios-r151058;7475;;;5910528;static;1777073663\nomnios-r151058y;e6a6;NR;/;1684905984;static;1793664459\n"
                 "omnios-r151058y-backup-1;a11f;;;294912;static;1794937376")
        self.assertEqual(self.k("K-ill", after), [])
        self.assertEqual(ld("L-ill", sec(("cmd beadm", after))).v, "PASS")
        # a BE merely named so, with no BE it would back up, is a BE like any other
        other = "a;u;NR;/;1;static;100\nz-backup-1;u;;;1;static;200"
        self.assertEqual(self.k("K-ill", other), [J.NOT_NEWEST])
        # nor does a backup hide a newer real BE that isn't booted
        newer = after + "\nomnios-r151060;b0b0;;;1;static;1794937999"
        self.assertEqual(self.k("K-ill", newer), [J.NOT_NEWEST])

    def test_unverified_is_a_line_not_a_pass(self):
        self.assertEqual(self.k("K-nbsd", "unverified can't read /netbsd"), ["kernel unverified: can't read /netbsd"])

    def test_the_version_doesnt_decide_the_line(self):
        a = J.newest_kernel_lines("running 6.1.0-9\ninstalled 6.1.0-54\ninstalled 6.1.0-9".splitlines(), "K-deb")
        b = J.newest_kernel_lines("running 6.1.0-54\ninstalled 6.1.0-55\ninstalled 6.1.0-54".splitlines(), "K-deb")
        self.assertEqual(a, b)   # standing is by line


class Uki(unittest.TestCase):
    """K-uki (kde-linux.md K4, shared with gnome-os.md): systemd-sysupdate's versions, each an OS image
    (a file or a partition) and a UKI on the ESP.  The shell blocks run on a fake tree."""

    @staticmethod
    def ver(v, uki="kde-linux_%s.efi", image="/system/kde-linux_%s.erofs", typ="regular-file", more=(), **kw):
        contents = [{"type": "regular-file", "path": p} for p in more]
        if image:
            contents.append({"type": typ, "path": image % v if "%s" in image else image})
        if uki:
            contents.append({"type": "regular-file", "path": "/boot/EFI/Linux/" + (uki % v if "%s" in uki else uki)})
        return "version " + json.dumps({"version": v, "installed": True, "partial": False, "pending": False, "contents": contents, **kw}, separators=(",", ":"))

    def img(self, *lines, **kw):
        c = checks(kernel="K-uki")
        c.update(kw)
        return J.judge_image(sec(("cmd kernels", "\n".join(lines))), c, POLICY, 1)["image:kernels"]

    def test_image(self):
        one = ("uki kde-linux_2.efi 2", self.ver("2", more=["/system/kde-linux_2.erofs.caibx"]))
        ok = self.img(*one)
        self.assertEqual((ok.v, ok.why), ("PASS", "1 UKI, each with its image"))     # one version only: an update cleared the other
        old = ("uki kde-linux_1.efi 1", self.ver("1", incomplete=True))              # the installer's, with no .caibx
        self.assertEqual((self.img(*one, *old).v, self.img(*one, *old).why), ("PASS", "2 UKIs, each with its image"))
        counted = ("uki kde-linux_3+2-0.efi 3", self.ver("3", uki="kde-linux_3+2-0.efi"))
        self.assertEqual(self.img(*one, *counted).v, "PASS")
        self.assertEqual(self.img(*one, *old, *counted).lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.img(*one, *old, *counted, kernels_max=3).v, "PASS")
        self.assertEqual(J.KERNELS_MAX["K-uki"], 2)

    @staticmethod
    def gver(v, parts=(("usr-verity", "DM_verity_hash"), ("usr", "erofs")), uki="gnomeos_%s.efi", **kw):
        """GNOME OS's version V: its partitions (the usr-verity and usr transfers'), each named by a
        by-partuuid path that says nothing of what it is, and the UKI.  Returns the version line and
        the collector's "part TYPE PATH" for each (TYPE None: no part line)."""
        paths = [("/dev/disk/by-partuuid/" + hashlib.md5(f"{v}/{i}/{n}".encode()).hexdigest(), typ)
                 for i, (n, typ) in enumerate(parts)]
        contents = [{"type": "partition", "path": p} for p, _ in paths]
        if uki:
            contents.append({"type": "regular-file", "path": "/efi/EFI/Linux/" + uki % v})
        line = "version " + json.dumps({"version": v, "installed": True, "partial": False, "pending": False,
                                         "contents": contents, **kw}, separators=(",", ":"))
        return (line, *(f"part {typ} {p}" for p, typ in paths if typ is not None))

    def test_image_partitions(self):
        """GNOME OS: the version's image is its usr partition with its usr-verity, whatever their paths."""
        g = ("uki gnomeos_51.2.efi 51.2", *self.gver("51.2"))
        ok = self.img(*g)
        self.assertEqual((ok.v, ok.why), ("PASS", "1 UKI, each with its image"))      # a single-version guest
        both = ("uki gnomeos_51.1.efi 51.1", *self.gver("51.1", parts=(("usr", "erofs"), ("usr-verity", "DM_verity_hash"))))
        self.assertEqual((self.img(*g, *both).v, self.img(*g, *both).why), ("PASS", "2 UKIs, each with its image"))

    def test_image_partitions_half_a_pair(self):
        """A verity hash partition isn't an OS image, nor a usr partition without its verity."""
        verity, usr = ("usr-verity", "DM_verity_hash"), ("usr", "erofs")
        for parts in ((verity,), (usr,), (verity, verity), (verity, ("usr", "-")), (verity, ("usr", None)), ()):
            one = ("uki gnomeos_51.2.efi 51.2", *self.gver("51.2", parts=parts))
            self.assertEqual(self.img(*one).lines, [J.UKI_NO_IMAGE], parts)               # a single-version guest
            two = (*one, "uki gnomeos_51.1.efi 51.1", *self.gver("51.1"))
            self.assertEqual(self.img(*two).lines, [J.UKI_NO_IMAGE], parts)               # the other version whole
        # the part lines go by path: one version's usr doesn't make up for another's
        a, b = self.gver("51.2", parts=(verity,)), self.gver("51.1")
        self.assertEqual(self.img("uki gnomeos_51.2.efi 51.2", "uki gnomeos_51.1.efi 51.1", a[0], b[0], *a[1:], *b[1:]).lines,
                         [J.UKI_NO_IMAGE])

    def test_image_failures(self):
        one = ("uki kde-linux_2.efi 2", self.ver("2"))
        self.assertEqual(self.img(*one, "uki kde-linux_1.efi 1").lines, [J.UKI_STRAY])
        self.assertEqual(self.img("uki kde-linux_2.efi 1", self.ver("2")).lines, [J.UKI_OSREL])
        self.assertEqual(self.img("uki kde-linux_2.efi -", self.ver("2")).lines, [J.UKI_OSREL])
        self.assertEqual(self.img(*one, self.ver("1", uki=None)).lines, [J.UKI_MISSING])
        noimg = self.ver("2", image=None, more=["/system/kde-linux_2.erofs.caibx", "/var/lib/extensions/x_2.raw"])
        self.assertEqual(self.img(one[0], noimg).lines, [J.UKI_NO_IMAGE])
        # the download a cut-off update leaves (202612030254's, seen on kdelinux 2026-12-03)
        part = self.ver("3", uki=None, image="/system/.sysupdate.partial.kde-linux_3.erofs", partial=True, pending=True)
        self.assertEqual(self.img(*one, part).lines, [J.UKI_UNFINISHED])
        self.assertEqual(self.img("version {}", "uki a.efi 1").lines, ["kernel unverified: systemd-sysupdate listed no versions or contents"])
        self.assertEqual(self.img("uki a.efi 1", "version ").v, "FAIL")
        self.assertEqual(self.img(self.ver("2")).lines, ["no kernel found"])
        self.assertEqual(self.img("").v, "FAIL")

    def after(self, *lines):
        return J.newest_kernel_lines(list(lines), "K-uki")

    def test_known_lines(self):
        """known-lines.json's sysupdate section, against kdelinux's own update.log (vm-update --try, 2026-12-03)."""
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            known = J.known_filter(json.load(f), "sysupdate")
        def left(x):
            return J.sweep_lines({"update": x + "\n"}, known, [])
        for x in ("host@202612030254: \\ Installing", "host@202612030254: \u2713 Done", "in-guest: sysupdate: newest 202612030254",
                  "in-guest: sysupdate: nothing newer than 51.2, nothing changed",
                  "in-guest: updatectl update failed (1): again in 60 s (1 of 2): host@202612030254: \u2717 Invalid argument",
                  "in-guest: kde-linux-sysupdated stopped for this boot: full downloads"):
            self.assertTrue(any(p.search(J.normalize(x)) for p in known), x)
            self.assertEqual(left(x), [], x)
        for x in ("host@202612030254: \u2717 Invalid argument", "in-guest: updatectl update failed (1)",
                  "in-guest: updatectl vacuum failed (1): x",
                  "Dec 03 07:31:05 kdelinux systemd-sysupdated[932]: Job 1 failed with bus error, ignoring callback: Structure needs cleaning"):
            self.assertFalse(any(p.search(J.normalize(x)) for p in known), x)

    def test_after(self):
        base = ["running 7.2.11-arch1-1", "installed 202612030254", "installed 202611270255", "uki-of-202611270255 kde-linux_202611270255.efi"]
        good = base + ["booted 202612030254", "uki-of-202612030254 kde-linux_202612030254.efi"]
        self.assertEqual(self.after(*good), [])
        self.assertEqual(self.after(*good[:-1], "uki-of-202612030254 kde-linux_202612030254+1-1.efi"), [J.UKI_UNBLESSED])
        self.assertEqual(self.after(*good[:-1]), [J.UKI_MISSING])
        self.assertEqual(self.after(*base, "booted 202611270255"), [J.UKI_NOT_NEWEST])
        self.assertEqual(self.after("booted 2", "installed 2", "unfinished 3", "uki-of-2 a_2.efi"), [J.UKI_UNFINISHED])
        self.assertEqual(self.after("installed 2"), ["kernel unverified: no booted or installed version listed"])
        # versions are compared, not their order or text (GNOME OS's are dotted)
        self.assertEqual(self.after("booted 51.10", "installed 51.9", "installed 51.10", "uki-of-51.10 gnomeos_51.10.efi"), [])

    def test_uki_entries_are_systemd_boots(self):
        entries = "kde-linux_202611240254.efi\nkde-linux_202612030254+2-0.efi"
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", entries))).v, "PASS")
        conf = ("file /efi/loader/loader.conf", "default kde-linux_*.efi")
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", entries), conf)).v, "PASS")
        bad = ("file /efi/loader/loader.conf", "default gnomeos_*")
        self.assertEqual(ld("L-sd", sec(("cmd sd-entries", entries), bad)).lines, ["loader.conf's default matches no entry"])

    # --- the shell blocks, on a fake tree: /boot (the ESP) and a stub systemd-sysupdate -----------

    def run_block(self, script, start, end, vs=("2", "1"), versions=None, path=None):
        with tempfile.TemporaryDirectory() as d:
            esp = os.path.join(d, "boot/EFI/Linux")
            os.makedirs(os.path.join(esp, "kde-linux_0.efi.extra.d"))     # a removed version's leftover
            for v in vs:
                with open(os.path.join(esp, f"kde-linux_{v}.efi"), "wb") as f:
                    f.write(b"MZ\0\0\xff\nID=kde-linux\nIMAGE_VERSION=\"%s\"\nX=y\n\0\0\xfe" % v.encode())
            with open(os.path.join(d, "os-release"), "w", encoding="utf-8") as f:
                f.write("IMAGE_VERSION=2\n")
            su = os.path.join(d, "su")
            with open(su, "w", encoding="utf-8") as f:
                f.write("#!/bin/sh\necho note >&2\ncase $4 in\n"
                        "'') echo '{\"current+pending\":\"3\",\"all\":[\"3\",\"2\",\"1\"]}' ;;\n"
                        "3) echo '{\"version\":\"3\",\"installed\":true,\"partial\":true,\"pending\":true,\"contents\":[]}' ;;\n"
                        + "".join(f"{v}) echo '{(versions or {}).get(v) or self.ver(v)[8:]}' ;;\n" for v in "21") + "esac\n")
            os.chmod(su, 0o755)
            with open(os.path.join(REPO, "testvm/test2/guest", script), encoding="utf-8") as f:
                text = f.read()
            block = text[text.index(start):]
            block = block[:block.index(end, len(start))]
            block = (block.replace("/usr/lib/systemd/systemd-sysupdate", su).replace("/etc/os-release", d + "/os-release")
                     .replace("/boot/efi /efi /boot", f"{d}/boot/efi {d}/efi {d}/boot"))
            code = "has_rule() { return 0; }\nr=7.2.11\n" + block.lstrip().removeprefix("el") + "\nfi\n"
            env = dict(os.environ, PATH=path + os.pathsep + os.environ["PATH"]) if path else None
            return subprocess.run(["sh", "-c", code], capture_output=True, text=True, check=True, env=env).stdout.splitlines()

    def test_check_image_block(self):
        out = self.run_block("check-image.sh", "    if has_rule K-uki; then\n        for d in /boot/efi /efi /boot; do\n            [ -d \"$d/EFI/Linux\" ] || continue\n            for f in \"$d\"/EFI/Linux/*.efi; do\n                [ -f", "\n    fi\n")
        self.assertEqual(out[:2], ["uki kde-linux_1.efi 1", "uki kde-linux_2.efi 2"])
        self.assertEqual([x.split(None, 1)[0] for x in out[2:]], ["version"] * 3)
        self.assertEqual(self.img(*out).lines, [J.UKI_UNFINISHED])
        self.assertEqual(self.img(*out[:2], *out[3:]).v, "PASS")

    def test_check_image_block_partitions(self):
        """GNOME OS's versions: a "part TYPE PATH" line for each partition, TYPE blkid's (a stub here)."""
        start = "    if has_rule K-uki; then\n        for d in /boot/efi /efi /boot; do\n            [ -d \"$d/EFI/Linux\" ] || continue\n            for f in \"$d\"/EFI/Linux/*.efi; do\n                [ -f"
        two = self.gver("2", uki="kde-linux_%s.efi")
        one = self.gver("1", uki="kde-linux_%s.efi", parts=(("usr-verity", "DM_verity_hash"), ("usr", "-")))
        types = {x.split()[2]: x.split()[1] for x in two[1:] + one[1:] if x.split()[1] != "-"}
        with tempfile.TemporaryDirectory() as b:
            with open(os.path.join(b, "blkid"), "w", encoding="utf-8") as f:     # blkid -p -o value -s TYPE PATH
                f.write("#!/bin/sh\ncase $6 in\n" + "".join(f"{p}) echo {t} ;;\n" for p, t in types.items()) + "*) exit 2 ;;\nesac\n")
            with open(os.path.join(b, "lsblk"), "w", encoding="utf-8") as f:     # an empty partition: no FSTYPE
                f.write("#!/bin/sh\necho\n")
            for x in ("blkid", "lsblk"):
                os.chmod(os.path.join(b, x), 0o755)
            out = self.run_block("check-image.sh", start, "\n    fi\n", versions={"2": two[0][8:], "1": one[0][8:]}, path=b)
        self.assertEqual([x for x in out if x.startswith("part ")], [*two[1:], *one[1:]])
        done = [x for x in out if not x.startswith('version {"version":"3"')]
        self.assertEqual(self.img(*done).lines, [J.UKI_NO_IMAGE])                          # 1: its usr holds nothing
        self.assertEqual(self.img(*[x.replace("part - ", "part erofs ") for x in done]).v, "PASS")

    def test_check_after_block(self):
        out = self.run_block("check-after.sh", "    elif has_rule K-uki; then", "\n    elif ")
        self.assertEqual(out, ["running 7.2.11", "booted 2", "unfinished 3", "installed 2", "installed 1",
                               "uki-of-1 kde-linux_1.efi", "uki-of-2 kde-linux_2.efi"])
        self.assertEqual(self.after(*out), [J.UKI_UNFINISHED])


class SnapCore(unittest.TestCase):
    """Ubuntu Core (ubuntu-core.md U4): K-snapcore.  The kernels are modeenv's current_kernels,
    each with its kernel.efi on ubuntu-boot, which EFI/ubuntu/kernel.efi links to (UC24's run
    grubenv has no snap_kernel: U2/U3).  The shell blocks run on a fake tree."""

    K = "pc-kernel_3908.snap"

    def img(self, listing, **kw):
        c = checks(kernel="K-snapcore")
        c.update(kw)
        return J.judge_image(sec(("cmd kernels", listing)), c, POLICY, 1)["image:kernels"]

    def test_image_kernels(self):
        ok = self.img(f"kernel {self.K}\nlink {self.K}")
        self.assertEqual((ok.v, ok.why), ("PASS", "1 kernel"))
        trial = self.img(f"kernel pc-kernel_1803.snap\nkernel {self.K}\nlink pc-kernel_1803.snap")
        self.assertEqual(trial.v, "PASS")
        bad = self.img(f"kernel {self.K} no-kernel-efi\nlink none")
        self.assertEqual((bad.v, bad.lines), ("FAIL", [J.SNAPCORE_NO_EFI, J.SNAPCORE_LINK]))
        other = self.img(f"kernel {self.K}\nlink pc-kernel_1803.snap")
        self.assertEqual(other.lines, [J.SNAPCORE_LINK])
        three = "\n".join(f"kernel pc-kernel_{i}.snap" for i in range(3)) + "\nlink pc-kernel_0.snap"
        self.assertEqual(self.img(three).lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.img(three, kernels_max=3).v, "PASS")
        self.assertEqual(self.img("link none").lines, ["no kernel found"])
        self.assertEqual(self.img("").v, "FAIL")
        # (its limit is its own: K-snapcore isn't one of KERNELS_MAX's, whose test feeds bare names)
        self.assertNotIn("K-snapcore", J.KERNELS_MAX)

    def after(self, body):
        return J.newest_kernel_lines(body.splitlines(), "K-snapcore")

    def test_after_the_booted_kernel_is_the_current_one(self):
        body = f"running 6.8.0-149-generic\ninstalled {self.K}\nbooted {self.K}\nlink {self.K}\nstatus -"
        self.assertEqual(self.after(body), [])
        self.assertEqual(self.after(body.replace(f"booted {self.K}", "booted pc-kernel_1803.snap")),
                         [J.SNAPCORE_NOT_CURRENT])
        self.assertEqual(self.after(body.replace(f"link {self.K}", "link pc-kernel_1803.snap")), [J.SNAPCORE_LINK])
        self.assertEqual(self.after(body.replace("status -", "status try")), [J.SNAPCORE_TRYING])
        self.assertEqual(self.after(body.replace(f"installed {self.K}", f"installed pc-kernel_1803.snap\ninstalled {self.K}")),
                         [J.SNAPCORE_TRYING])
        self.assertEqual(self.after(body.replace(f"\nbooted {self.K}", "")),
                         ["kernel unverified: no current or booted kernel snap listed"])
        # judged through after_lines, as GuestTest2 does
        c = checks(kernel="K-snapcore")
        self.assertEqual(J.after_lines(sec(("cmd kernel", body)), c)["after:newest-kernel"], [])

    # --- the shell blocks, on a fake tree: ubuntu-boot, modeenv, /snap -------------------------

    def tree(self, kernels=("pc-kernel_3908.snap",), efi=True, link="pc-kernel_3908.snap/kernel.efi",
             status="", current="3908"):
        import tempfile
        d = tempfile.mkdtemp(prefix="t2-snapcore-")
        self.addCleanup(__import__("shutil").rmtree, d, True)
        b = os.path.join(d, "boot/EFI/ubuntu")
        os.makedirs(b)
        for k in kernels:
            os.makedirs(os.path.join(b, k))
            if efi:
                open(os.path.join(b, k, "kernel.efi"), "w").close()
        if link:
            os.symlink(link, os.path.join(b, "kernel.efi"))
        with open(os.path.join(b, "grubenv"), "w") as f:
            f.write(f"# GRUB Environment Block\nkernel_status={status}\n" + "#" * 900)
        with open(os.path.join(d, "modeenv"), "w") as f:
            f.write(f"mode=run\nbase=core24_2307.snap\ncurrent_kernels={','.join(kernels)}\n")
        os.makedirs(os.path.join(d, "snap/pc-kernel"))
        if current:
            os.symlink(current, os.path.join(d, "snap/pc-kernel/current"))
        return d

    def run_block(self, script, start, end, d):
        """The block of SCRIPT from START (an if or elif line) up to END, as an if ... fi of its own,
        its paths moved into D."""
        import subprocess
        with open(os.path.join(REPO, "testvm/test2/guest", script), encoding="utf-8") as f:
            text = f.read()
        block = text[text.index(start):]
        block = block[:block.index(end, len(start))]
        block = (block.replace("/run/mnt/ubuntu-boot", f"{d}/boot").replace("/var/lib/snapd/modeenv", f"{d}/modeenv")
                 .replace('"/snap/', f'"{d}/snap/'))
        self.assertNotIn("/run/mnt", block)
        code = "has_rule() { return 0; }\nr=6.8.0-149-generic\n" + block.lstrip().removeprefix("el") + "\nfi\n"
        return subprocess.run(["sh", "-c", code], capture_output=True, text=True, check=True).stdout.splitlines()

    def image_block(self, d):
        return self.run_block("check-image.sh", "    if has_rule K-snapcore; then", "\n    fi\n", d)

    def after_block(self, d):
        return self.run_block("check-after.sh", "    elif has_rule K-snapcore; then", "\n    elif ", d)

    def test_check_image_block(self):
        self.assertEqual(self.image_block(self.tree()), [f"kernel {self.K}", f"link {self.K}"])
        two = self.tree(kernels=("pc-kernel_1803.snap", self.K), link="pc-kernel_1803.snap/kernel.efi")
        self.assertEqual(self.image_block(two), ["kernel pc-kernel_1803.snap", f"kernel {self.K}", "link pc-kernel_1803.snap"])
        self.assertEqual(self.image_block(self.tree(efi=False, link=None)), [f"kernel {self.K} no-kernel-efi", "link none"])
        # an absolute link reads the same
        absl = self.tree(link="/run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap/kernel.efi")
        self.assertEqual(self.image_block(absl)[-1], f"link {self.K}")
        lines = self.image_block(self.tree())
        self.assertEqual(self.img("\n".join(lines)).v, "PASS")

    def test_check_after_block(self):
        out = self.after_block(self.tree())
        self.assertEqual(out, ["running 6.8.0-149-generic", f"installed {self.K}", f"booted {self.K}",
                               f"link {self.K}", "status -"])
        self.assertEqual(self.after("\n".join(out)), [])
        trying = self.after_block(self.tree(status="try", current="1803"))
        self.assertIn("status try", trying)
        self.assertIn("booted pc-kernel_1803.snap", trying)
        self.assertEqual(self.after("\n".join(trying)), [J.SNAPCORE_NOT_CURRENT, J.SNAPCORE_TRYING])
        self.assertEqual(self.after("\n".join(self.after_block(self.tree(link=None)))), [J.SNAPCORE_LINK])


class Solus(unittest.TestCase):
    """Solus (solus.md, GuestTest2's new rules): S-eopkg, L-cbm and K-cbm.  solus49-before.out is
    the before hook (check-image.sh, boot-state.sh, check-after.sh with RULES="S-eopkg L-cbm K-cbm
    B-lin M-lin") run on solus49 on Chopin, 2026-11-14 (a --snapshot boot); the failures are that
    output edited."""
    CHECKS = {"pm": "eopkg", "fw": "uefi", "established": True,
              "rules": {"source": "S-eopkg", "loader": "L-cbm", "kernel": "K-cbm", "boot": "B-lin", "mounts": "M-lin"}}
    K_OLD, K_NEW = "com.solus-project.current.6.18.21-333", "com.solus-project.current.7.3.4-373"

    def setUp(self):
        self.text = fx("solus49-before.out")

    def image(self, text=None):
        return J.judge_image(J.parse_sections(self.text if text is None else text), self.CHECKS, POLICY, updates=1)

    def edit(self, old, new, count=1):
        self.assertEqual(self.text.count(old), count, old)
        return self.text.replace(old, new)

    def test_the_real_guest_passes(self):
        s = J.parse_sections(self.text)
        self.assertEqual(J.check_hook(s, J.required_image(self.CHECKS) + J.required_after(self.CHECKS)), (True, None))
        img = self.image()
        self.assertEqual({n: v.v for n, v in img.items()},
                         {"image:sources": "PASS", "image:loader": "PASS", "image:free": "PASS", "image:kernels": "PASS"})
        self.assertEqual(img["image:kernels"].why, "2 kernels")
        after = J.judge_after(s, s, self.CHECKS)
        self.assertEqual({n: v.v for n, v in after.items()},
                         {"after:boot-state": "PASS", "after:failed-units": "PASS", "after:fstab": "PASS",
                          "after:shadow": "PASS", "after:newest-kernel": "PASS"})

    def test_eopkg_polaris_active(self):
        def lines(text):
            return J.s_eopkg(J.parse_sections(text))
        self.assertEqual(lines(self.text), [])
        # `eopkg dr Solus` on the guest, then lr -N (and lr in colour, as a tty gets it)
        self.assertEqual(lines(self.edit("Solus [active]", "Solus [inactive]")), [J.EOPKG_POLARIS_OFF])
        self.assertEqual(lines(self.edit("Solus [active]", "\x1b[32mSolus [active]\x1b[0m")), [])
        self.assertEqual(lines(self.edit("/repo/polaris/", "/repo/unstable/")), [J.EOPKG_NO_POLARIS])
        self.assertEqual(lines(self.edit("Solus [active]\n   https://cdn.getsol.us/repo/polaris/eopkg-index.xml.xz\n", "")),
                         [J.EOPKG_NO_REPO])
        # a second, inactive copy doesn't hide an active Polaris
        two = self.edit("=== cmd cbm-esp", "Old [inactive]\n   https://cdn.getsol.us/repo/polaris/eopkg-index.xml.xz\n=== cmd cbm-esp")
        self.assertEqual(lines(two), [])
        self.assertEqual(self.image(self.edit("/repo/polaris/", "/repo/unstable/"))["image:sources"].v, "FAIL")

    def test_cbm_esp(self):
        def lines(text):
            return J.l_cbm(J.parse_sections(text))
        self.assertEqual(lines(self.text), [])
        # the fallback a stale shim (image mode overwrites it with plain systemd-boot: not shim)
        self.assertEqual(lines(self.edit("351e131d3c4a636704e9cae7d1296baf8a05beca9922cfebbfa48933c9bf1ad3 EFI/BOOT/BOOTX64.EFI",
                                         "0000000000000000000000000000000000000000000000000000000000000000 EFI/BOOT/BOOTX64.EFI")),
                         [J.CBM_FALLBACK_DIFFERS])
        self.assertEqual(lines(self.edit("kind EFI/BOOT/BOOTX64.EFI shim", "kind EFI/BOOT/BOOTX64.EFI systemd-boot")),
                         [J.CBM_NO_FALLBACK])
        self.assertEqual(lines(self.edit("kind EFI/com.solus-project/bootloaderx64.efi shim",
                                         "kind EFI/com.solus-project/bootloaderx64.efi other")), [J.CBM_NO_SHIM])
        self.assertEqual(lines(self.edit("kind EFI/com.solus-project/grubx64.efi systemd-boot",
                                         "kind EFI/com.solus-project/grubx64.efi other")), [J.CBM_NO_SDBOOT])
        # a kept kernel whose entry CBM didn't write
        gone = self.edit("file loader/entries/Solus-current-6.18.21-333.conf\n", "")
        gone = gone.replace("entry Solus-current-6.18.21-333 linux /EFI/com.solus-project/kernel-com.solus-project.current.6.18.21-333\n", "")
        gone = gone.replace("entry Solus-current-6.18.21-333 initrd /EFI/com.solus-project/initrd-com.solus-project.current.6.18.21-333\n", "")
        self.assertEqual(lines(gone), [J.CBM_NO_ENTRY])
        self.assertEqual(lines(self.edit(f"file EFI/com.solus-project/kernel-{self.K_NEW}\n", "")), [J.CBM_NO_LINUX])
        self.assertEqual(lines(self.edit(f"file EFI/com.solus-project/initrd-{self.K_OLD}\n", "")), [J.CBM_NO_ENTRY_INITRD])
        self.assertEqual(lines(self.edit("default Solus-current-7.3.4-373.conf", "default Solus-lts-*")), [J.CBM_DEFAULT])
        # FAT keeps no case: a lower-case removable path is the same file
        self.assertEqual(lines(self.text.replace("EFI/BOOT/BOOTX64.EFI", "EFI/Boot/bootx64.efi")), [])
        none = "\n".join(x for x in self.text.splitlines() if not x.startswith(("entry ", "file loader/entries/")))
        self.assertEqual(lines(none), [J.CBM_NO_ENTRIES, J.CBM_NO_ENTRY, J.CBM_DEFAULT])
        self.assertEqual(lines("=== cmd cbm-esp\nkernel x\nesp unreadable\n=== end\n"), [J.CBM_NO_ESP])
        self.assertEqual(lines("=== cmd x\n=== end\n"), [J.CBM_NO_ESP])

    def test_cbm_names(self):
        self.assertEqual(J.cbm_uname(self.K_NEW), "7.3.4-373.current")
        self.assertEqual(J.cbm_entry(self.K_NEW), "Solus-current-7.3.4-373")
        self.assertEqual(J.cbm_uname("com.solus-project.lts.6.18.63-322"), "6.18.63-322.lts")
        self.assertIsNone(J.cbm_uname("initrd-" + self.K_NEW))

    def test_cbm_kernels(self):
        k = self.image(self.edit(f"/usr/lib64/kernel/{self.K_OLD}\n", f"/usr/lib64/kernel/{self.K_OLD} no-initrd\n"))["image:kernels"]
        self.assertEqual((k.v, k.lines), ("FAIL", [J.CBM_NO_INITRD]))
        three = self.edit(f"/usr/lib64/kernel/{self.K_NEW}\n",
                          f"/usr/lib64/kernel/{self.K_NEW}\n/usr/lib64/kernel/com.solus-project.lts.6.18.63-322\n")
        self.assertEqual(self.image(three)["image:kernels"].v, "PASS")
        four = three.replace(f"/usr/lib64/kernel/{self.K_NEW}\n",
                             f"/usr/lib64/kernel/{self.K_NEW}\n/usr/lib64/kernel/com.solus-project.current.7.3.5-374\n")
        self.assertEqual(self.image(four)["image:kernels"].lines, ["more kernels than the updater keeps"])

    def test_cbm_running_is_the_newest(self):
        def lines(body):
            return J.newest_kernel_lines(body.splitlines(), "K-cbm")
        real = J.parse_sections(self.text).cmd("kernel")
        self.assertEqual(J.newest_kernel_lines(real, "K-cbm"), [])
        # the reboot came up on the ISO's kernel
        self.assertEqual(lines(f"running 6.18.21-333.current\ninstalled {self.K_OLD}\ninstalled {self.K_NEW}"), [J.NOT_NEWEST])
        self.assertEqual(lines(f"running 7.3.4-374.current\ninstalled {self.K_OLD}\ninstalled {self.K_NEW}"),
                         [J.CBM_NOT_INSTALLED])
        # CBM boots the newest of the running kernel's type: an lts beside a newer current is fine
        self.assertEqual(lines(f"running 6.18.63-322.lts\ninstalled com.solus-project.lts.6.18.63-322\ninstalled {self.K_NEW}"), [])
        self.assertEqual(lines("running 7.3.4-373.current"), ["kernel unverified: no running or installed kernel listed"])


class Slackware(unittest.TestCase):
    """Slackware (slackware.md, GuestTest2's new rules): S-slackpkg, L-lilo, L-elilo and
    K-slackware.  slackware15-before.out and slackware15-uefi-before.out are the before hook
    (check-image.sh, boot-state.sh, check-after.sh with RULES="S-slackpkg L-lilo|L-elilo
    K-slackware B-lin M-lin") run on each guest on Chopin, 2026-11-15 (a --snapshot boot); the
    failures are that output edited."""
    RULES = {"source": "S-slackpkg", "kernel": "K-slackware", "boot": "B-lin", "mounts": "M-lin"}
    BIOS = {"pm": "slackpkg", "fw": "bios", "established": True, "rules": dict(RULES, loader="L-lilo")}
    UEFI = {"pm": "slackpkg", "fw": "uefi", "established": True, "rules": dict(RULES, loader="L-elilo")}
    # The stock guests' standing lines, which guest/limits.json classes.
    STANDING = {"after:fstab": ["findmnt --verify failed", "findmnt: [E] cannot detect on-disk filesystem type"],
                "after:shadow": ["/dev/pts is shadowed by a later mount on /dev/pts"]}

    def setUp(self):
        self.bios, self.uefi = fx("slackware15-before.out"), fx("slackware15-uefi-before.out")

    @staticmethod
    def edit(text, old, new, count=1):
        assert text.count(old) == count, (old, text.count(old))
        return text.replace(old, new)

    def test_the_real_guests_pass(self):
        with open(os.path.join(REPO, "testvm", "test2", "guest", "limits.json"), encoding="utf-8") as f:
            limits = json.load(f)
        for name, text, checks in (("slackware15", self.bios, self.BIOS), ("slackware15-uefi", self.uefi, self.UEFI)):
            s = J.parse_sections(text)
            self.assertEqual(J.check_hook(s, J.required_image(checks) + J.required_after(checks)), (True, None), name)
            img = J.judge_image(s, checks, POLICY, updates=1)
            self.assertEqual({n: v.v for n, v in img.items()},
                             {"image:sources": "PASS", "image:loader": "PASS", "image:free": "PASS", "image:kernels": "PASS"}, name)
            self.assertEqual(img["image:kernels"].why, "1 kernel")
            after = J.judge_after(s, s, checks)
            self.assertEqual({n: v.v for n, v in after.items()},
                             {"after:boot-state": "PASS", "after:failed-units": "PASS", "after:fstab": "LIMIT",
                              "after:shadow": "LIMIT", "after:newest-kernel": "PASS"}, name)
            for need, lines in self.STANDING.items():
                self.assertEqual(after[need].lines, lines, (name, need))
                self.assertLessEqual(set(lines), set(limits[name][need]["lines"]), (name, need))

    def test_util_linux_2_42_findmnt_wording(self):
        # Slackware 15.0's util-linux patch (2.37.3 to 2.42.4) adds strerror to findmnt's [E] line
        # for the stock /dev/fd0 line: ENXIO on slackware15 (i440FX has a floppy controller, no
        # disk), ENOENT on slackware15-uefi (no /dev/fd0).  Run t2v-20261208T0611-2f86 on Chopin:
        # after:fstab FAILed on it.  Still the standing fd0 line, so limits.json classes it.
        with open(os.path.join(REPO, "testvm", "test2", "guest", "limits.json"), encoding="utf-8") as f:
            limits = json.load(f)
        old = "findmnt: [E] cannot detect on-disk filesystem type\n"
        for name, text, checks, err in (("slackware15", self.bios, self.BIOS, "No such device or address"),
                                        ("slackware15-uefi", self.uefi, self.UEFI, "No such file or directory")):
            new = old.replace("type", f"type ({err})")
            before, after = J.parse_sections(text), J.parse_sections(self.edit(text, old, new))
            res = J.judge_after(before, after, checks, limits[name])
            self.assertEqual(res["after:fstab"].v, "LIMIT", name)
            self.assertEqual(res["after:fstab"].lines, ["findmnt --verify failed", new.strip()], name)
            self.assertEqual(J.apply_limits({n: v.v for n, v in res.items()}, res, limits[name])["after:fstab"], "LIMIT", name)
            # and once the update merges, the new wording is standing in both
            res = J.judge_after(after, after, checks, limits[name])
            self.assertEqual(J.apply_limits({n: v.v for n, v in res.items()}, res, limits[name])["after:fstab"], "LIMIT", name)

    def test_slackpkg_mirror(self):
        def lines(text):
            return J.s_slackpkg(J.parse_sections(text))
        mirror = "https://slackware.osuosl.org/slackware64-15.0/"
        self.assertEqual(lines(self.bios), [])
        self.assertEqual(lines(self.edit(self.bios, mirror + "\n", "")), [J.SLACKPKG_NO_MIRROR])
        self.assertEqual(lines(self.edit(self.bios, mirror, mirror + "\nhttps://mirrors.kernel.org/slackware/slackware64-15.0/")),
                         [J.SLACKPKG_MIRRORS])
        self.assertEqual(lines(self.edit(self.bios, mirror, "https://slackware.osuosl.org/slackware64-current/")),
                         [J.SLACKPKG_NOT_RELEASE])
        self.assertEqual(lines(self.edit(self.bios, "CHECKGPG=on", "CHECKGPG=off")), [J.SLACKPKG_NO_GPG])
        self.assertEqual(lines(self.edit(self.bios, "CHECKMD5=on", "CHECKMD5=off")), [J.SLACKPKG_NO_MD5])

    def test_lilo(self):
        def lines(text):
            return J.l_lilo(J.parse_sections(text))
        self.assertEqual(lines(self.bios), [])
        self.assertEqual(lines(self.edit(self.bios, "mbr lilo", "mbr other")), [J.LILO_NO_MBR])
        self.assertEqual(lines(self.edit(self.bios, "map yes", "map no")), [J.LILO_NO_MAP])
        self.assertEqual(lines(self.edit(self.bios, "image /boot/vmlinuz yes", "image /boot/vmlinuz no")), [J.LILO_IMAGE_MISSING])
        self.assertEqual(lines(self.edit(self.bios, "fstab-root /dev/vda2", "fstab-root /dev/nvme0n1p2")), [J.SLACK_ROOT])
        self.assertEqual(lines(self.edit(self.bios, "boot = /dev/vda\n", "")), [J.LILO_NO_BOOT])
        self.assertEqual(lines(self.edit(self.bios, "=== file /etc/lilo.conf", "=== file /etc/lilo.conf.gone")), [J.LILO_NO_CONF])

    def test_elilo(self):
        def lines(text):
            return J.l_elilo(J.parse_sections(text))
        self.assertEqual(lines(self.uefi), [])
        fallback = [x for x in self.uefi.splitlines() if x.endswith(" EFI/BOOT/BOOTX64.EFI")][0]
        self.assertEqual(lines(self.edit(self.uefi, fallback + "\n", "")), [J.ELILO_NO_FALLBACK])
        initrd = [x for x in self.uefi.splitlines() if x.endswith(" EFI/BOOT/initrd.gz")][0]
        self.assertEqual(lines(self.edit(self.uefi, initrd, "0" * 64 + " EFI/BOOT/initrd.gz")), [J.ELILO_FALLBACK_DIFFERS])
        kernel = [x for x in self.uefi.splitlines() if x.endswith(" EFI/Slackware/vmlinuz")][0]
        self.assertEqual(lines(self.edit(self.uefi, kernel + "\n", "")), [J.ELILO_FILE_MISSING])
        self.assertEqual(lines(self.edit(self.uefi, "fstab-root /dev/vda3", "fstab-root /dev/vda2")), [J.SLACK_ROOT])
        self.assertEqual(lines(self.edit(self.uefi, "fstab-root /dev/vda3\n", "fstab-root /dev/vda3\nesp unmounted\n")), [J.ELILO_NO_ESP])

    def test_the_loader_boots_the_newest_kernel(self):
        def kern(text, checks):
            return J.judge_kernels(J.parse_sections(text), checks)
        self.assertEqual(kern(self.bios, self.BIOS).v, "PASS")
        self.assertEqual(kern(self.uefi, self.UEFI).v, "PASS")
        # a newer kernel lilo wasn't run for (its mtime after the map's)
        newer = self.edit(self.bios, "/boot/vmlinuz-huge-5.15.19\n=== cmd slackware-boot\n",
                          "/boot/vmlinuz-huge-5.15.19\n/boot/vmlinuz-huge-5.15.193\n=== cmd slackware-boot\n"
                          "kernel vmlinuz-huge-5.15.193 1894710739 " + "b" * 64 + "\n")
        self.assertEqual(kern(newer, self.BIOS).lines, [J.SLACK_MAP_STALE])
        # an upgraded kernel not copied to ELILO's ESP
        k = "41a1eb3cf8ab261bcac4e8be67d32a8eb766847257886fcb8b4153ebc654639a"
        stale = self.edit(self.uefi, "kernel vmlinuz-generic-5.15.19 1643789186 " + k,
                          "kernel vmlinuz-generic-5.15.193 1643789186 " + "c" * 64)
        self.assertEqual(kern(stale, self.UEFI).lines, [J.SLACK_ESP_STALE])
        self.assertEqual(kern(self.edit(self.uefi, "esp-image vmlinuz " + k, "esp-image vmlinuz missing"), self.UEFI).lines,
                         [J.SLACK_ESP_MISSING])


class Mageia(unittest.TestCase):
    """Mageia (mageia.md F17): S-mga, L-grub and K-mga.  mageia10-before.out is the before hook
    (check-image.sh, boot-state.sh, check-after.sh with RULES="S-mga L-grub K-mga B-lin M-lin") run
    on mageia10 on Chopin, 2026-12-03 (a --snapshot boot of generation 1f1cec0145d91fe6), its UUIDs
    made up; the failures are that output edited."""
    CHECKS = {"pm": "urpmi", "fw": "uefi", "established": True,
              "rules": {"source": "S-mga", "loader": "L-grub", "kernel": "K-mga", "boot": "B-lin", "mounts": "M-lin"}}
    OLD, NEW = "6.18.35-desktop-1.mga10", "6.18.60-desktop-1.mga10"
    ROOT = "01234567-89ab-cdef-0123-456789abcdef"
    # 08_fallback_counting's, under "if boot_counter is set and boot_success=0"
    FALLBACK = "    set default=1\n    set boot_counter=-1\n"

    def setUp(self):
        self.text = fx("mageia10-before.out")

    def edit(self, old, new, count=1, text=None):
        text = self.text if text is None else text
        self.assertEqual(text.count(old), count, old)
        return text.replace(old, new)

    def image(self, text=None):
        return J.judge_image(J.parse_sections(self.text if text is None else text), self.CHECKS, POLICY, updates=1)

    def test_the_real_guest(self):
        s = J.parse_sections(self.text)
        self.assertEqual(J.check_hook(s, J.required_image(self.CHECKS) + J.required_after(self.CHECKS)), (True, None))
        img = self.image()
        self.assertEqual({n: img[n].v for n in ("image:sources", "image:free", "image:kernels")},
                         {"image:sources": "PASS", "image:free": "PASS", "image:kernels": "PASS"})
        self.assertEqual(img["image:kernels"].why, "2 kernels")
        after = J.judge_after(s, s, self.CHECKS)
        # Stock Mageia boots degraded: decision D-B accepts it in limits.json.
        self.assertEqual({n: (v.v, v.lines) for n, v in after.items()},
                         {"after:boot-state": ("LIMIT", ["state degraded"]),
                          "after:failed-units": ("LIMIT", ["failed lm_sensors.service", "failed mdmonitor.service"]),
                          "after:fstab": ("PASS", []), "after:shadow": ("PASS", []), "after:newest-kernel": ("PASS", [])})
        with open(os.path.join(os.path.dirname(HERE), "guest", "limits.json"), encoding="utf-8") as f:
            classed = json.load(f)["mageia10"]
        vals = {n: v.v for n, v in after.items()}
        self.assertEqual(J.apply_limits(vals, after, classed), vals)     # LIMIT, not LIMIT-NEW
        self.assertEqual(J.verdict_of(J.apply_limits(vals, after, classed))[0], "PASS")

    def test_the_real_guests_loader(self):
        """08_fallback_counting's conditional "set default=1" isn't the default: the guest boots
        saved_entry, its first entry."""
        self.assertIn(self.FALLBACK, self.text)
        ok = self.image()["image:loader"]
        self.assertEqual((ok.v, ok.lines), ("PASS", []))

    def test_the_real_guests_wrong_default(self):
        """With 08_fallback_counting in place, a wrong default still fails."""
        def lines(old, new):
            return self.image(self.edit(old, new))["image:loader"].lines
        first, old_kernel = "GRUB's default entry isn't the first", "GRUB's saved default isn't the newest kernel"
        dflt, saved = 'set default="${saved_entry}"', "saved_entry=gnulinux-simple-" + self.ROOT
        older = f"gnulinux-advanced-{self.ROOT}>gnulinux-{self.OLD}-advanced-{self.ROOT}"
        self.assertEqual(lines(dflt, 'set default="1"'), [first])
        self.assertEqual(lines(dflt, f'set default="{older}"'), [old_kernel])
        self.assertEqual(lines(saved, "saved_entry=1"), [first])
        self.assertEqual(lines(saved, "saved_entry=" + older), [old_kernel])
        # a section after it counts again
        end = "### END /etc/grub.d/40_custom ###"
        self.assertEqual(lines(end, "set default=1\n" + end), [first])
        # grubenv sets the fallback off: the next boot is entry 1
        env = "\nboot_success=0\n"
        for n in ("0", "-1"):
            self.assertEqual(lines(env, f"\nboot_success=0\nboot_counter={n}\n"), [first], n)
            self.assertEqual(lines(env, f"\nboot_success=1\nboot_counter={n}\n"), [], n)
        self.assertEqual(lines(env, "\nboot_success=0\nboot_counter=2\n"), [])

    def test_loader(self):
        plain = self.edit(self.FALLBACK, "")
        self.assertEqual(self.image(plain)["image:loader"].v, "PASS")
        saved = "saved_entry=gnulinux-simple-" + self.ROOT
        old = self.edit(saved, f"saved_entry=gnulinux-advanced-{self.ROOT}>gnulinux-{self.OLD}-advanced-{self.ROOT}", text=plain)
        self.assertEqual(self.image(old)["image:loader"].lines, ["GRUB's saved default isn't the newest kernel"])
        self.assertEqual(self.image(self.edit(saved, "saved_entry=1", text=plain))["image:loader"].lines,
                         ["GRUB's default entry isn't the first"])
        self.assertEqual(self.image(self.edit("=== file /boot/grub2/grub.cfg", "=== file /boot/grub2/gone", text=plain))["image:loader"].lines,
                         ["no grub.cfg"])

    def test_media(self):
        def lines(text):
            return J.s_mga(J.parse_sections(text))
        no_r, no_u = (J.MGA_NO_MEDIUM % n for n in J.MGA_MEDIA)
        upd = "Core\\ Updates  {\n  key-ids: 80420f66\n"
        self.assertEqual(lines(self.edit(upd, upd + "  ignore\n")), [no_u])
        self.assertEqual(lines(self.edit("Core\\ Release  {\n", "Core\\ Release cdrom://x86_64/media/core/release {\n")),
                         [no_r, J.MGA_LOCAL_MEDIUM])
        self.assertEqual(lines(self.edit("=== file /etc/urpmi/urpmi.cfg", "=== file /etc/urpmi/gone")), [J.MGA_NO_CFG])

    def test_dnf_repositories(self):
        def lines(text):
            return J.s_mga(J.parse_sections(text))
        # the real section names (mageia-x86_64.repo)
        for name, kind in (("mageia-x86_64", "release"), ("updates-x86_64", "updates")):
            head = self.text.split(f"[{name}]\n", 1)[1].split("enabled=1\n", 1)[0]
            off = self.edit(f"[{name}]\n{head}enabled=1\n", f"[{name}]\n{head}enabled=0\n")
            self.assertEqual(lines(off), [J.MGA_DNF_NO_REPO % kind], name)
        self.assertEqual(lines(self.edit("/etc/yum.repos.d/mageia", "/etc/yum.repos.d/other", 9)), [J.MGA_DNF_NO_FILE])
        ml = "mirrorlist=https://www.mageia.org/mirrorlist/?release=$releasever&arch=x86_64&section=core&repo=release\n"
        self.assertEqual(lines(self.edit(ml, "baseurl=file:///mnt/media/core/release\n")),
                         [J.MGA_DNF_NO_REPO % "release", J.MGA_DNF_LOCAL])

    def test_kernels(self):
        def lines(text):
            return self.image(text)["image:kernels"].lines
        self.assertEqual(lines(self.edit(f"/boot/vmlinuz-{self.OLD}\n", f"/boot/vmlinuz-{self.OLD} no-initrd\n")), [J.MGA_NO_INITRD])
        self.assertEqual(lines(self.edit(f"link vmlinuz vmlinuz-{self.NEW}", f"link vmlinuz vmlinuz-{self.OLD}")), [J.MGA_LINK % "vmlinuz"])
        self.assertEqual(lines(self.edit(f"link initrd.img initrd-{self.NEW}.img", "link initrd.img -")), [J.MGA_LINK % "initrd.img"])
        three = self.edit(f"/boot/vmlinuz-{self.OLD}\n", f"/boot/vmlinuz-{self.OLD}\n/boot/vmlinuz-6.18.40-desktop-1.mga10\n")
        self.assertEqual(lines(three), ["more kernels than the updater keeps"])

    def test_the_running_kernel_is_the_newest(self):
        s = J.parse_sections(self.edit(f"running {self.NEW}", f"running {self.OLD}"))
        self.assertEqual(J.judge_after(s, s, self.CHECKS)["after:newest-kernel"].lines, [J.NOT_NEWEST])


class Shadow(unittest.TestCase):
    def test_the_corpus_has_one_hit(self):
        hits = {}
        for g in sorted(os.listdir(CORPUS)):
            p = os.path.join(CORPUS, g, "src.json")
            if not os.path.isfile(p):
                continue
            with open(p, encoding="utf-8") as f:
                d = json.load(f)
            m = [(x.get("target"), x.get("source"), x.get("fstype")) for x in (d.get("storage") or {}).get("mounts") or []]
            r = J.shadowed(m)
            if r:
                hits[g] = r
        self.assertEqual(list(hits), ["ghostbsd26-zfs"])
        self.assertEqual(hits["ghostbsd26-zfs"], ["/tmp is shadowed by a later mount on /tmp"])

    def test_mountinfo_text(self):
        self.assertEqual(J.shadowed(J.parse_mounts(MI_OK.splitlines())), [])
        bad = MI_OK + "30 24 8:2 / /boot/efi rw - vfat /dev/vda2 rw\n31 22 0:40 / /boot rw - zfs bpool/BOOT/ubuntu rw\n"
        hit = J.shadowed(J.parse_mounts(bad.splitlines()))
        self.assertIn("/boot/efi is shadowed by a later mount on /boot", hit)

    def test_an_automount_isnt_shadowed(self):
        mi = MI_OK + "40 22 0:41 / /boot/efi rw - autofs systemd-1 rw\n41 40 8:2 / /boot/efi rw - vfat /dev/vda2 rw\n"
        self.assertEqual(J.shadowed(J.parse_mounts(mi.splitlines())), [])

    def test_other_formats(self):
        self.assertEqual(J.parse_mounts("format mount-p\nzroot/x /tmp zfs rw 0 0".splitlines()), [("/tmp", "zroot/x", "zfs")])
        self.assertEqual(J.parse_mounts("format vfstab-p\nrpool/x - /tmp zfs - no rw".splitlines()), [("/tmp", "rpool/x", "zfs")])
        self.assertEqual(J.parse_mounts("format mount\n/dev/sd0a on / type ffs (local)".splitlines()), [("/", "/dev/sd0a", "ffs")])
        self.assertEqual(J.parse_mounts("/dev/da0 on /x (ufs, local)".splitlines()), [("/x", "/dev/da0", "ufs")])


class MergeGate(unittest.TestCase):
    def test_new_line_blocks(self):
        ok, why, new = J.merge_gate(reading(kernel=RUN), reading("failed x", kernel=RUN), checks())
        self.assertFalse(ok)
        self.assertIn("failed x", why)
        self.assertEqual(new, ["after:failed-units: failed x"])

    def test_standing_doesnt_block(self):
        a = reading("failed x", kernel=RUN)
        self.assertTrue(J.merge_gate(a, a, checks())[0])

    def test_classed_new_line_doesnt_block(self):
        cl = {"after:failed-units": {"lines": ["failed x"], "why": "w"}}
        self.assertTrue(J.merge_gate(reading(kernel=RUN), reading("failed x", kernel=RUN), checks(), cl)[0])

    def test_vanilla3s_wait_online_is_classed_and_nothing_else(self):
        # limits.json's vanilla3 entry (vanillaos.md, What V11 found): networkd's wait-online fails at every boot
        with open(os.path.join(REPO, "testvm/test2/guest/limits.json"), encoding="utf-8") as f:
            cl = json.load(f)["vanilla3"]
        ok_b = reading("init systemd\nstate running", kernel=RUN)
        wo = reading("init systemd\nstate degraded\nfailed systemd-networkd-wait-online.service", kernel=RUN)
        self.assertTrue(J.merge_gate(ok_b, wo, checks(), cl)[0])
        for b in (ok_b, wo):
            r = J.judge_after(b, wo, checks(), cl)
            needs = J.apply_limits({n: r[n].v for n in r}, r, cl)
            self.assertEqual((needs["after:boot-state"], needs["after:failed-units"]), ("LIMIT", "LIMIT"))
        other = reading("init systemd\nstate degraded\nfailed systemd-networkd-wait-online.service\nfailed abroot-repair.service", kernel=RUN)
        ok, _, new = J.merge_gate(wo, other, checks(), cl)
        self.assertFalse(ok)
        self.assertEqual(new, ["after:failed-units: failed abroot-repair.service"])

    def test_a_failed_hook_blocks(self):
        a = reading(kernel=RUN)
        ok, why, _ = J.merge_gate(a, a, checks(), None, False, "cut off")
        self.assertFalse(ok)
        self.assertIn("a hook failed: cut off", why)


class NewGuest(unittest.TestCase):
    def ok(self):
        return sec(("cmd firmware", "uefi+secure-boot"), ("cmd restic-version", "restic 0.19"), ("cmd rustic-version", "rustic 0.11"),
                   ("cmd smoke", "ok restic\nok rustic"))

    def test_pass(self):
        r = J.new_guest_needs(self.ok(), {"fw": "uefi-sb"})
        self.assertTrue(all(r[n].v == "PASS" for n in J.NEW_NEEDS), r)

    def test_firmware_claim(self):
        r = J.new_guest_needs(self.ok(), {"fw": "bios"})
        self.assertEqual(r["new:firmware"].v, "FAIL")
        self.assertEqual(J.new_guest_needs(sec(("cmd firmware", "bios")), {"fw": "q35"})["new:firmware"].v, "PASS")

    def test_smoke_and_versions(self):
        s = sec(("cmd firmware", "bios"), ("cmd restic-version", "failed no /tmp/restic-bko"), ("cmd rustic-version", ""), ("cmd smoke", "ok restic\nfailed rustic"))
        r = J.new_guest_needs(s, {"fw": "bios"})
        self.assertEqual(r["new:restic"].v, "FAIL")
        self.assertEqual(r["new:rustic"].v, "FAIL")
        self.assertEqual((r["new:smoke"].v, r["new:smoke"].lines), ("FAIL", ["failed rustic"]))

    def test_probe(self):
        self.assertEqual(J.probe_need(sec(("cmd probe", "ok"))).v, "PASS")
        self.assertEqual(J.probe_need(sec(("cmd probe", "no root login on the console"))).lines, ["no root login on the console"])

    def test_sculpt_update_check(self):
        """image:current: sculpt-update --check's 10 and 11 are a PASS's note, its 1 a SKIP, never a FAIL."""
        chk = lambda body: J.update_check_need(sec(("cmd probe", "ok"), ("cmd update-check", body)))
        self.assertEqual((chk("exit 0\nsculpt-update: CURRENT: 2026-10-30").v, chk("exit 0").why), ("PASS", None))
        n = chk("exit 10\nsculpt-update: UPDATE AVAILABLE: 2026-11-20 (26.10.1)")
        self.assertEqual(n.v, "PASS")
        self.assertIn("stale", n.why)
        self.assertIn("UPDATE AVAILABLE: 2026-11-20", n.why)
        self.assertNotIn("sculpt-update: ", n.why)
        self.assertIn("newer Sculpt release", chk("exit 11\nsculpt-update: CURRENT for 26.10, but release 27.04 is out").why)
        self.assertEqual(chk("exit 1\nsculpt-update: curl failed").v, "SKIP")
        self.assertEqual(chk("").v, "SKIP")
        self.assertEqual(chk("garbled").v, "SKIP")
        self.assertEqual(J.update_check_need(sec(("cmd probe", "ok"))).v, "SKIP")

    def test_qubes_release_check(self):
        """image:current: make-qubes.sh --check's 10 and 11 are a PASS's note, its 1 a SKIP, never a FAIL."""
        chk = lambda body: J.release_check_need(sec(("cmd probe", "ok"), ("cmd update-check", body)))
        self.assertEqual((chk("exit 0\nmake-qubes: CURRENT: R4.3.2 is the newest stable 4.x").v, chk("exit 0").why), ("PASS", None))
        n = chk("exit 10\nmake-qubes: NEWER: R4.3.3 is out (R4.3.2 is pinned)")
        self.assertEqual(n.v, "PASS")
        self.assertIn("newer Qubes point release", n.why)
        self.assertIn("R4.3.3 is out", n.why)
        self.assertNotIn("make-qubes: ", n.why)
        n = chk("exit 11\nmake-qubes: NEWER: release R4.4.0 is out; no newer 4.3 than the pinned R4.3.2")
        self.assertEqual(n.v, "PASS")
        self.assertIn("a newer Qubes release is out", n.why)
        n = chk("exit 1\nmake-qubes: CANNOT TELL: no index")
        self.assertEqual(n.v, "SKIP")
        self.assertIn("exit 1: CANNOT TELL", n.why)
        for body in ("", "garbled", "exit 2\nusage"):
            self.assertEqual(chk(body).v, "SKIP", body)
        self.assertEqual(J.release_check_need(sec(("cmd probe", "ok"))).v, "SKIP")


class Normalizer(unittest.TestCase):
    SAMPLES = [
        "\x1b[0;32m  OK  \x1b[0m Started foo.service - something.",
        "\x1b]3008;start=abc;machineid=0123456789abcdef\x1b\\[   12.345] kernel: thing",
        "Nov 10 01:02:03 host sshd[123]: Accepted key",
        "2026-11-08T05:00:00.123Z error at 0xdeadbeef in 4f2a9c",
        "uuid 12345678-90ab-cdef-1234-567890abcdef and 42 bottles",
        "/mnt/bko-ram/vm-update.debian12/.vm-update-run.abc123/vm-run.x.qcow2 kept",
        "update: Mounted RUN (/dev/nbd0, read-only) at /tmp/vm-update-mount.fedora44-raid.avunmtza:",
        "\u2502 \u2514\u2500/tmp/vm-update-mount.fedora44-raid.avunmtza/boot/efi /dev/loop1 vfat",
        "serial: BIOS-e820: [mem 0x0000000000100000-0x000000007ffdbfff] usable",
        "serial: efi: SMBIOS=0x7f9b4000 ACPI=0x7fbbe000 ACPI 2.0=0x7fbbe014 MEMATTR=0x7e2a1018",
        "serial: last_pfn = 0x7ffdc max_arch_pfn = 0x400000000",
        "serial: clocksource: tsc: mask: 0xffffffffffffffff max_cycles: 0x2b3e459bf4c, max_idle_ns: 440795289890 ns",
        "screen 1920x1080, 0x, 0X1F, x0x12, 0x10ms, Nexus max_idle_ns",
        "serial: BIOS-eN: [mem NxNaaN-NxNcNfff] device reserved",
    ]

    # two boots' (or hosts') memory layouts, raw, and what the old normalizer made of the first
    LAYOUT_A = [
        "serial: BIOS-e820: [mem 0x000000009aa00000-0x000000009c0cffff] device reserved",
        "serial: efi: SMBIOS=0x9b0d0000 ACPI=0x9bb7e000 ACPI 2.0=0x9bb7e014 MEMATTR=0x9a0f1018 "
        "MOKvar=0x9b1b0000 RNG=0x9bb70018",
        "serial: last_pfn = 0x9bf00 max_arch_pfn = 0x400000000",
        "serial: node 0: [mem 0x0000000000100000-0x000000007ffdbfff]",
        "serial: PM: hibernation: Registered nosave memory: [mem 0x000a0000-0x000fffff]",
        "serial: e820: register RAM buffer resource [mem 0x7ffdc000-0x7fffffff]",
        "serial: ACPI: Reserving FACP table memory at [mem 0x7ffe23b5-0x7ffe24a8]",
        "serial: clocksource: tsc: mask: 0xffffffffffffffff max_cycles: 0x2b3e459bf4c, max_idle_ns: 440795289890 ns",
    ]
    LAYOUT_B = [
        "serial: BIOS-e820: [mem 0x000000009bd00000-0x000000009dbfffff] device reserved",
        "serial: efi: SMBIOS=0x9c2d0000 ACPI=0x9cc7e000 ACPI 2.0=0x9cc7e014 MEMATTR=0x9b3a7018 "
        "MOKvar=0x9c4b0000 RNG=0x9cc71018",
        "serial: last_pfn = 0x9cf12 max_arch_pfn = 0x400000000",
        "serial: node 0: [mem 0x0000000000100000-0x00000000bffdbfff]",
        "serial: PM: hibernation: Registered nosave memory: [mem 0x0009f000-0x000fffff]",
        "serial: e820: register RAM buffer resource [mem 0xbffdc000-0xbfffffff]",
        "serial: ACPI: Reserving FACP table memory at [mem 0xbffe1f8a-0xbffe207d]",
        "serial: clocksource: tsc: mask: 0xffffffffffffffff max_cycles: 0x2e2a1b9c4d1, max_idle_ns: 440795301012 ns",
    ]
    LEGACY_A = [
        "serial: BIOS-eN: [mem NxNaaN-NxNcNcffff] device reserved",
        "serial: efi: SMBIOS=NxNbNdN ACPI=NxNbbNeN ACPI N.N=NxNbbNeN MEMATTR=NxNaNfN MOKvar=NxNbNbN RNG=NxNbbN",
        "serial: last_pfn = NxNbfN max_arch_pfn = NxN",
        "serial: node N: [mem NxN-NxNffdbfff]",
        "serial: PM: hibernation: Registered nosave memory: [mem NxNaN-NxNfffff]",
        "serial: eN: register RAM buffer resource [mem NxNffdcN-NxNfffffff]",
        "serial: ACPI: Reserving FACP table memory at [mem NxNffeNbN-NxNffeNaN]",
        "serial: clocksource: tsc: mask: Nxffffffffffffffff max_cycles: NxNbNeNbfNc, max_idle_ns: HEX ns",
    ]

    def test_hex_0x_numbers_go(self):
        for a, b in zip(self.LAYOUT_A, self.LAYOUT_B):
            na = J.normalize(a)
            self.assertEqual(na, J.normalize(b), a)
            self.assertNotIn("Nx", na)
            self.assertEqual(J.normalize(na), na)
        self.assertEqual(J.normalize(self.LAYOUT_A[0]), "serial: BIOS-eN: [mem HEX-HEX] device reserved")
        self.assertEqual(J.normalize(self.LAYOUT_A[2]), "serial: last_pfn = HEX max_arch_pfn = HEX")
        self.assertEqual(J.normalize("efi: SMBIOS=0x7f9b4000 ACPI 2.0=0x7fbbe014"), "efi: SMBIOS=HEX ACPI N.N=HEX")

    def test_legacy_normalized_lines_migrate(self):
        """What the normalizer made of 0x numbers before (old baselines) comes out as the raw now."""
        for old, raw in zip(self.LEGACY_A, self.LAYOUT_A):
            self.assertEqual(J.normalize(old), J.normalize(raw), old)
        self.assertEqual(J.normalize("serial: BIOS-eN: [mem NxNbdN-NxNdbfff] device reserved"),
                         J.normalize("serial: BIOS-e820: [mem 0x000000009bd00000-0x000000009dbfffff] device reserved"))

    def test_hex_0x_leaves_words_alone(self):
        for s in ("Nexus max_idle_ns: N ns", "Nxyz box", "NxNms", "fooNxN", "x0x12 Nx", "Nx", "0x"):
            n = J.normalize(s)
            self.assertNotIn("HEX", n, s)
            self.assertEqual(J.normalize(n), n, s)
        self.assertEqual(J.normalize("Nexus 0x"), "Nexus Nx")
        self.assertEqual(J.normalize("ran 0x10ms"), "ran NxNms")
        self.assertEqual(J.normalize("ACPI N.N=HEX"), "ACPI N.N=HEX")
        self.assertEqual(J.normalize("mode 1920x1080 0X1F"), "mode HEX HEX")

    def test_stable(self):
        for s in self.SAMPLES:
            n = J.normalize(s)
            self.assertEqual(J.normalize(n), n, s)

    def test_what_goes(self):
        self.assertEqual(J.normalize("[   12.345] x"), "x")
        self.assertEqual(J.normalize("\x1b]3008;x=1\x1b\\hello"), "hello")
        self.assertEqual(J.normalize("12:00:01 hello"), "TIME hello")
        self.assertEqual(J.normalize("id 12345678-90ab-cdef-1234-567890abcdef"), "id UUID")
        self.assertEqual(J.normalize("sum 0123abcd9f"), "sum HEX")
        self.assertEqual(J.normalize("got 12 of 345"), "got N of N")
        self.assertEqual(J.normalize("a /mnt/bko-ram/vm-update.x/.vm-update-run.q/f b"), "a RUN b")

    MOUNT_A = "/tmp/vm-update-mount.fedora44-raid.avunmtza"
    MOUNT_B = "/var/folders/xy/T/vm-update-mount.fedora44-raid.k_3q9zp1"

    def test_host_mount_point_goes(self):
        for tmpl in ("update: {m} /dev/nbd0p3[/root] btrfs",
                     "update: Mounted RUN (/dev/nbd0, read-only) at {m}:",
                     "update: 14:02:11 host mount: ok, 4 file system(s): {m} /dev/nbd0p3[/root] btrfs; "
                     "{m}/boot /dev/loop0 xfs; {m}/boot/efi /dev/loop1 vfat",
                     "update: \u2502 \u2514\u2500{m}/boot/efi /dev/loop1 vfat"):
            a, b = J.normalize(tmpl.format(m=self.MOUNT_A)), J.normalize(tmpl.format(m=self.MOUNT_B))
            self.assertEqual(a, b, tmpl)
            self.assertNotIn("vm-update-mount", a)
            self.assertEqual(J.normalize(a), a)

    def test_host_mount_point_keeps_what_follows(self):
        m = self.MOUNT_A
        self.assertEqual(J.normalize(f"update: \u2502 \u2514\u2500{m}/boot/efi /dev/loop1 vfat"),
                         "update: \u2502 \u2514\u2500RUN/boot/efi /dev/loopN vfat")
        self.assertEqual(J.normalize(f"update: \u251c\u2500{m}/boot /dev/loop0 xfs"),
                         "update: \u251c\u2500RUN/boot /dev/loopN xfs")
        self.assertEqual(J.normalize(f"update: Mounted RUN (/dev/nbd0, read-only) at {m}:"),
                         "update: Mounted RUN (/dev/nbdN, read-only) at RUN:")
        self.assertEqual(J.normalize(f"{m} /dev/nbd0p3[/root] btrfs"), "RUN /dev/nbdNpN[/root] btrfs")
        self.assertNotEqual(J.normalize(f"{m}/boot x"), J.normalize(f"{m}/boot/efi x"))
        # under a RAM run dir as TMPDIR, still only up to the mount point's own name
        self.assertEqual(J.normalize("/mnt/bko-ram/vm-update.g/vm-update-mount.g.abc12345/boot/efi x"),
                         "RUN/boot/efi x")

    def test_mktemp_suffixes_go(self):
        """The guest's own mktemp names are random each run (aeon, microos, hardenedbsd15-zfs)."""
        za = "update: Executing `zypper -R /tmp/transactional-update-l6Umk2 --no-cd dup -y`:"
        zb = "update: Executing `zypper -R /tmp/transactional-update-a1b2c3 --no-cd dup -y`:"
        na = J.normalize(za)
        self.assertEqual(na, "update: Executing `zypper -R /tmp/transactional-update-XXXXXX --no-cd dup -y`:")
        self.assertEqual(na, J.normalize(zb))
        self.assertEqual(J.normalize(na), na)
        # what the normalizer made of it before (an old baseline) comes out the same
        self.assertEqual(J.normalize("update: Executing `zypper -R /tmp/transactional-update-lNUmkN --no-cd dup -y`:"), na)
        ta = J.normalize("update: /tmp/tmp.Va12wyap/update.tar 12 MB 400 kBps 01m02s")
        self.assertEqual(ta, "update: /tmp/tmp.XXXXXX/update.tar N MB N kBps NmNs")
        self.assertEqual(ta, J.normalize("update: /tmp/tmp.qwertyzxcv/update.tar 9 MB 3 kBps 00m09s"))
        self.assertEqual(J.normalize("x /var/tmp/rpm-tmp.Ab3dEf y"), "x /var/tmp/rpm-tmp.XXXXXX y")
        self.assertEqual(J.normalize(ta), ta)

    def test_mktemp_known_names_take_lowercase_suffixes(self):
        """transactional-update's random six are all lowercase about 0.5% of the time: aeon's
        transactional-update-yqdnwt was a new line (2026-11-20) beside a normalized l45TSR."""
        want = "Executing `zypper -R /tmp/transactional-update-XXXXXX --no-cd dup -y --auto-agree-with-product-licenses`:"
        for suf in ("yqdnwt", "l45TSR", "abcdef", "XXXXXX"):
            n = J.normalize(f"Executing `zypper -R /tmp/transactional-update-{suf} --no-cd dup -y --auto-agree-with-product-licenses`:")
            self.assertEqual(n, want, suf)
            self.assertEqual(J.normalize(n), n, suf)
        self.assertEqual(J.normalize("x /var/tmp/transactional-update-qwerty/etc y"),
                         "x /var/tmp/transactional-update-XXXXXX/etc y")
        self.assertEqual(J.normalize("mount /tmp/grub-btrfs.abcdefghij x"), "mount /tmp/grub-btrfs.XXXXXX x")
        # the stored raw yqdnwt line (accepted 2026-11-20) still counts, as the normal form
        got = J.sweep_lines({"log": "Executing `zypper -R /tmp/transactional-update-mnbvcx -n purge-kernels`:"}, (),
                            ["Executing `zypper -R /tmp/transactional-update-yqdnwt -n purge-kernels`:"])
        self.assertEqual(got, [])
        # a known name's suffix is still a whole word of 6-12: shorter, longer or with a tail stays
        for s in ("/tmp/transactional-update-abc x", "/tmp/transactional-update-abcdefghijklm x",
                  "/tmp/transactional-update-abcdef.log x", "/tmp/transactional-update-abcdef-x y",
                  "/tmp/xtransactional-update-abcdef x", "/srv/transactional-update-abcdef x"):
            n = J.normalize(s)
            self.assertNotIn("XXXXXX", n, s)
            self.assertEqual(J.normalize(n), n, s)

    def test_mktemp_leaves_names_alone(self):
        for s in ("cleaning /tmp/foo-update now", "rm /tmp/.X11-unix", "/tmp/systemd-private done",
                  "/srv/tmp.Ab3dEf x", "/tmp/tmp.abc x", "/tmp/a-Ab3dEfGhIjKlMn x",
                  "/tmp/my-update.static x", "/tmp/pikman-gui.sock: x", "/tmp/foo-abcdef x"):
            n = J.normalize(s)
            self.assertNotIn("XXXXXX", n, s)
            self.assertEqual(J.normalize(n), n, s)

    def test_ssh_host_keys_go(self):
        """Host keys made on each run's first boot (ubuntu26-luks, freebsd15-mirror, pikaos4:
        t2v-20261117T1639-dc6b) left lines that could never match a baseline."""
        pairs = (
            ("[ 23.7] cloud-init[1704]: SHA256:NJ5k8MKIc8Hy+LfGQyVssHrPVa6LvJ+N4VxJp2YxuNWFM root@ubuntu26-luks",
             "[ 21.1] cloud-init[1698]: SHA256:aI9REU0QgVsZOfGs3eW1gN7zYRyoGyU+rzC5juQoAbcdEfG root@ubuntu26-luks",
             "cloud-init[N]: SHAN:KEY root@ubuntuN-luks"),
            ("256 SHA256:mekSGYw/K+YnXcgDCui44h5v0HEQZXeLuRBvo/Pojnw root@fbsd15-mirror (ED25519)",
             "256 SHA256:zh2Uk1QvtGfRaJzAGAAU9PXu/ZOZwHiFpVHrhKKpr0g root@fbsd15-mirror (ED25519)",
             "N SHAN:KEY root@fbsdN-mirror (HEX)"),
            ("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJmSIYtxEFpU+cZbJIKs+uzscXofuWdiToALp+1KMFAp root@u",
             "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEzQbwxwebsj9H2YZAuuYwZCEuv5ysRzhKcW4E3BwThn root@u",
             "ssh-HEX KEY root@u"),
            ("[ 23.776] cloud-init[1704]: |       o.+. o    |",
             "[ 21.002] cloud-init[1698]: |  .ooo* +=E.     |",
             "cloud-init[N]: |RANDOMART|"),
            ("|    E.           |", "|o O ==.=+*       |", "|RANDOMART|"),
        )
        for a, b, want in pairs:
            na = J.normalize(a)
            self.assertEqual(na, want, a)
            self.assertEqual(J.normalize(b), na, b)
            self.assertEqual(J.normalize(na), na, a)
        # what the normalizer made of them before (an old baseline) comes out the same
        self.assertEqual(J.normalize("cloud-init[N]: SHAN:NJNNMKIcNHy+LfGQyVssHrPVNLvJ+NVNJpNYNuNWFM root@ubuntuN-luks"),
                         "cloud-init[N]: SHAN:KEY root@ubuntuN-luks")
        self.assertEqual(J.normalize("ssh-HEX AAAACNNzaCNlZDINNTENAAAAIJmSIYtxEFpU+cZbJIKs+uzscXofuWdiToALp+NKMFAp root@u"),
                         "ssh-HEX KEY root@u")
        self.assertEqual(J.normalize("cloud-init[N]: | . oo+ .oo|"), "cloud-init[N]: |RANDOMART|")

    def test_ssh_key_rules_leave_tables_and_frames_alone(self):
        for s in ("cloud-init[1]: +---[RSA 3072]----+", "cloud-init[1]: +----[SHA256]-----+",
                  "ci-info: | lo | True | ::1/128 | . | host | . |", "ci-info: | Keytype | Fingerprint (sha256) |",
                  "AAAA short", "| Device | Up |", "a | b |"):
            n = J.normalize(s)
            self.assertNotIn("KEY", n, s)
            self.assertNotIn("RANDOMART", n, s)
            self.assertEqual(J.normalize(n), n, s)

    def test_nix_store_hashes_go(self):
        """gcroots/auto's names hash each run's /tmp/nix-build-PID-RANDOM (nixos2605)."""
        a = 'removing stale link from "/nix/var/nix/gcroots/auto/gxs3gk0idw4abj7mcpqrd0fd7c0zwj6x" to "/tmp/nix-build-936-659864821/result"'
        b = 'removing stale link from "/nix/var/nix/gcroots/auto/i69wzmc480wsgkfwsfw893ijm3r377yb" to "/tmp/nix-build-839-3076501546/result"'
        na = J.normalize(a)
        self.assertEqual(na, 'removing stale link from "/nix/var/nix/gcroots/auto/NIXHASH" to "/tmp/nix-build-N-XXXXXX/result"')
        self.assertEqual(J.normalize(b), na)
        self.assertEqual(J.normalize(na), na)
        # an old baseline's form
        self.assertEqual(J.normalize('removing stale link from "/nix/var/nix/gcroots/auto/mwlNnNwkNnfNycNgrmprrNskysNyNfxd" '
                                     'to "/tmp/nix-build-N-XXXXXX/result"'), na)
        s = J.normalize("copying path '/nix/store/0g1lfp4hr5p6h7lyhd8vrx9v0zzcgfqc-libgpg-error-1.55' from 'https://cache.nixos.org'...")
        self.assertEqual(s, "copying path '/nix/store/NIXHASH-libgpg-error-N.N' from 'https://cache.nixos.org'...")
        self.assertEqual(J.normalize("/nix/store/NgNlfpNhrNpNhNlyhdNvrxNvNzzcgfqc-libgpg-error-N.N"), "/nix/store/NIXHASH-libgpg-error-N.N")
        # a machine id or boot id (hex) elsewhere is still HEX
        self.assertEqual(J.normalize("machineid=bf7c7acdb8f24c948aa0e1f047fd67e2"), "machineid=HEX")

    def test_the_copy_of_the_repo_goes(self):
        """vm-update's "host mount:" line names Test2's copy, new with each commit: t2v-20261117T1944-5b0f
        (copy c64cebe) had it new on every guest that accepted it under 3b00344.de67709fd."""
        a = "14:02:11 host mount: /home/m/backotter-work/t2/copy/c64cebe/testvm/vm-mount --ro /a /b"
        b = "15:12:01 host mount: /home/m/backotter-work/t2/copy/3b00344.de67709fd/testvm/vm-mount --ro /a /b"
        na = J.normalize(a)
        self.assertEqual(na, "TIME host mount: COPYDIR/testvm/vm-mount --ro /a /b")
        self.assertEqual(J.normalize(b), na)
        self.assertEqual(J.normalize(na), na)
        # what the normalizer made of it before (the baselines of 2026-11-17) comes out the same
        for old in ("TIME host mount: /home/m/backotter-work/tN/copy/HEX.HEX/testvm/vm-mount --ro /a /b",
                    "TIME host mount: /home/m/backotter-work/tN/copy/HEX/testvm/vm-mount --ro /a /b"):
            self.assertEqual(J.normalize(old), na, old)
        for s in ("cp /srv/copy/x y", "/home/m/t2/copies/x", "t2/copy"):
            self.assertNotIn("COPYDIR", J.normalize(s), s)

    def test_zero_counts_of_errors_stay(self):
        """An accepted "0 errors" must not let a later "3 errors" through."""
        pairs = (("Removed 12 files, 3 directories (total of 4 MiB). 0 errors occurred.",
                  "Removed N files, N directories (total of N MiB). ZERO errors occurred."),
                 ("Fail: 0", "Fail: ZERO"), ("failed=0 ok=12", "failed=ZERO ok=N"),
                 ("errors: 0, warnings: 0", "errors: ZERO, warnings: ZERO"),
                 ("0 packages failed", "ZERO packages failed"), ("WARNING: 0 errors while detecting hardware", "WARNING: ZERO errors while detecting hardware"))
        for raw, want in pairs:
            n = J.normalize(raw)
            self.assertEqual(n, want, raw)
            self.assertEqual(J.normalize(n), n, raw)
        for (zero, _), nonzero in zip(pairs, ("Removed 12 files, 3 directories (total of 4 MiB). 2 errors occurred.", "Fail: 3",
                                              "failed=10 ok=12", "errors: 1, warnings: 0", "10 packages failed",
                                              "WARNING: 2 errors while detecting hardware")):
            self.assertNotEqual(J.normalize(nonzero), J.normalize(zero), nonzero)
        self.assertEqual(J.normalize("Fail: 3"), "Fail: N")
        # a zero that isn't a count stays N, and so do numbers near the words
        for s, want in (("error 0x1f", "error HEX"), ("1.0 failed", "N.N failed"), ("fail0", "failN"), ("0 upgraded, 0 newly installed", "N upgraded, N newly installed"),
                        ("Booted 0 times without errors", "Booted N times without errors"), ("errors 0.5", "errors N.N")):
            self.assertEqual(J.normalize(s), want, s)
        # a baseline line made before (N) stays N, so its zero is new once and must be accepted again
        self.assertEqual(J.normalize("Fail: N"), "Fail: N")
        base = ["Removed N files, N directories (total of N MiB). N errors occurred."]
        self.assertEqual([x["line"] for x in J.sweep_lines({"update": "Removed 1 files, 2 directories (total of 3 MiB). 4 errors occurred."}, [], base)], [])
        got = J.sweep_lines({"update": "Removed 1 files, 2 directories (total of 3 MiB). 0 errors occurred."}, [], base + ["Fail: ZERO"])
        self.assertEqual([x["line"] for x in got], ["Removed N files, N directories (total of N MiB). ZERO errors occurred."])
        self.assertEqual(J.sweep_lines({"update": "Fail: 0"}, [], ["Fail: ZERO"]), [])
        self.assertEqual([x["line"] for x in J.sweep_lines({"update": "Fail: 2"}, [], ["Fail: ZERO"])], ["Fail: N"])

    def test_dates_weekday_and_month_names_go(self):
        """A date's names change by the day as its digits do: aeon's snapper line, accepted on a
        Thursday morning, came back new that afternoon and the next day (t2v-20261119T1609-5ed5)."""
        snapper = "Btrfs.cc(evalConfigInfo):115 qgroup '1/0' does not exist"
        days = ("Thu 19 Nov 2026 03:21:07 AM UTC <3> " + snapper, "Thu 19 Nov 2026 04:09:55 PM UTC <3> " + snapper,
                "Wed 2 Dec 2026 11:00:00 AM UTC <3> " + snapper, "Sunday 31 January 2027 01:02:03 pm UTC <3> " + snapper)
        want = "WDAY N MONTH N TIME UTC <N> Btrfs.cc(evalConfigInfo):N qgroup 'N/N' does not exist"
        for raw in days:
            self.assertEqual(J.normalize(raw), want, raw)
            self.assertEqual(J.normalize(want), want)
        pairs = (("Hardware Clock updated to Wed Nov 18 23:59:01 UTC 2026.", "Thu Nov 19 00:00:02 EST 2026",
                  "Hardware Clock updated to WDAY TIME UTC N.", "WDAY TIME EST N"),
                 ("cloud-init[812]: Cloud-init v. 25.1 finished at Tue, 17 Nov 2026 10:00:01 +0000.",
                  "cloud-init[90]: Cloud-init v. 25.1 finished at Mon, 7 Dec 2026 23:00:59 +0000.",
                  "cloud-init[N]: Cloud-init v. N.N finished at WDAY, N MONTH N TIME +N.", None),
                 ("NetBSD 10.1 (GENERIC) #0: Mon Dec 16 13:08:11 UTC 2024", "NetBSD 10.1 (GENERIC) #0: Tue Jan 7 13:08:11 UTC 2025",
                  "NetBSD N.N (GENERIC) #N: WDAY TIME UTC N", None),
                 ("ls: Wed Nov 18 12:01 x", "ls: Fri Dec 4 09:59 x", "ls: WDAY MONTH N N:N x", None),
                 ("Generation 4 Nov 18 2026 12:00:00 (current)", "Generation 5 Dec 1 2026 08:00:00 (current)",
                  "Generation N MONTH N N TIME (current)", None),
                 ("fsck.jfs version 1.1.15, 04-Mar-2011", "fsck.jfs version 1.1.16, 12-Sep-2024", "fsck.jfs version N.N.N, N-MONTH-N", None),
                 ("built Thursday, November 19, 2026", "built Friday, December 4, 2026", "built WDAY, MONTH N, N", None),
                 ("dmesg [Thu Nov 19 03:21:07 2026] x", "dmesg [Sat May 2 13:21:07 2026] x", "dmesg [WDAY TIME N] x", None))
        for a, b, want, also in pairs:
            na = J.normalize(a)
            self.assertEqual(na, want, a)
            self.assertEqual(J.normalize(b), also or want, b)
            self.assertEqual(J.normalize(na), na, a)

    def test_date_names_in_old_baselines_migrate(self):
        """A line as the normalizer made it before (the guest-baselines of 2026-11-19) comes out as
        the raw line does now, so sweep_lines keeps it accepted, whatever the day."""
        for old, raw in (("Thu N Nov N TIME AM UTC <N> Btrfs.cc(evalConfigInfo):N qgroup 'N/N' does not exist",
                          "Fri 20 Nov 2026 07:15:00 PM UTC <3> Btrfs.cc(evalConfigInfo):115 qgroup '1/0' does not exist"),
                         ("Wed TIME UTC N", "Sat Nov 21 01:00:00 UTC 2026"),
                         ("Universal Time is now: Tue TIME UTC N.", "Universal Time is now: Thu Nov 19 15:00:00 UTC 2026."),
                         ("Thu Nov N N:N", "Mon Jan 4 17:30"),
                         ("cloud-init[N]: Cloud-init v. N.N running 'init' at Tue, N Nov N TIME +N. Up N.N seconds.",
                          "cloud-init[7]: Cloud-init v. 25.1 running 'init' at Sun, 22 Nov 2026 09:00:00 +0000. Up 4.5 seconds."),
                         ("in-guest: Generation N Nov N N TIME (current) guix", "in-guest: Generation 9 Dec 2 2026 10:11:12 (current) guix"),
                         ("fsck.jfs version N.N.N, N-Mar-N", "fsck.jfs version 1.1.15, 04-Apr-2011")):
            self.assertEqual(J.normalize(old), J.normalize(raw), old)
            self.assertEqual(J.sweep_lines({"update": raw}, [], [old]), [], old)
        # a new day's line still differs from a baseline line that differs in more than its date
        got = J.sweep_lines({"update": "Fri 20 Nov 2026 07:15:00 PM UTC <3> Btrfs.cc(evalConfigInfo):115 qgroup '1/0' is broken"},
                            [], ["Thu N Nov N TIME AM UTC <N> Btrfs.cc(evalConfigInfo):N qgroup 'N/N' does not exist"])
        self.assertEqual([x["line"] for x in got], ["WDAY N MONTH N TIME UTC <N> Btrfs.cc(evalConfigInfo):N qgroup 'N/N' is broken"])

    def test_date_names_leave_words_alone(self):
        for s in ("Marking clocksource tsc unstable", "Monitoring 3 disks", "Decryption of 2 keys", "Separator 4",
                  "Noverlayfs 2", "Julia 1.10", "Thunar 4.20", "Augeas 1.14", "May I ask", "the Sun's 2 rays",
                  "may 3 files", "Mon-1 failed", "Sunday school", "Monday", "in March we", "Wednesday's 3",
                  "MON 3", "Mondays 4", "PM: hibernation: Registered nosave memory", "12:00:01 PM: suspend entry",
                  "12:00:01 AMD Ryzen", "12:00:01 PMU driver"):
            n = J.normalize(s)
            self.assertNotIn("WDAY", n, s)
            self.assertNotIn("MONTH", n, s)
            self.assertEqual(J.normalize(n), n, s)
        self.assertEqual(J.normalize("12:00:01 PM: suspend entry"), "TIME PM: suspend entry")
        self.assertEqual(J.normalize("12:00:01 AMD Ryzen"), "TIME AMD Ryzen")

    def test_two_runs_of_a_line_agree(self):
        a = "[    3.111] systemd[1]: run 2026-11-08 05:00:00 took 12ms abcdef0123"
        b = "[    9.222] systemd[1]: run 2026-11-09 06:11:00 took 7ms 0123456abc"
        self.assertEqual(J.normalize(a), J.normalize(b))


class LogSweep(unittest.TestCase):
    def test_no_baseline_means_every_line_is_new(self):
        r = J.sweep_lines({"update": "alpha 1\nbeta 2\n"}, [], None)
        self.assertEqual([x["line"] for x in r], ["alpha N", "beta N"])

    def test_seen_before_tag(self):
        r = J.sweep_lines({"update": "alpha 1\nbeta 2\n"}, [], None, older=["alpha 9\n"])
        self.assertEqual({x["line"]: x["seen_before"] for x in r}, {"alpha N": True, "beta N": False})

    def test_seen_before_is_for_the_reader_only(self):
        self.assertTrue(J.sweep_lines({"update": "alpha 1\n"}, [], None, older=["alpha 9\n"]))   # still new

    def test_baseline_and_known(self):
        r = J.sweep_lines({"update": "alpha 1\nbeta 2\nGet:1 http://x\n"}, J.known_filter({"all": [], "apt": ["^Get:N "]}, "apt"), ["alpha N"])
        self.assertEqual([x["line"] for x in r], ["beta N"])

    def test_nothing_is_added_without_accept(self):
        base = ["alpha N"]
        J.sweep_lines({"update": "beta 2\n"}, [], base)
        self.assertEqual(base, ["alpha N"])

    def test_known_lines_file(self):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            k = json.load(f)
        for pm, pats in k.items():
            for p in pats:
                if pm != "about":
                    __import__("re").compile(p)
        pats = J.known_filter(k, "apt")
        self.assertTrue(any(p.search(J.normalize("Get:1 http://deb.debian.org bookworm main")) for p in pats))
        for bad in ("E: Failed to fetch http://x", "error: failed to commit transaction", "[FAILED] Failed to start foo.service",
                    "dpkg: error processing package foo"):
            self.assertFalse(any(p.search(J.normalize(bad)) for p in pats), bad)


class HostLines(unittest.TestCase):
    """known-lines.json's host section and the normalizer's host-timing rules (overstrike, dots):
    the lines GuestTest2 passes 4-6 of 2026-11-18 (t2v-20261118T0617-4a11, -0942-226e,
    -1159-2749) found new on ~50 guests each, only because placement put the guest on a host
    whose CPU, firmware or speed it hadn't run on.  Raw, as journal.log, serial.log and update.log
    had them."""

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            cls.known = json.load(f)

    def left(self, pm, raw, baseline=()):
        return [x["line"] for x in J.sweep_lines({"journal": raw + "\n"}, J.known_filter(self.known, pm), list(baseline))]

    HOST = [
        # the Ryzen 5600H hosts (chopin, cinqcent) and every AMD host's firmware, in a systemd guest's journal
        "2026-11-18T11:30:16+00:00 kernel: amd_pstate: The CPPC feature is supported but currently disabled by the BIOS.",
        "2026-11-18T11:30:16+00:00 kernel: amd_pstate: the _CPC object is not present in SBIOS or ACPI disabled",
        "2026-11-18T11:30:16+00:00 kernel: Please enable it if your BIOS has the CPPC option.",
        "2026-11-18T10:08:28+00:00 kernel: Unstable clock detected, switching default tracing clock to \"global\"",
        "2026-11-18T10:08:28+00:00 kernel: If you want to keep using the local clock, then add:",
        "2026-11-18T10:08:28+00:00 kernel:   \"trace_clock=local\"",
        "2026-11-18T10:08:28+00:00 kernel: on the kernel command line",
        "2026-11-18T10:08:28+00:00 kernel: clocksource: Marking clocksource tsc unstable due to inter CPU skew",
        "2026-11-18T10:08:28+00:00 kernel: clocksource: CPU1      21220366004 < CPU0      21220368631 (cycles)",
        "2026-11-18T10:08:28+00:00 kernel: clocksource: Long readout interval, skipping watchdog check: cs_nsec: 1000437580 wd_nsec: 1000437434",
        "2026-11-18T10:08:28+00:00 kernel: x86 CPU feature dependency check failure: CPU0 has '18*32+31' enabled but '18*32+26' disabled. "
        "Kernel might be fine, but no guarantees.",
        "2026-11-18T10:08:29+00:00 kernel: acpi PNP0A03:00: fail to add MMCONFIG information, can't access extended configuration space under this bridge",
        "2026-11-18T10:08:43+00:00 chronyd[1130]: System clock wrong by 1.842105 seconds",
        "2026-11-18T10:08:43+00:00 chronyd[1130]: System clock was stepped by -1.842105 seconds",
        # a non-systemd Linux guest's serial console (gentoo, mx25)
        "[    0.101234] smpboot: CPU0: Intel(R) Core(TM) i3-10110U CPU @ 2.10GHz (family: 0x6, model: 0x8e, stepping: 0xc)",
        "[    0.101234] Spectre V2 : Mitigation: Enhanced / Automatic IBRS",
        "[    0.101234] Transient Scheduler Attacks: Mitigation: Clear CPU buffers",
        "[    0.101234] ITS: Mitigation: Aligned branch/return thunks",
        "[    0.101234] Performance Events: Skylake events, full-width counters, Intel PMU driver.",
        # a BSD's boot banner (choubox's Intel CPU, the Ryzens')
        "CPU: AMD Ryzen 5 5600H with Radeon Graphics          (3294.04-MHz K8-class CPU)",
        "  Origin=\"AuthenticAMD\"  Id=0xa50f00  Family=0x19  Model=0x50  Stepping=0",
        "  Structured Extended Features=0x219c07ab<FSGSBASE,TSCADJ,BMI1,AVX2,SMEP,BMI2,ERMS,INVPCID,RDSEED,ADX,SMAP,CLFLUSHOPT,CLWB,SHA>",
        "  Structured Extended Features2=0x40000000",
        "  VT-x: PAT,HLT,MTF,PAUSE,EPT,UG,VPID",
        "random: fast provider: \"Intel Secure Key Seed\"",
        "Setting up harvesting: PURE_RDSEED,RANDOMDEV,[CALLOUT],[UMA],[FS_ATIME],SWI,INTERRUPT,NET_NG,[NET_ETHER],NET_TUN,MOUSE,KEYBOARD,ATTACH,CACHED",
        "TSC clock: 2592000000 Hz, NOT invariant",
        "cpu0: Intel(R) Core(TM) i3-10110U CPU @ 2.10GHz, 2592.53 MHz, 06-8e-0c",
        "cpu0: AMD Ryzen 5 5600H with Radeon Graphics , id 0xa50f00",
        "cpu_rng: rdrand/rdseed",
        "CPU 0: vendor 'AMD' model name 'AMD Ryzen 5 7640HS w/ Radeon 760M Graphics '",
        # the BSD loader's console as the host's speed spins it: doubled, spinner between
        "|\b/\b-\b\\\b|\b/\b//bboooott//kkeerrnneell//zzffss..kkoo  -\b-\x1b[25;21Hssiizzee  00xx662288ccaa00  aatt  00xx2255555500000000",
        "\\\b|\b/\b-\b",
    ]

    def test_each_goes_for_every_guest(self):
        for pm in (None, "apt", "freebsd", "hbsd", "ips"):
            for x in self.HOST:
                self.assertEqual(self.left(pm, x), [], (pm, x))

    STAY = [
        # a kernel WARNING, BUG or oops stays, even one the host's CPU sets off (choubox's ITS thunks)
        "2026-11-18T10:08:28+00:00 kernel: CPA detected W^X violation: 8000000000000063 -> 0000000000000063 range: 0xffffffffc0a00000 - "
        "0xffffffffc0a00fff PFN 10ab3c",
        "2026-11-18T10:08:28+00:00 kernel: WARNING: arch/x86/mm/pat/set_memory.c:681 at __change_page_attr+0x5b0/0x5d0, CPU#0: swapper/0/1",
        "2026-11-18T10:08:28+00:00 kernel: ------------[ cut here ]------------",
        "2026-11-18T10:08:28+00:00 kernel: ---[ end trace 0000000000000000 ]---",
        "2026-11-18T10:08:28+00:00 kernel: BUG: unable to handle page fault for address: ffffb2c6c0b9b000",
        "2026-11-18T10:08:28+00:00 kernel: clocksource: timekeeping watchdog on CPU1: hpet wd-wd read-back delay of 1164ns",
        "2026-11-18T10:08:28+00:00 kernel: EXT4-fs error (device vda2): ext4_lookup:1855: inode #2: comm ls: deleted inode referenced: 12",
        "2026-11-18T10:08:43+00:00 chronyd[1130]: Fatal error : Could not read from helper : Connection reset by peer",
        "[    0.101234] RETBleed: WARNING: Spectre v2 mitigation leaves CPU vulnerable to RETBleed attacks, data leaks possible!",
        "2026-11-18T10:08:28+00:00 systemd[1]: chrony.service: Failed with result 'exit-code'.",
        "CPU: 0 UID: 0 PID: 1 Comm: swapper/0 Not tainted 6.18.3-arch1-1 #1 PREEMPT(full)",
        # a loader error stays, doubled or not
        "ccaann''tt  llooaadd  ''kkeerrnneell''",
        "|\b/\b-\bcan't load 'kernel'",
        "|-- table --|",
    ]

    def test_real_signal_stays(self):
        for x in self.STAY:
            self.assertEqual(len(self.left("apt", x)), 1, x)
            self.assertEqual(len(self.left("freebsd", x)), 1, x)

    def test_overstrike(self):
        self.assertEqual(J.overstrike("|\b/\b-\b\\\bLoading /boot/kernel/kernel"), "Loading /boot/kernel/kernel")
        self.assertEqual(J.overstrike("ab\b\bc"), "c")
        self.assertEqual(J.overstrike("\b\bx"), "x")
        a = "|\b/\b-\b\\\b|\b/boot/kernel/geom_eli.ko size 0x9c4a8 at 0x2b5c000"
        b = "-\b\\\b/boot/kernel/geom_eli.ko size 0x9c4a8 at 0x2b5c000"
        self.assertEqual(J.normalize(a), J.normalize(b))
        self.assertEqual(J.normalize(a), "/boot/kernel/geom_eli.ko size HEX at HEX")
        self.assertEqual(J.normalize(a, erase=False), "|/-\\|/boot/kernel/geom_eli.ko size HEX at HEX")

    def test_a_baseline_from_before_overstrike_still_counts(self):
        raw = "|\b/\b-\bLoading /platform/i86pc/amd64/boot_archive..."
        old = J.normalize(raw, erase=False)
        self.assertEqual(self.left("ips", raw, [old]), [])
        self.assertEqual(self.left("ips", raw, ["something else"]), ["Loading /platform/iNpc/amdN/boot_archive..."])
        # the old form never accepts a different line
        self.assertEqual(len(self.left("ips", "|\b/\b-\bLoading /platform/i86pc/amd64/unix failed", [old])), 1)

    def test_progress_dots(self):
        a, b = "Building module(s)........................ done.", "Building module(s)................................................ done."
        self.assertEqual(J.normalize(a), J.normalize(b))
        self.assertEqual(J.normalize(a), "Building module(s)... done.")
        self.assertEqual(J.normalize("Reading package lists... Done"), "Reading package lists... Done")
        self.assertEqual(J.normalize("cd .."), "cd ..")
        self.assertEqual(J.normalize("." * 180), "...")
        # a baseline line from before still counts (sweep_lines renormalizes the baseline)
        self.assertEqual(self.left("apt", b, [J.normalize(a, erase=False).replace("...", "." * 24)]), [])

    def test_systemds_orphan_unit_id(self):
        a = ("2026-11-18T10:08:28+00:00 systemd[1]: Unit file for 'systemd-udevd-control.socket' was overridden by a symlink to "
             "'systemd-udevd-varlink.socket'. Synthesized orphan unit 'orphaned-r1dd3faf2530d424881fc46c37a9a5fa7.socket'.")
        b = a.replace("1dd3faf2530d424881fc46c37a9a5fa7", "6f2cc4d3e9ff1b2c7fe0f8a1b2c3d4e5")
        na = J.normalize(a)
        self.assertEqual(na, J.normalize(b))
        self.assertIn("'orphaned-rHEX.socket'", na)
        self.assertEqual(J.normalize(na), na)
        # what the normalizer made of it before (digits N) comes out the same
        self.assertEqual(J.normalize(a.replace("1dd3faf2530d424881fc46c37a9a5fa7", "rNddNfafNdNfcNcNaNaNfaN"[1:])), na)

    def test_stable(self):
        for x in self.HOST + self.STAY:
            n = J.normalize(x)
            self.assertEqual(J.normalize(n), n, x)

    CHURN = {
        # Rocky's dnf4 download progress: the speed's unit is the mirror's and the host's
        "dnf": ["(12/41): kernel-modules-core-6.12.0-55.41.1.el10_0.x86_64.rpm  1.2 MB/s |  31 MB     00:25",
                "(3/41): openssl-fips-provider-3.0.7-6.el10.x86_64 900 kB/s | 9.6 kB 00:00", "Rocky Linux 10 - Extras  2.1 kB/s | 1.9 kB     00:00"],
        "pacman": ["core/linux-firmware-broadcom 20251111-1 20251125-1 -0.01 MiB", "extra/intel-ucode 20251111-1 20251112-1 0.00 MiB"],
        "freebsd": ["Fetching 872 patches.....10....20....30....40....50....60....70....80 done.", "Fetching 2 metadata patches.. done."],
        "tukit": ["( 3/12) Installing: systemd-259.2-1.1.x86_64 [....done]", "Retrieving: tukit-4.8.3-1.1.x86_64.rpm [..done (1.1 KiB/s)]",
                  "(7/12) Executing postin script for: ucode-intel-20251111-1.1.x86_64 [..done]", "Preloading: ucode-intel-20251111-1.1.x86_64.rpm [done]"],
    }

    def test_update_churn_goes(self):
        for pm, lines in self.CHURN.items():
            for x in lines:
                self.assertEqual(self.left(pm, x), [], (pm, x))
        for pm, x in (("dnf", "Error: Failed to download metadata for repo 'extras': Cannot download repomd.xml"),
                      ("pacman", "error: failed retrieving file 'git-2.52.0-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : Operation too slow"),
                      ("freebsd", "Fetching 872 patches.....10....20 failed."),
                      ("tukit", "Retrieving: foo-1.0.rpm [Error: not found]")):
            self.assertEqual(len(self.left(pm, x)), 1, (pm, x))


class Verdicts(unittest.TestCase):
    def test_limit_classed_and_new(self):
        d = {"after:boot-state": J.Need("LIMIT", None, ["down newsyslog"])}
        needs = {"after:boot-state": "LIMIT"}
        self.assertEqual(J.apply_limits(needs, d, {})["after:boot-state"], "LIMIT-NEW")
        cl = {"after:boot-state": {"lines": ["down newsyslog"], "why": "w"}}
        self.assertEqual(J.apply_limits(needs, d, cl)["after:boot-state"], "LIMIT")

    def test_a_different_standing_line_stays_new(self):
        d = {"after:boot-state": J.Need("LIMIT", None, ["down other"])}
        cl = {"after:boot-state": {"lines": ["down newsyslog"], "why": "w"}}
        self.assertEqual(J.apply_limits({"after:boot-state": "LIMIT"}, d, cl)["after:boot-state"], "LIMIT-NEW")

    def test_pass(self):
        self.assertEqual(J.verdict_of({"a": "PASS", "b": "LIMIT", "c": "SKIP"}), ("PASS", "pass", False))

    def test_to_class_only(self):
        self.assertEqual(J.verdict_of({"logs": "DIFF"}), ("FAIL", "fail", True))
        self.assertEqual(J.verdict_of({"logs": "DIFF", "after:x": "LIMIT-NEW"}), ("FAIL", "fail", True))
        self.assertEqual(J.verdict_of({"logs": "DIFF", "try": "FAIL"}), ("FAIL", "fail", False))

    def test_harness(self):
        self.assertEqual(J.verdict_of({"try": "FAIL"}, "no boot"), ("HARNESS", "harness", False))

    def test_feeds_only_fail_needs(self):
        self.assertEqual(J.only_fail_needs({"a": "FAIL", "b": "LIMIT-NEW", "c": "DIFF"}), {"a": "FAIL"})


class Flakes(unittest.TestCase):
    def flakes(self):
        with open(os.path.join(REPO, "testvm/test2/guest/flakes.json"), encoding="utf-8") as f:
            return json.load(f)

    def test_tail_matches(self):
        self.assertIsNotNone(J.match_flake("debian12", ["E: Failed to fetch http://x  Connection failed"], self.flakes()))

    def test_snap_store_in_transit(self):
        """snap's Go url.Error for the store or its CDN (ubuntu26-zfs, ubuntu26-raid, GuestTest2
        t2v-20261118T1426-76be attempt 1): a flake once in-guest.sh's 10 tries ran out."""
        for tail in (['- Monitoring snaps "core24", "snapd" to determine whether extra refresh steps are required'
                      ' (Post "https://api.snapcraft.io/v2/snaps/refresh": net/http: request canceled while waiting'
                      ' for connection (Client.Timeout exceeded while awaiting headers))', "in-guest: snap refresh failed"],
                     ['- Download snap "hwctl" (131) from channel "latest/stable/ubuntu-26.04" (Get "https://api.snapcraft.io'
                      '/api/v1/snaps/download/9gTfXKJi0rgBnay9fPx90keffqR2l9fX_131.snap": read tcp 10.0.2.15:43138->'
                      '185.125.190.109:443: read: connection reset by peer)', "in-guest: snap refresh failed"],
                     ['error: cannot list updates: Get "https://canonical-lgw01.cdn.snapcraftcontent.com/x.snap": EOF',
                      "in-guest: snap refresh --list failed (1)"]):
            with self.subTest(tail=tail[0][:50]):
                f = J.match_flake("ubuntu26-zfs", tail, self.flakes())
                self.assertIsNotNone(f)
                self.assertIn("snapcraft", f["pattern"])
        # the store's own refusals, and another host's url.Error, aren't
        for tail in ('error: cannot refresh "hwctl": snap "hwctl" has running apps (hwctl)',
                     'error: cannot install "x": Get "https://example.com/x": EOF'):
            self.assertIsNone(J.match_flake("ubuntu26-zfs", [tail], self.flakes()), tail)

    def test_a_repository_without_its_release_file(self):
        """apt's other words for a mirror that is down: InRelease and Release both answered 502
        (neon24, GuestTest2 t2v-20261231T1624-089d attempt 1)."""
        tail = ["Ign:6 http://archive.neon.kde.org/user noble Release", "Err:6 http://archive.neon.kde.org/user noble Release",
                "  502  Bad Gateway [IP: 79.127.178.57 80]", "Updating KDE neon pins... Done", "Reading package lists...",
                "E: The repository 'http://archive.neon.kde.org/user noble Release' no longer has a Release file."]
        self.assertIsNotNone(J.match_flake("neon24", tail, self.flakes()))
        # an unsigned repository is no outage
        self.assertIsNone(J.match_flake("neon24", ["E: The repository 'http://x noble Release' is not signed."], self.flakes()))

    def test_only_the_tail(self):
        log = ["E: Failed to fetch http://x"] + ["ok"] * 100 + ["in-guest: dist-upgrade failed"]
        self.assertIsNone(J.match_flake("debian12", log[-8:], self.flakes()))

    def test_every_entry_says_why(self):
        for f in self.flakes():
            self.assertTrue(f.get("why") and f.get("ref") and f.get("pattern"))

    def test_no_real_failure_matches(self):
        for tail in ("dpkg: error processing package foo", "error: failed to commit transaction (conflicting files)",
                     "the update failed (exit status 1)", "kernel panic"):
            self.assertIsNone(J.match_flake("debian12", [tail], self.flakes()), tail)


class FreezeLines(unittest.TestCase):
    """What the OtterGrind1 freeze (GuestTest2 t2v-20261120T0601-2cfb) found new only because a value
    or the host's timing changed: a kernel's hex PFN (proxmox9), the BSD loaders' cut escape
    sequences (ghostbsd26-zfs, freebsd15, hardenedbsd15), OpenBSD's floppy probe inside an rc line
    (openbsd8, openbsd8-crypt).  Raw, as the guests' journal.log and serial.log had them."""

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(REPO, "testvm/test2/guest/known-lines.json"), encoding="utf-8") as f:
            cls.known = json.load(f)

    def left(self, pm, raw, baseline=(), src="serial"):
        return [x["line"] for x in J.sweep_lines({src: raw}, J.known_filter(self.known, pm), list(baseline))]

    WX = ("2026-11-20T07:35:16+00:00 kernel: CPA detected W^X violation: 8000000000000123 -> 0000000000000123 range: "
          "0xffffffffc0200000 - 0xffffffffc0200fff PFN {}")

    def test_a_pfn_is_hex(self):
        forms = {J.normalize(self.WX.format(p)) for p in ("5a00", "1800", "1e00", "2f5a3", "10ab3c")}
        self.assertEqual(forms, {"TIME kernel: CPA detected W^X violation: HEX -> HEX range: HEX - HEX PFN HEX"})
        # the W^X line accepted before as PFN N (proxmox9's baseline) takes the PFN 5a00 one
        old = "TIME kernel: CPA detected W^X violation: HEX -> HEX range: HEX - HEX PFN N"
        self.assertEqual(self.left("apt", self.WX.format("5a00") + "\n", [old], "journal"), [])
        # a word after PFN stays a word
        self.assertEqual(J.normalize("PFN table full"), "PFN table full")
        self.assertEqual(J.normalize("PFN bad"), "PFN bad")

    # ghostbsd26-zfs (cinqcent), ghostbsd26: the loader's two RIS ("\x1b←cc") and the efi console's
    # backspace as a cursor move ("-\x1b[01;01H"), a \r cutting the line after the "["
    GBZ = "/\b-\b\\\b|\b\x1b←cc/\b-\b\\\b|\b/\b-\b\x1b[1;1H-\x1b[01;01H["
    GBZ_MENU = ("/\b-\b\\\b|\b\x1b←cc/\b-\b\\\b|\b/\b-\b\x1b[1;1H-\x1b[01;01H[[EEnntteerr]]  bboooott  nnooww,,  aannyy  "
                "ootthheerr  k\x1b[01;29Hk\x1b[01;30Heeyy  ffoorr  bboooott  mmeennuu......  33 \x1b[25;1H ")
    GB_MENU = ("-\b\x1b←cc\\\b|\b\x1b[1;1H|\x1b[01;01H[[EEnntteerr]]  bboooott  nnooww,,  aannyy  ootthheerr  kkeeyy  ffoorr  "
               "bboooott  mmeennuu......  33 \x1b[25;1H ")
    # freebsd15 (choubox): comconsole's ESC [ J cut by OVMF's sequences and a spinner character
    FB = ["/\b-\b\\\b|\b\x1b←cc/\b-\b\\\b|\b/\b-\b\x1b[H\x1b[-\x1b[01;01H\x1b[0;30m\x1b[2JJ\\\b\x1b[9;45H  \x1b[31m```"
          "                        \x1b[31;1m`\x1b[31m\x1b[10;45H s` `.....---...\x1b[31;1m....--.```   -/\x1b[31m\x1b[11;45H +o   .--`",
          "|\b\x1b←cc/\b-\b\\\b|\b/\b-\b\x1b[H\x1b[-\x1b[01;01H\x1b[0;30m\x1b[2JJ\\\b\x1b[9;45H  \x1b[31m```"
          "                        \x1b[31;1m`\x1b[31m\x1b[10;45H s` `.....---...\x1b[31;1m....--.```   -/\x1b[31m\x1b[11;45H +o   .--`"]
    # hardenedbsd15 (choubox): once a spinner character and a stray ESC [ inside it, once not
    HB = ["-\b\x1b←cc\\\b|\b|\x1b[23;03H\x1b[H\x1b[\x1b[01;01H\x1b[0;30m\x1b[2JJ/\b\x1b[9;47H\x1b[mdUtPUzJxc21rZmUzOGtFdVhMaW1QKzdY",
          "-\b\x1b←cc\\\b|\b\x1b[H\x1b[|\x1b[01;01H\x1b[0;30m\x1b[2JJ/\b\x1b[9;47H\x1b[mdUtPUzJxc21rZmUzOGtFdVhMaW1QKzdY"]
    MENU = "[[EEnntteerr]] bboooott nnooww,, aannyy ootthheerr kkeeyy ffoorr bboooott mmeennuu... N"
    SEABIOS = "\x1bc\x1b[?7l\x1b[2J\x1b[0mSeaBIOS (version 1.17.0-debian-1.17.0-1~bpo13+1)"

    def test_cut_escapes_come_out(self):
        self.assertEqual(J.normalize(self.GBZ), "[")
        self.assertEqual(J.normalize(self.GBZ_MENU), self.MENU)
        self.assertEqual(J.normalize(self.GB_MENU), self.MENU)
        self.assertEqual({J.normalize(x) for x in self.FB}, {"``` ` s` `...---...--.``` -/ +o .--`"})
        self.assertEqual({J.normalize(x) for x in self.HB}, {"dUtPUzJxcNrZmUzOGtFdVhMaWNQKzdY"})
        self.assertEqual(J.normalize(self.SEABIOS), "SeaBIOS (version N.N.N-debian-N.N.N-N~bpoN+N)")
        # OVMF's ESC [=3h is a whole CSI
        self.assertEqual(J.normalize("\x1b[=3h\x1b[=3hBdsDxe: loading Boot0001"), "BdsDxe: loading BootN")
        self.assertEqual(J.escapes("ab\x1b[1;1Hc"), "abc")
        # a "←" that isn't OVMF's ESC stays, and so does a spinner character before any other move
        self.assertEqual(J.normalize("a ← b"), "a ← b")
        self.assertEqual(J.normalize("x -\x1b[5;1Hy"), "x -y")

    def test_stable(self):
        for x in [self.GBZ, self.GBZ_MENU, self.GB_MENU, self.SEABIOS, "←\b←cc", "←x\bc"] + self.FB + self.HB:
            n = J.normalize(x)
            self.assertEqual(J.normalize(n), n, repr(x))

    def test_the_freebsd_logo_goes_whole(self):
        for x in self.FB:
            self.assertEqual(self.left("freebsd", x + "\n"), [], repr(x))

    def test_a_baseline_from_before_escapes_still_counts(self):
        # ghostbsd26-zfs's and openbsd8's baselines as the freeze's lines were accepted
        self.assertEqual(J.normalize(self.GBZ, rejoin=False), "←cc-[")
        self.assertEqual(self.left("ghostbsd", self.GBZ + "\n", ["←cc-["]), [])
        self.assertEqual(self.left("openbsd", self.SEABIOS + "\n", ["cSeaBIOS (version N.N.N-debian-N.N.N-N~bpoN+N)"]), [])
        self.assertEqual(self.left("ghostbsd", self.GBZ + "\n", ["something else"]), ["["])
        # the old form never accepts a different line
        err = "-\b\x1b←cc\\\b|\b\x1b[1;1H|\x1b[01;01Hccaann''tt  llooaadd  ''kkeerrnneell''"
        self.assertEqual(len(self.left("ghostbsd", err + "\n", ["←cc-["])), 1)
        self.assertEqual(self.left("ghostbsd", err + "\n", []), ["ccaann''tt llooaadd ''kkeerrnneell''"])

    # openbsd8 (choubox) and openbsd8-crypt (cage): the probe inside an rc line, the kernel's \n,
    # the tty's \r, then the rest of the rc line
    RC = "reordering: ld.so libc libcrypto ssh-agent smtpd-ca smtpd-control smtpd-dispatcher smtpd-lka smtpd-queue smtpd-scheduler sshd-auth sshd-session httpd smtpd sshd."
    FD = "fd0 at fdc0 drive 1: density unknown"
    OB = ["starting network\r\nreordering:fd0 at fdc0 drive 1: density unknown\n\r ld.so libc libcrypto ssh-agent smtpd-ca smtpd-control "
          "smtpd-dispatcher smtpd-lka smtpd-queue smtpd-scheduler sshd-auth sshd-session httpd smtpd sshd.\r\nstarting early daemons: "
          "syslogd pflogd ntpd.\r\n",
          "starting network\r\nreordering: ld.so libc libcrypto ssh-agent smtpd-ca smtpd-controlfd0 at fdc0 drive 1: density unknown\n\r"
          " smtpd-dispatcher smtpd-lka smtpd-queue smtpd-scheduler sshd-auth sshd-session httpd smtpd sshd.\r\nstarting early daemons: "
          "syslogd pflogd ntpd.\r\n",
          "starting network\r\nreordering: ld.so libc libcrypto ssh-agent smtpd-ca smtpd-control smtpd-dispatcher smtpd-lka smtpd-queue "
          "smtpd-scheduler sshd-auth sshd-session httpd smtpd sshdfd0 at fdc0 drive 1: density unknown\n\r.\r\nstarting early daemons: "
          "syslogd pflogd ntpd.\r\n",
          "starting network\r\nreordering: ld.so libc libcrypto ssh-agent smtpd-ca smtpd-control smtpd-dispatcher smtpd-lka smtpd-queue "
          "smtpd-scheduler sshd-auth sshd-session httpd smtpd sshd.\r\nstarting early daemons: syslogd pflogd ntpdfd0 at fdc0 drive 1: "
          "density unknown\n\r.\r\n"]

    def test_a_late_probe_is_its_own_line(self):
        want = {"starting network", self.RC, "fdN at fdcN drive N: density unknown", "starting early daemons: syslogd pflogd ntpd."}
        for t in self.OB:
            self.assertEqual(J.normalized_set(t), want, repr(t))
            self.assertEqual(J.unsplice(J.unsplice(t)), J.unsplice(t))
        # alone already, or no probe: as it was
        alone = "starting network\r\n" + self.FD + "\n\r" + self.RC + "\r\n"
        self.assertEqual(J.unsplice(alone), alone)
        self.assertEqual(J.unsplice("a\r\nb\r\n"), "a\r\nb\r\n")
        # a probe line with a prefix of its own is whole: a syslog file's (\n) and NetBSD's
        # console's (a timestamp, \r\n) keep their next line as it is
        for t in ("Nov 20 12:00:01 obsd /bsd: " + self.FD + "\nNov 20 12:00:01 obsd /bsd: wsdisplay0 at vga1 mux 1\n",
                  "[   1.0101218] fd0 at fdc0 drive 0: 1.44MB, 80 cyl, 2 head, 18 sec\r\n[   1.0383561] wd0 at atabus0 drive 0\r\n"):
            self.assertEqual(J.unsplice(t), t, repr(t))
        # every boot's lines are the same, whatever the host's timing
        base = sorted(want)
        for t in self.OB:
            self.assertEqual(self.left("openbsd", t, base), [], repr(t))

    def test_a_probe_accepted_spliced_counts_alone(self):
        # openbsd8's baseline had the probe only inside rc lines
        old = ["reordering: ld.so libc libcrypto ssh-agent smtpd-ca smtpd-controlfdN at fdcN drive N: density unknown",
               "starting network", self.RC, "starting early daemons: syslogd pflogd ntpd."]
        self.assertEqual(self.left("openbsd", self.OB[0], old), [])
        # a different kernel line in the same place stays new
        other = self.OB[0].replace(self.FD, "fd0 at fdc0 drive 1: I/O error")
        self.assertEqual(self.left("openbsd", other, old), ["fdN at fdcN drive N: I/O error"])


class Grades(unittest.TestCase):
    PASS = {"verdict": "PASS", "needs": {"try": "PASS"}}

    def test_each(self):
        self.assertEqual(J.grade("debian12", self.PASS, True, True, True), "solid")
        self.assertEqual(J.grade("debian12", self.PASS, True, False, True), "usable")
        lim = {"verdict": "PASS", "needs": {"try": "PASS", "after:boot-state": "LIMIT"}}
        self.assertEqual(J.grade("debian12", lim, True, True, True), "usable")
        self.assertEqual(J.grade("debian12", {"verdict": "FAIL", "needs": {"try": "FAIL"}}, True, True, True), "unusable")
        self.assertEqual(J.grade("manjaro", self.PASS, False, True, True), "not covered")
        self.assertEqual(J.grade("redox", self.PASS, False, True, True), "offline-only")
        self.assertEqual(J.grade("sculpt2610", self.PASS, True, True, True), "offline-only")
        self.assertEqual(J.grade("qubes43", self.PASS, True, True, True), "offline-only")
        self.assertEqual(J.grade("debian12", None, True, True, False), "unverified")
        self.assertEqual(J.grade("debian12", self.PASS, True, True, False), "unverified")


if __name__ == "__main__":
    unittest.main()
