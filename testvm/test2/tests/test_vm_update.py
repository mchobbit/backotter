"""V1 (package K2): vm-update's merge rule, gate, hooks, fleet lock, RAM rules and merges,
in-guest.sh's steps and sections, pkgset.sh under stub commands, and fingerprint.py over the
corpus dumps.  No VM, no ssh and no host: everything that would be one is a stand-in."""

import contextlib
import copy
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import select
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import textwrap
import threading
import time
import types
import unittest
import warnings
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
T2 = TESTS.parent
TESTVM = T2.parent
REPO = TESTVM.parent
FIX = TESTS / "fixtures" / "v1"
CORPUS = REPO / "holt" / "tests" / "corpus"


def load_vm_update():
    loader = importlib.machinery.SourceFileLoader("vm_update_under_test", str(TESTVM / "vm-update"))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


def load_fingerprint():
    spec = importlib.util.spec_from_file_location("fingerprint_under_test", TESTVM / "update" / "fingerprint.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


VU = load_vm_update()
FP = load_fingerprint()
JUDGE = FP.load_judge()

GUESTS = {"debian12": "dpkg", "fedora44": "rpm", "arch": "pacman", "alpine324": "apk", "void-musl": "xbps",
          "aerynos": "moss", "nixos2605": "nixos", "freebsd15": "freebsd", "hardenedbsd15": "hardenedbsd",
          "ghostbsd26": "freebsd", "netbsd11": "netbsd", "alpinebsd": "alpinebsd", "openbsd8": "openbsd",
          "dragonfly6": "dragonfly", "omnios58": "illumos", "haiku6": "haiku"}


def dump_of(guest):
    with open(CORPUS / guest / "src.json", encoding="utf-8") as f:
        return json.load(f)


def pkgset_of(guest):
    return (FIX / "pkgset" / f"{guest}.txt").read_text()


def build(guest, dump=None, pkgset=None):
    return FP.build(dump if dump is not None else dump_of(guest), pkgset if pkgset is not None else pkgset_of(guest), JUDGE)


class TempDir(unittest.TestCase):
    def setUp(self):
        warnings.simplefilter("ignore", ResourceWarning)   # a Guest keeps its log and lock open for life
        self.tmp = Path(os.path.realpath(tempfile.mkdtemp(prefix="vmu-")))
        self.addCleanup(shutil.rmtree, self.tmp, True)


# --- the merge rule ----------------------------------------------------------------------------

A = "base pm dpkg\npkg e2fsprogs 1.47.0-2 amd64\npkg hello 2.10-3 amd64\n"


class TestMergeRule(unittest.TestCase):
    def test_same_sets_no_merge(self):
        d = VU.merge_decision(A, "pkg hello 2.10-3 amd64\nbase pm dpkg\n\npkg e2fsprogs 1.47.0-2 amd64\n", [])
        self.assertFalse(d["decided"])
        self.assertFalse(d["pkg_changed"])
        self.assertFalse(d["unknown"])
        self.assertEqual(d["why"], "nothing changed")

    def test_a_version_moved(self):
        d = VU.merge_decision(A, A.replace("2.10-3", "2.10-4"), [])
        self.assertTrue(d["decided"])
        self.assertTrue(d["pkg_changed"])
        self.assertEqual(d["packages"], 1)

    def test_a_package_gone(self):
        self.assertTrue(VU.merge_decision(A, "base pm dpkg\npkg e2fsprogs 1.47.0-2 amd64\n", [])["decided"])

    def test_a_step_alone_merges(self):
        d = VU.merge_decision(A, A, ["rc.conf: IPv4 first"])
        self.assertTrue(d["decided"])
        self.assertFalse(d["pkg_changed"])
        self.assertEqual(d["steps"], ["rc.conf: IPv4 first"])

    def test_unknown_either_side_merges(self):
        for before, after in ((A, "unknown no listing for Plan9\n"), ("unknown x\n", A), ("unknown\n", "unknown\n")):
            d = VU.merge_decision(before, after, [])
            self.assertTrue(d["decided"], (before, after))
            self.assertTrue(d["unknown"])
            self.assertFalse(d["pkg_changed"])

    def test_an_empty_or_garbled_listing_is_unknown(self):
        self.assertTrue(VU.merge_decision(A, "", [])["unknown"])
        self.assertTrue(VU.merge_decision(A, "   \n", [])["unknown"])
        self.assertTrue(VU.merge_decision(A, A + "bash: moss: not found\n", [])["unknown"])

    def test_the_gate_starts_unset(self):
        self.assertIsNone(VU.merge_decision(A, A, [])["gate"])


class TestSteps(unittest.TestCase):
    def test_parse(self):
        out = textwrap.dedent("""\
            in-guest: Linux 6.1.0 x86_64
            in-guest: step: unfreezing: /etc/x from a to b
            Get:1 http://deb.debian.org in-guest: step: not at a line's start
            in-guest: updated
            in-guest: step:   sysupgrade.conf: the daily
            """)
        self.assertEqual(VU.parse_steps(out), ["unfreezing: /etc/x from a to b", "sysupgrade.conf: the daily"])

    def test_no_steps(self):
        self.assertEqual(VU.parse_steps("in-guest: updated\nin-guest: NILFS: 3 MiB free\n"), [])


class TestUsage(unittest.TestCase):
    def test_usage_is_the_docstrings(self):
        """argparse's USAGE is the docstring's Usage paragraph, which only --help reads (GuestTest2's
        keys leave the docstring out: keys.python_code)."""
        self.assertEqual(VU.__doc__.split("\n\n")[1], "Usage: " + VU.USAGE)


class TestInGuest(unittest.TestCase):
    TEXT = (TESTVM / "update" / "in-guest.sh").read_text()
    NAMES = {"prologue", "NixOS", "Guix", "Linux.portage", "Linux.slackpkg", "Linux.abroot", "Linux.steamos", "Linux.common", "Linux.apt", "Linux.ostree",
             "Linux.urpmi", "Linux.pclos", "Linux.dnf", "Linux.pacman",
             "Linux.tukit", "Linux.zypper", "Linux.snapcore", "Linux.sysupdate",
             "Linux.xbps", "Linux.apk", "Linux.eopkg", "Linux.moss", "FreeBSD", "DragonFly", "OpenBSD", "NetBSD", "SunOS",
             "Haiku", "Redox"}

    def sections(self):
        out, cur = {}, None
        for line in self.TEXT.splitlines():
            m = re.match(r"\s*# t2-section: (\S+)\s*$", line)
            if m:
                cur = m[1]
                out.setdefault(cur, [])
            elif cur:
                out[cur].append(line)
        return {k: "\n".join(v) for k, v in out.items()}

    def test_every_name_and_no_other(self):
        self.assertEqual(set(self.sections()), self.NAMES)

    def test_blocks_carry_their_package_manager(self):
        s = self.sections()
        for name, needle in (("Linux.apt", "snapshot.ubuntu.com"), ("Linux.apt", "Devuan's"), ("Linux.apt", "nilfs2"),
                             ("Linux.common", "zfs-list.cache"), ("Linux.common", "if has apt-get && has dpkg-query; then"),
                             ("Linux.pacman", "geo.mirror.pkgbuild.com"), ("Linux.pacman", "Artix's mirrors"),
                             ("Linux.common", "@factory"), ("Linux.common", "elif has pacman"),
                             ("Linux.common", "fedora-updates.repo"), ("Linux.dnf", "vault"), ("Linux.common", "has dnf"),
                             ("Linux.common", "/run/ostree-booted"), ("Linux.ostree", "rpm-ostree upgrade"),
                             ("Linux.ostree", "rpm-ostree cleanup -b -m"),
                             ("Linux.zypper", "history"), ("Linux.zypper", "install DVD"), ("Linux.common", "has zypper"),
                             ("Linux.moss", "unstable stream"), ("Linux.common", "has moss"),
                             ("Linux.common", "^ID=mageia$"), ("Linux.urpmi", "urpmi --auto --auto-update"),
                             ("Linux.urpmi", "remove-old-kernels -a -m -n 2"), ("Linux.urpmi", "install DVD's media"),
                             ("Linux.common", "^ID=pclinuxos$"), ("Linux.pclos", "dnf -y distro-sync --refresh"),
                             ("Linux.common", "has eopkg"), ("Linux.eopkg", "LC_ALL=C.UTF-8 eopkg up -y"), ("Linux.eopkg", "eopkg dc"),
                             ("Linux.common", "has xbps-install"), ("Linux.apk", "apk upgrade"),
                             ("prologue", "/etc/gentoo-release"), ("Linux.portage", "emerge --sync"),
                             ("Linux.portage", "emerge -puDN"), ("Linux.portage", "emerge -uDNg"),
                             ("Linux.portage", "emerge --depclean"),
                             ("prologue", "/etc/slackware-version"), ("Linux.slackpkg", "upgrade-all"),
                             ("Linux.slackpkg", "lilo"), ("Linux.slackpkg", "EFI/Slackware"),
                             ("prologue", "/usr/share/abroot/abroot.json"), ("Linux.abroot", "abroot upgrade </dev/null"),
                             ("Linux.abroot", "No update available"), ("Linux.abroot", "vanilla-updates.timer"),
                             ("Linux.common", "/etc/os-release"), ("Linux.common", "no package manager found"),
                             ("prologue", "step() {"), ("prologue", 'say "updated"'), ("prologue", "no updater for"),
                             ("NixOS", "nixos-rebuild"), ("FreeBSD", "freebsd-update"), ("DragonFly", "buildworld"),
                             ("OpenBSD", "syspatch"), ("NetBSD", "sysupgrade"), ("SunOS", "pkg update"),
                             ("Haiku", "pkgman"), ("Redox", "pkg --yes update")):
            self.assertIn(needle, s[name], name)

    def test_slackpkg_before_the_others(self):
        """A full Slackware has rpm (series ap): its branch comes before
        Linux.common's package managers, as Portage's does."""
        t = self.TEXT
        self.assertLess(t.index("# t2-section: Linux.portage"), t.index("# t2-section: Linux.slackpkg"))
        self.assertLess(t.index("# t2-section: Linux.slackpkg"), t.index("# t2-section: Linux.common"))

    def test_abroot_before_apt(self):
        """Vanilla OS: its read-only root has no apt or dpkg (and its image may have apt
        again some day), so ABRoot's branch comes before Linux.common's; never --force.  It
        runs no apt: it only masks apt's timers (apt-daily.timer, apt-daily-upgrade.timer)."""
        t = self.TEXT
        self.assertLess(t.index("# t2-section: Linux.abroot"), t.index("# t2-section: Linux.common"))
        code = "\n".join(l for l in self.sections()["Linux.abroot"].splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("--force", code)
        self.assertNotRegex(code, r"\b(apt|apt-get|apt-cache|dpkg|lpkg)\s")
        self.assertIn("for t in apt-daily.timer apt-daily-upgrade.timer; do", code)

    def test_ostree_before_dnf(self):
        """An image-mode system has dnf too, which can't change its /usr: the
        ostree branch has to come first, and never cleans up the rollback."""
        t = self.TEXT
        self.assertLess(t.index('elif [ -e /run/ostree-booted ] && has rpm-ostree; then'), t.index("elif has dnf && "))
        code = "\n".join(l for l in self.sections()["Linux.ostree"].splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("cleanup -r", code)
        self.assertNotIn("dnf", code)

    def test_portage_first_and_its_allowlist_is_the_builds(self):
        """Gentoo's section comes before every other Linux package manager's (a Gentoo may have
        dpkg or rpm emerged), and allows the source builds bootstrap/gentoo.sh does."""
        t = self.TEXT
        self.assertLess(t.index("# t2-section: Linux.portage"), t.index("# t2-section: Linux.common"))
        want = re.findall(r'^SOURCE_OK="([^"]*)"$', (TESTVM / "bootstrap" / "gentoo.sh").read_text(), re.M)
        got = re.findall(r'^\s*SOURCE_OK="([^"$]*)"$', self.sections()["Linux.portage"], re.M)
        self.assertEqual(len(want), 1)
        self.assertEqual(got, want)
        # what each guest ends up with: dbus is systemd's only, the microcode gentoo-btrfs's,
        # pyelftools systemd[boot]'s, and ugrd gentoo-ugrd's
        dbus, elf = ["sys-apps/dbus"], ["dev-python/pyelftools"]
        ucode = ["sys-firmware/intel-microcode", "sys-apps/iucode_tool"]
        for init, layout, vdb, more in (
                ("openrc", "efi-lvm", {}, []), ("openrc", "efi-luks-lvm", {}, []),
                ("openrc", "efi-luks-btrfs", self.UGRD, ["sys-kernel/ugrd"]),
                ("openrc", "efi-btrfs", self.UCODE, ucode), ("systemd", "luks-esp", self.systemd_use("cryptsetup"), dbus),
                ("systemd", "efi-root", self.systemd_use("boot"), dbus + elf), ("systemd", "efi-uki", self.systemd_use("boot"), dbus + elf)):
            with self.subTest(init=init, layout=layout):
                ok = self.source_ok(init == "systemd", vdb)
                self.assertEqual(ok, self.bootstrap_source_ok(init, layout))
                self.assertEqual(ok, want[0].split() + more)
        # other packages' names and USE flags that only look alike
        for vdb in ({"sys-firmware/intel-microcode-tools-1": "initramfs"}, {"sys-kernel/ugrd-extras-1": ""}, {"sys-apps/systemd-utils-261.2": "boot udev"},
                    self.systemd_use("kernel-install boot-test")):
            self.assertEqual(self.source_ok(False, vdb), want[0].split(), vdb)
        sed = r"sed -E '([^']*)'"
        self.assertEqual(re.findall(sed, self.sections()["Linux.portage"]),
                         re.findall(sed, (TESTVM / "bootstrap" / "gentoo.sh").read_text()))

    UCODE = {"sys-firmware/intel-microcode-20261110_p20261111": "abi_x86_64 amd64 initramfs"}
    UGRD = {"sys-kernel/ugrd-2.2.0": "abi_x86_64 amd64"}

    @staticmethod
    def systemd_use(use):
        return {"sys-apps/systemd-261.2": f"abi_x86_64 amd64 {use} kmod pam"}

    def source_ok(self, systemd, vdb={}):
        """The Portage section's SOURCE_OK, its own lines run as on a guest booted with SYSTEMD or
        with OpenRC, whatever this machine has at /run/systemd/system.  VDB: the guest's
        /var/db/pkg, {CATEGORY/PF: its USE}."""
        m = re.search(r'^    SOURCE_OK=".*?(?=^    o=")', self.sections()["Linux.portage"], re.M | re.S)
        self.assertIsNotNone(m)
        self.assertEqual(m[0].count("/run/systemd/system"), 1)
        with tempfile.TemporaryDirectory() as d:
            if systemd:
                os.makedirs(f"{d}/run/systemd/system")
            for pf, use in vdb.items():
                os.makedirs(f"{d}/pkg/{pf}")
                Path(d, "pkg", pf, "USE").write_text(use + "\n")
            script = ("set -eu\n" + m[0].replace("/run/systemd/", f"{d}/run/systemd/").replace("/var/db/pkg/", f"{d}/pkg/")
                      + 'echo "$SOURCE_OK"\n')
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout.split()

    def bootstrap_source_ok(self, init, layout):
        """bootstrap/gentoo.sh's $allowed for a guest, its own lines from SOURCE_OK to where the
        disk is made run under common.sh's set -eEuo pipefail."""
        m = re.search(r'^SOURCE_OK=".*?(?=^mkfs_root )', (TESTVM / "bootstrap" / "gentoo.sh").read_text(), re.M | re.S)
        self.assertIsNotNone(m)
        script = f"set -eEuo pipefail\nLAYOUT={layout}\n" + m[0].replace("@GENTOO_INIT@", init) + 'echo "$allowed"\n'
        r = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return r.stdout.split()

    def test_portage_allowlist_names_what_it_should(self):
        """The plan's "[ebuild" lines, as CATEGORY/NAME, run through the section's own sed and grep."""
        sec = self.sections()["Linux.portage"]
        m = re.search(r"bad=\$\(printf '%s\\n' \"\$plan\" \| (.*?)\)\n", sec, re.S)
        self.assertIsNotNone(m)
        plan = textwrap.dedent("""\
            [ebuild     U  ] sys-boot/grub-2.16-r2::gentoo [2.16-r1::gentoo] USE="nls" 0 KiB
            [binary     U  ] sys-apps/openrc-0.63.4-1::gentoo [0.63.3::gentoo] 1,024 KiB
            [ebuild  NS    ] sys-kernel/gentoo-kernel-bin-6.18.64:6.18.64::gentoo [6.18.63:6.18.63::gentoo] 0 KiB
            [ebuild   R    ] net-dns/avahi-0.9_rc3::gentoo  USE="-gtk" 0 KiB
            [ebuild     U  ] dev-libs/font-adobe-100dpi-1.0.4-r1::gentoo [1.0.3::gentoo] 0 KiB
            [ebuild     U  ] dev-lang/rust-1.91.0_p1::gentoo 0 KiB
            [ebuild  N     ] virtual/dist-kernel-6.18.64::gentoo 0 KiB
            [ebuild     U  ] sys-apps/dbus-1.16.6::gentoo [1.16.2::gentoo] 0 KiB
            [ebuild     U  ] sys-apps/dbus-broker-37::gentoo [36::gentoo] 0 KiB
            """)
        name = re.search(r"^    (cpv_name\(\) .*)$", self.sections()["Linux.portage"], re.M)[1]
        for systemd, dbus in ((True, []), (False, ["sys-apps/dbus"])):
            ok = " ".join(self.source_ok(systemd))
            script = f'{name}\nSOURCE_OK="{ok}"\nplan=$(cat)\nprintf \'%s\\n\' "$plan" | {m[1]}\n'
            r = subprocess.run(["sh", "-c", script], input=plan, capture_output=True, text=True)
            self.assertEqual(r.stdout.split(), ["dev-libs/font-adobe-100dpi", "dev-lang/rust"] + dbus + ["sys-apps/dbus-broker"], r.stderr)

    NOW = 1795412065       # 2026-11-23 05:34 UTC, the stand-in date's

    def run_portage_plan(self, first, err, second="", index=None, systemd=False, vdb={}, err2=None, third=None):
        """The Portage section's plan loop over a stand-in emerge, whose plan is FIRST with ERR on
        stderr, and SECOND once it is given an --exclude: (exit status, its output, each emerge's
        arguments, $hold).  With ERR2 the plan with --exclude fails, ERR2 on its stderr; THIRD is
        the plan once HOLD_MASK is there (None: that fails too), and each call then ends in "mask:"
        and the file's lines.  INDEX is Portage's copy of the binhost's index (None: no such file).
        SYSTEMD: the guest runs it (gentoo-systemd), else OpenRC (gentoo); VDB: source_ok's.  /run
        is a scratch folder, which the loop must leave empty."""
        sec = self.sections()["Linux.portage"]
        m = re.search(r'^    cpv_name\(\).*?^    HOLD_DAYS=\d+\n.*?^    done\n    rm -f /run/bko-plan\.err\n', sec, re.M | re.S)
        self.assertIsNotNone(m)
        ok = " ".join(self.source_ok(systemd, vdb))
        with tempfile.TemporaryDirectory() as d:
            Path(d, "first").write_text(textwrap.dedent(first))
            Path(d, "second").write_text(textwrap.dedent(second))
            Path(d, "err").write_text(textwrap.dedent(err))
            Path(d, "err2").write_text(textwrap.dedent(err2 or ""))
            Path(d, "third").write_text(textwrap.dedent(third or ""))
            os.mkdir(f"{d}/run")
            if index is not None:
                os.makedirs(f"{d}/binhost/distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64")
                Path(d, "binhost/distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64/Packages").write_text(index)
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                date() {{ echo {self.NOW}; }}
                emerge() {{
                    if [ -e {d}/mask/bko-hold ]; then
                        echo "$* mask:" $(cat {d}/mask/bko-hold) >>{d}/calls
                        cat {d}/third; {"false" if third is None else "true"}; return
                    fi
                    echo "$*" >>{d}/calls
                    case " $* " in *" --exclude="*) cat {d}/second; cat {d}/err2 >&2; {"true" if err2 is None else "false"} ;; *) cat {d}/first; cat {d}/err >&2 ;; esac
                }}
                SOURCE_OK="{ok}"
                o="--color=n --nospinner"
                """) + (textwrap.dedent(m[0]).replace("/run/", f"{d}/run/").replace("/var/cache/edb/binhost", f"{d}/binhost")
                        .replace("/etc/portage/package.mask/", f"{d}/mask/")
                        + 'echo "hold=$hold"\n')
            self.assertIn(f"{d}/binhost -name Packages", script)
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertEqual(os.listdir(f"{d}/run"), [], "the plan loop leaves its file behind")
            if r.returncode:
                self.assertFalse(Path(d, "mask/bko-hold").exists(), "a stopped update leaves its mask behind")
            calls = Path(d, "calls").read_text().splitlines()
        hold = [l[5:].split() for l in r.stdout.splitlines() if l.startswith("hold=")]
        return r.returncode, r.stdout, calls, hold[0] if hold else None

    IGNORED = """\

        !!! The following binary packages have been ignored due to non matching USE:

            =sys-boot/grub-2.16-r1 grub_platforms_pc sdl truetype
            =dev-python/charset-normalizer-3.5.2 native-extensions
            =dev-python/pygments-2.21.0 python_targets_python3_13
            =dev-libs/glib-networking-2.80.1 gnome
            =dev-libs/glib-2.88.4 dbus sysprof
            =dev-libs/glib-2.88.4 dbus

        NOTE: The --binpkg-respect-use=n option will prevent emerge
              from ignoring these binary packages if possible.
        """

    @staticmethod
    def binhost_index(*builds):
        """The binhost's Packages as Portage keeps it: its header, then a stanza a build,
        (CPV, BUILD_ID, BUILD_TIME, USE), with the fields around them that the real one has."""
        out = ["ACCEPT_KEYWORDS: amd64\nARCH: amd64\nPACKAGES: 18275\nTIMESTAMP: 1795401407\nTTL: 3600\nVERSION: 0\n"]
        for cpv, bid, when, use in builds:
            out.append(f"BDEPEND: >=dev-build/meson-1.4.0\nBUILD_ID: {bid}\nBUILD_TIME: {when}\nCPV: {cpv}\nEAPI: 8\n"
                       f"PATH: {cpv.split('/')[0]}/x/x-{bid}.gpkg.tar\nSIZE: 4085760\nUSE: {use}\nMTIME: {when + 7000}\nREPO: gentoo\n")
        return "\n".join(out)

    GLIB = ("[ebuild     U  ] dev-libs/glib-2.88.4 [2.88.2]\n", "[binary    gU  ] sys-apps/openrc-0.64.1-r1-1 [0.63.3]\n")

    def test_portage_holds_back_what_the_binhost_lags_on(self):
        """An upgrade outside the allowlist with no build on the binhost (emerge -p's stderr doesn't
        name it as ignored for its USE flags) is held back: the plan is made again with --exclude
        for it, which also drops what only its source build needed (t2v-20261122T2116-b591's gentoo:
        glib 2.88.4, minutes after the binhost's first build of it, and pygments for its docutils)."""
        first = """\
            [binary  N g   ] dev-python/docutils-0.23-4  PYTHON_TARGETS="python3_14 -python3_13"
            [ebuild  N     ] dev-python/pygments-2.21.0  USE="-test" PYTHON_TARGETS="python3_14 -python3_13"
            [ebuild     U  ] dev-python/charset-normalizer-3.5.2 [3.5.1]
            [ebuild     U  ] sys-boot/grub-2.16-r1 [2.14-r5]
            [ebuild     U  ] sys-libs/zlib-1.4 [1.3.2-r1]
            [binary    gU  ] sys-apps/openrc-0.64.1-r1-1 [0.63.3]
            """
        second = """\
            [ebuild     U  ] dev-python/charset-normalizer-3.5.2 [3.5.1]
            [ebuild     U  ] sys-boot/grub-2.16-r1 [2.14-r5]
            [binary    gU  ] sys-apps/openrc-0.64.1-r1-1 [0.63.3]
            """
        held = "in-guest: held back, no build for this guest on the binhost yet: "
        rc, out, calls, hold = self.run_portage_plan(first, self.IGNORED, second)
        self.assertEqual(rc, 0, out)
        self.assertEqual(hold, ["--exclude=sys-libs/zlib"])
        self.assertEqual(calls, ["-puDN --color=n --nospinner @world",
                                 "-puDN --color=n --nospinner --exclude=sys-libs/zlib @world"])
        self.assertIn(held + "sys-libs/zlib-1.4\n", out)
        self.assertNotIn("outside the allowlist", out)
        # nothing outside the allowlist: one plan, nothing held
        rc, out, calls, hold = self.run_portage_plan(second, self.IGNORED)
        self.assertEqual((rc, hold, len(calls)), (0, [], 1), out)
        self.assertNotIn("held back", out)
        # several, with a slot and a repository on the line, as emerge -pv prints them
        first = """\
            [ebuild     U  ] app-crypt/gpgme-2.3.1:1/45::gentoo [2.2.0:1/45::gentoo] 0 KiB
            [ebuild     UD ] dev-python/platformdirs-4.13.5::gentoo [4.14.0::gentoo] 0 KiB
            """
        rc, out, calls, hold = self.run_portage_plan(first, "", "")
        self.assertEqual((rc, hold), (0, ["--exclude=app-crypt/gpgme", "--exclude=dev-python/platformdirs"]), out)
        self.assertIn(held + "app-crypt/gpgme-2.3.1 dev-python/platformdirs-4.13.5\n", out)

    DBUS = "[ebuild     U  ] sys-apps/dbus-1.16.6 [1.16.2]\n[binary    gU  ] sys-apps/openrc-0.64.1-r1-1 [0.63.3]\n"

    def dbus_built(self, age):
        """The binhost's index with one build of dbus 1.16.6, USE="X systemd", AGE s old."""
        return self.binhost_index(("sys-apps/dbus-1.16.6", 1, self.NOW - age, "X abi_x86_64 amd64 elogind systemd"))

    def test_portage_builds_dbus_from_source_under_systemd(self):
        """gentoo-systemd's dbus (USE="systemd -X"), whose builds on the binhost all have other USE
        flags: built from source, not held back however new they are, and no stop once they are
        old (t2v-20261214T0530-a4ad, t2v-20261225T0654-dcbb)."""
        ignored = "    =sys-apps/dbus-1.16.6 X systemd\n"
        for err, index in (("", None), (ignored, self.dbus_built(3600)), (ignored, self.dbus_built(17 * 86400))):
            rc, out, calls, hold = self.run_portage_plan(self.DBUS, err, index=index, systemd=True)
            self.assertEqual((rc, hold, len(calls)), (0, [], 1), out)
            self.assertNotIn("in-guest:", out)

    def test_portage_holds_a_new_dbus_back_under_openrc(self):
        """gentoo's dbus has a matching build on the binhost once it is made, so a new version waits
        for it: held back with no build yet, or while only builds with other USE flags are there
        and new; and a stop by name once those are old, never a source build."""
        ignored = "    =sys-apps/dbus-1.16.6 X systemd\n"
        second = self.DBUS.split("\n", 1)[1]
        for err, index in (("", None), (ignored, self.dbus_built(3600))):
            rc, out, calls, hold = self.run_portage_plan(self.DBUS, err, second, index)
            self.assertEqual((rc, hold, len(calls)), (0, ["--exclude=sys-apps/dbus"], 2), out)
            self.assertIn("in-guest: held back, no build for this guest on the binhost yet: sys-apps/dbus-1.16.6\n", out)
        rc, out, calls, hold = self.run_portage_plan(self.DBUS, ignored, second, self.dbus_built(17 * 86400))
        self.assertEqual((rc, len(calls)), (1, 1), out)
        self.assertIn("in-guest: source builds outside the allowlist: sys-apps/dbus\n", out)

    def test_portage_holds_back_what_only_another_guest_builds(self):
        """The microcode, its tool, pyelftools and ugrd: built from source on the guests that need them so,
        held back on the others until the binhost has them."""
        for pkg, systemd, vdb in (("sys-apps/iucode_tool", False, self.UCODE), ("sys-firmware/intel-microcode", False, self.UCODE),
                                  ("dev-python/pyelftools", True, self.systemd_use("boot")), ("sys-kernel/ugrd", False, self.UGRD)):
            first = f"[ebuild     U  ] {pkg}-2 [1]\n"
            rc, out, calls, hold = self.run_portage_plan(first, "", systemd=systemd, vdb=vdb)
            self.assertEqual((rc, hold, len(calls)), (0, [], 1), out)
            for other in ({}, self.systemd_use("cryptsetup")):
                rc, out, calls, hold = self.run_portage_plan(first, "", systemd=systemd, vdb=other)
                self.assertEqual((rc, hold, len(calls)), (0, [f"--exclude={pkg}"], 2), out)

    def test_portage_holds_back_while_the_binhost_builds_the_other_use_flags(self):
        """Builds of the version, none with this guest's USE flags: held back while the newest is
        under HOLD_DAYS old in the binhost's index (t2v-20261123T0521-77a0's gentoo: glib 2.88.4 with
        USE=dbus only, 7 hours after its first build; 2.88.2's build for this guest was its
        round's fourth), and a stop by name once they are older, or with no index to say."""
        days = int(re.search(r"^    HOLD_DAYS=(\d+)$", self.sections()["Linux.portage"], re.M)[1])
        self.assertEqual(days, 3)
        use = "abi_x86_64 amd64 dbus elf elibc_glibc introspection kernel_linux mime xattr"
        old = [("dev-libs/glib-2.88.2", 10, 1794401151, use.replace("dbus ", "")), ("dev-libs/glib-networking-2.88.4", 1, self.NOW - 60, use),
               ("dev-libs/glib-2.88.40", 1, self.NOW - 60, use)]
        stop = "in-guest: source builds outside the allowlist: dev-libs/glib\n"
        for age, want in ((7 * 3600, True), (days * 86400 - 60, True), (days * 86400 + 60, False), (8 * 86400, False)):
            new = self.NOW - age
            index = self.binhost_index(*old, ("dev-libs/glib-2.88.4", 2, new - 4000, use + " selinux"),
                                       ("dev-libs/glib-2.88.4", 1, new - 6000, use), ("dev-libs/glib-2.88.4", 3, new, use + " sysprof"))
            rc, out, calls, hold = self.run_portage_plan(self.GLIB[0] + self.GLIB[1], self.IGNORED, self.GLIB[1], index)
            if want:
                self.assertEqual((rc, hold, len(calls)), (0, ["--exclude=dev-libs/glib"], 2), (age, out))
                self.assertIn("binhost yet: dev-libs/glib-2.88.4\n", out)
            else:
                self.assertEqual((rc, len(calls)), (1, 1), (age, out))
                self.assertIn(stop, out)
                self.assertNotIn("held back", out)
        # no index, an index without it, and one whose only young builds are another version's
        for index in (None, "", self.binhost_index(*old)):
            rc, out, calls, hold = self.run_portage_plan(self.GLIB[0], self.IGNORED, "", index)
            self.assertEqual((rc, len(calls)), (1, 1), (index, out))
            self.assertIn(stop, out)

    GLIBC_MASKED = """\

        !!! All ebuilds that could satisfy ">=sys-libs/glibc-2.44-r7" have been masked.
        !!! One of the following masked packages is required to complete your request:
        - sys-libs/glibc-9999::gentoo (masked by: missing keyword)
        - sys-libs/glibc-2.44-r9::gentoo (masked by: exclude option)
        - sys-libs/glibc-2.44-r8::gentoo (masked by: ~amd64 keyword)
        - sys-libs/glibc-2.44-r7::gentoo (masked by: exclude option)

        (dependency required by "sys-apps/portage-3.0.83-r3::gentoo" [binary])
        """

    def test_portage_masks_one_version_when_builds_need_a_newer_one(self):
        """The binhost has glibc 2.44-r7, which its other builds need, and not yet 2.44-r9: the plan
        with --exclude=sys-libs/glibc fails, and 2.44-r9 alone is masked instead; what the failure
        doesn't name stays excluded (t2v-20261231T1624-089d's gentoo)."""
        first = """\
            [ebuild     U  ] sys-libs/glibc-2.44-r9 [2.43-r4]
            [ebuild     U  ] sys-libs/zlib-1.4-r2 [1.3.2-r1]
            [binary    gU  ] sys-apps/portage-3.0.83-r3-1 [3.0.83-r1]
            """
        third = "[binary    gU  ] sys-libs/glibc-2.44-r7-3 [2.43-r4]\n[binary    gU  ] sys-apps/portage-3.0.83-r3-1 [3.0.83-r1]\n"
        rc, out, calls, hold = self.run_portage_plan(first, "", err2=self.GLIBC_MASKED, third=third)
        self.assertEqual((rc, hold), (0, ["--exclude=sys-libs/zlib"]), out)
        self.assertEqual(calls, ["-puDN --color=n --nospinner @world",
                                 "-puDN --color=n --nospinner --exclude=sys-libs/glibc --exclude=sys-libs/zlib @world",
                                 "-puDN --color=n --nospinner --exclude=sys-libs/zlib @world mask: =sys-libs/glibc-2.44-r9"])
        self.assertIn("in-guest: held back, that version alone, as other builds need a newer one than installed:"
                      " sys-libs/glibc-2.44-r9\n", out)
        self.assertNotIn("@world failed", out)
        # the version before has no build either: it stops the update, by name
        rc, out, calls, hold = self.run_portage_plan(first, "", err2=self.GLIBC_MASKED,
                                                     third="[ebuild     U  ] sys-libs/glibc-2.44-r7 [2.43-r4]\n")
        self.assertEqual((rc, len(calls)), (1, 3), out)
        self.assertIn("in-guest: source builds outside the allowlist: sys-libs/glibc\n", out)
        # the third plan fails too, or the second for another reason: the old failure
        for err2, n in ((self.GLIBC_MASKED, 3), ("!!! some other failure\n", 2)):
            rc, out, calls, hold = self.run_portage_plan(first, "", err2=err2)
            self.assertEqual((rc, len(calls)), (1, n), out)
            self.assertIn("in-guest: emerge -puDN @world failed\n", out)
        # and the mask goes once the update is done, or failed
        self.assertRegex(self.sections()["Linux.portage"],
                         r"emerge --depclean \$o \|\| \{ rm -f \$HOLD_MASK; exit 1; \}\n    rm -f \$HOLD_MASK\n")

    def test_eopkg_restarts_a_replaced_sshd(self):
        """Solus: an upgrade that replaces sshd re-executes PID 1 and restarts sshd, in that order;
        one that doesn't leaves both alone (t2v-20261231T1624-089d: openssh 10.6 to 10.7)."""
        sec = textwrap.dedent(self.sections()["Linux.eopkg"])
        for new, rc_ctl, want, rc in (("new", 0, ["daemon-reexec", "try-restart sshd.service"], 0), ("old", 0, [], 0),
                                      ("new", 1, ["daemon-reexec"], 1)):
            with self.subTest(new=new, rc_ctl=rc_ctl), tempfile.TemporaryDirectory() as d:
                Path(d, "sshd").write_text("old")
                Path(d, "calls").write_text("")
                script = textwrap.dedent(f"""\
                    say() {{ echo "in-guest: $*"; }}
                    eopkg() {{ if [ "$1" = up ]; then printf {new} >{d}/sshd; fi; }}
                    systemctl() {{ echo "$*" >>{d}/calls; return {rc_ctl}; }}
                    """) + sec.replace("/usr/sbin/sshd", f"{d}/sshd").replace("/run/systemd/system", d)
                r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
                self.assertEqual((r.returncode, Path(d, "calls").read_text().splitlines()), (rc, want), r.stdout + r.stderr)

    def test_portage_still_stops_on_what_no_wait_brings(self):
        """Not held back, and named as before: a new package, a rebuild, a new slot, and whatever
        the second plan still builds outside the allowlist."""
        stop = "in-guest: source builds outside the allowlist: "
        for line in ("[ebuild  N     ] dev-lang/rust-1.91.0  USE=\"-doc\"\n", "[ebuild   R    ] dev-lang/rust-1.91.0  USE=\"doc*\"\n",
                     "[ebuild  NS    ] dev-lang/rust-1.91.0 [1.90.0]\n"):
            rc, out, calls, hold = self.run_portage_plan(line, "")
            self.assertEqual((rc, len(calls)), (1, 1), out)
            self.assertIn(stop + "dev-lang/rust\n", out)
            self.assertNotIn("held back", out)
        # zlib is held back; glib-networking (old builds with USE=gnome: not glib's line, though it
        # starts with its name) stops the update at the second plan
        first = """\
            [ebuild     U  ] sys-libs/zlib-1.4 [1.3.2-r1]
            [ebuild     U  ] dev-libs/glib-networking-2.80.1 [2.80.0]
            """
        second = "[ebuild     U  ] dev-libs/glib-networking-2.80.1 [2.80.0]\n"
        index = self.binhost_index(("dev-libs/glib-networking-2.80.1", 1, self.NOW - 30 * 86400, "gnome"),
                                   ("dev-libs/glib-2.80.1", 1, self.NOW - 60, "dbus"))
        rc, out, calls, hold = self.run_portage_plan(first, self.IGNORED, second, index)
        self.assertEqual((rc, len(calls)), (1, 2), out)
        self.assertIn("yet: sys-libs/zlib-1.4\n", out)
        self.assertIn(stop + "dev-libs/glib-networking\n", out)
        # a plan that fails is the old failure, its stderr shown
        self.assertIn('say "emerge -puDN @world failed"; exit 1', self.sections()["Linux.portage"])

    def run_fetched(self, section, fails, error, rc=100):
        """SECTION's fetched() around a command that fails FAILS times printing ERROR and
        exiting RC, then succeeds: (exit status, how many times it ran, the output).  /run is a
        scratch folder and sleep does nothing (so is /tmp/bko-*, DragonFly having no /run)."""
        m = re.search(r"^( *)fetched\(\) \{\n.*?^\1\}\n", self.sections()[section], re.M | re.S)
        self.assertIsNotNone(m, section)
        with tempfile.TemporaryDirectory() as d:
            fn = textwrap.dedent(m[0]).replace("/run/", f"{d}/").replace("/tmp/bko-", f"{d}/bko-")
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                sleep() {{ :; }}
                cmd() {{
                    c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                    if [ "$c" -lt {fails} ]; then echo "$1"; return {rc}; fi
                    echo done
                }}
                """) + fn + 'fetched cmd "$1"; echo "rc=$?"\n'
            r = subprocess.run(["sh", "-c", script, "sh", error], capture_output=True, text=True)
            count = int(Path(d, "count").read_text())
            self.assertEqual(sorted(os.listdir(d)), ["count"], "fetched() leaves its files behind")
        return int(re.search(r"rc=(\d+)", r.stdout)[1]), count, r.stdout

    def test_apt_and_pacman_downloads_are_tried_again(self):
        """A download that failed (Launchpad's 503s; a pacman mirror's stall, 2026-11-17) is
        tried again, 10 more times at most; any other failure stops at once, its status kept."""
        for section, error in (("Linux.apt", "E: Failed to fetch https://x/y.deb  503  Service Unavailable"),
                               ("Linux.pacman", "error: failed to commit transaction (failed to retrieve some files)"),
                               ("Linux.pacman", "error: failed retrieving file 'x.pkg.tar.zst.sig' from m : Operation too slow")):
            with self.subTest(section=section, error=error):
                rc, n, out = self.run_fetched(section, 2, error)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: a download failed", out)
                rc, n, out = self.run_fetched(section, 99, error)
                self.assertEqual((rc, n), (100, 11), out)
                self.assertTrue(out.rstrip().splitlines()[-2].endswith(error.split()[-1]), out)
                rc, n, out = self.run_fetched(section, 99, "E: Sub-process /usr/bin/dpkg returned an error code (1)")
                self.assertEqual((rc, n), (100, 1), out)
        apt = self.sections()["Linux.apt"]
        self.assertIn("fetched $apt install --only-upgrade $batch $out", apt)
        self.assertNotRegex(apt, r"(?<!fetched )\$apt clean")
        self.assertIn("fetched $apt dist-upgrade", apt)
        pac = self.sections()["Linux.pacman"]
        self.assertIn("fetched pacman -Sy --noconfirm || exit 1", pac)
        self.assertIn("fetched pacman -S --noconfirm --needed ${pkgcache:+--cachedir=$pkgcache} $up; } &&\n"
                      "            fetched pacman -Su --noconfirm ${pkgcache:+--cachedir=$pkgcache} || exit 1", pac)

    def test_xbps_downloads_are_tried_again(self):
        """xbps-install that failed at a download (void-zbm, t2v-20261119T0157-c8c7: Input/output
        error at 5 KB/s) is tried again, 10 more times at most, and its last failure's tail is a
        known flake; any other failure, and exit 17 (xbps is current), stop at once."""
        for error in ("ERROR: [trans] failed to download `gawk-5.4.2_1' package from `https://repo-default.voidlinux.org/current': "
                      "Input/output error",
                      "ERROR: [reposync] failed to fetch file `https://repo-default.voidlinux.org/current/x86_64-repodata': "
                      "Operation timed out"):
            with self.subTest(error=error[:30]):
                rc, n, out = self.run_fetched("Linux.xbps", 2, error)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: a download failed: xbps-install again", out)
                rc, n, out = self.run_fetched("Linux.xbps", 99, error)
                self.assertEqual((rc, n), (100, 11), out)
                flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
                sys.path.insert(0, str(T2))
                self.addCleanup(sys.path.remove, str(T2))
                from t2lib import guest_judge as J
                f = J.match_flake("void-zbm", out.rstrip().splitlines()[-3:], flakes)
                self.assertIsNotNone(f, out)
                self.assertIn("xbps", f["ref"])
        rc, n, out = self.run_fetched("Linux.xbps", 99, "ERROR: unresolvable shlib `libfoo.so.1'")
        self.assertEqual((rc, n), (100, 1), out)
        # 17 with a package download failure in the log stops at once, its status kept
        rc, n, out = self.run_fetched("Linux.xbps", 99, "ERROR: [trans] failed to download `x-1_1' package from `m': "
                                      "Input/output error", rc=17)
        self.assertEqual((rc, n), (17, 1), out)
        xbps = self.sections()["Linux.xbps"]
        self.assertIn("fetched xbps-install -Syu xbps || [ $? -eq 17 ] || exit 1", xbps)
        self.assertIn("fetched xbps-install -yu || exit 1", xbps)
        # 17 (current already) is no download failure, even with one in the log
        m = re.search(r"^( *)fetched\(\) \{\n.*?^\1\}\n", xbps, re.M | re.S)
        self.assertIn('[ "$r" -ne 17 ]', m[0])

    def test_xbps_repodata_sync_failure_is_no_success(self):
        """A repodata sync that failed while xbps-install exited 0 or 17 (void-zbm,
        t2v-20261119T0726-e436: x86_64-repodata cut off at 69 %, then "Package 'xbps' is up to
        date.", exit 0, and "in-guest: updated" on stale repodata) is tried again like a failed
        download, and still failing after the last try it is a failure (1), whose tail is a
        known flake; a sync that comes through on a later try is a success."""
        error = ("ERROR: [reposync] failed to fetch file `https://repo-default.voidlinux.org/current/x86_64-repodata': "
                 "Input/output error")
        for status in (0, 17):
            with self.subTest(status=status):
                rc, n, out = self.run_fetched("Linux.xbps", 2, error, rc=status)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: a download failed: xbps-install again", out)
                self.assertNotIn("stale repodata", out)
                rc, n, out = self.run_fetched("Linux.xbps", 99, error, rc=status)
                self.assertEqual((rc, n), (1, 11), out)
                self.assertIn("not run on stale repodata", out)
                self.assert_flake("void-zbm", out, "xbps")
        # The section's callers then stop: 1 is neither 0 nor 17.
        xbps = self.sections()["Linux.xbps"]
        m = re.search(r"^( *)fetched\(\) \{\n.*?^\1\}\n", xbps, re.M | re.S)
        with tempfile.TemporaryDirectory() as d:
            fn = textwrap.dedent(m[0]).replace("/run/", f"{d}/")
            script = textwrap.dedent("""\
                say() { :; }
                sleep() { :; }
                xbpsi() { echo "$ERR"; echo "Package 'xbps' is up to date."; return 0; }
                """) + fn + "fetched xbpsi -Syu xbps || [ $? -eq 17 ] || exit 1\necho updated\n"
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env={**os.environ, "ERR": error})
            self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
            self.assertNotIn("updated", r.stdout)

    def assert_flake(self, guest, out, word):
        """OUT's last lines (the last try's failure) are a known flake whose ref names WORD."""
        flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
        if str(T2) not in sys.path:
            sys.path.insert(0, str(T2))
            self.addCleanup(sys.path.remove, str(T2))
        from t2lib import guest_judge as J
        f = J.match_flake(guest, out.rstrip().splitlines()[-3:], flakes)
        self.assertIsNotNone(f, out)
        self.assertIn(word, f["ref"])

    def test_guix_downloads_are_tried_again(self):
        """guix pull or guix system reconfigure that failed at a download (guix15 and guix15-bios,
        t2v-20261119T0157-c8c7: libgit2's "SSL error: syscall failure" from codeberg.org at 50 %
        loss, every try) is tried again, 20 more times at most, and its last failure's tail is a
        known flake; any other failure stops at once."""
        for error in ("guix pull: error: Git error: SSL error: syscall failure: ",
                      "guix pull: error: Git error: unexpected http status code: 502",
                      "substitution of /gnu/store/0123abcd-linux-libre-6.17.12 failed"):
            with self.subTest(error=error[:40]):
                rc, n, out = self.run_fetched("Guix", 2, error)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: a download failed: cmd", out)
                rc, n, out = self.run_fetched("Guix", 99, error)
                self.assertEqual((rc, n), (100, 21), out)
                self.assert_flake("guix15", out, "guix pull")
        rc, n, out = self.run_fetched("Guix", 99, "guix system: error: failed to load '/etc/config.scm':")
        self.assertEqual((rc, n), (100, 1), out)
        guix = self.sections()["Guix"]
        self.assertIn("fetched guix pull || exit 1", guix)
        self.assertIn("fetched guix system reconfigure --allow-downgrades /etc/config.scm || exit 1", guix)
        self.assertIn("fetched guix system reconfigure --dry-run --allow-downgrades /etc/config.scm >/run/bko-plan.log", guix)
        # (the hold's roll-back is local: nothing to download, nothing to retry)
        self.assertNotRegex(guix, r"(?m)^\s*guix (pull|system reconfigure)\b(?! --roll-back)")

    GUIX_FIX = TESTS / "fixtures" / "guest"

    def run_guix(self, plan, plan_rc=0, esp=None, profiles=()):
        """The Guix section after its PATH, over a stand-in guix whose reconfigure --dry-run prints
        PLAN and exits PLAN_RC: (exit status, its output, each guix's arguments).  /run is a
        scratch folder, which the section must leave empty.  ESP: {path under EFI/: bytes}, the
        ESP's files before (/boot/efi/EFI a scratch folder), updated in place with those after.
        PROFILES: what ls lists in /var/guix/profiles before the update (a reconfigure adds the
        next system-N-link to it)."""
        sec = self.sections()["Guix"]
        m = re.search(r"^    fetched\(\) \{\n.*^    exit 0$", sec, re.M | re.S)
        self.assertIsNotNone(m)
        self.assertEqual(m[0].count("efi=/boot/efi/EFI\n"), 1)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "plan").write_text(plan)
            Path(d, "profiles").write_text("".join(f"{x}\n" for x in profiles))
            os.mkdir(f"{d}/run")
            for name, data in (esp or {}).items():
                Path(d, "EFI", name).parent.mkdir(parents=True, exist_ok=True)
                Path(d, "EFI", name).write_bytes(data)
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                step() {{ echo "in-guest: step: $*"; }}
                sleep() {{ :; }}
                ls() {{ [ "$1" = /var/guix/profiles ] && cat {d}/profiles; }}
                guix() {{
                    echo "$*" >>{d}/calls
                    case "$*" in
                    "system reconfigure --dry-run "*) cat {d}/plan; return {plan_rc} ;;
                    "system reconfigure "*)
                        n=$(sed -n 's/^system-\\([0-9]*\\)-link$/\\1/p' {d}/profiles | sort -n | tail -n 1)
                        echo "system-$((${{n:-0}} + 1))-link" >>{d}/profiles ;;
                    "pull --roll-back") echo "switched from generation 3 to 2" ;;
                    describe) echo "Generation 3 Nov 24 2026 10:00:00 (current)" ;;
                    esac
                }}
                """) + textwrap.dedent(m[0]).replace("/run/", f"{d}/run/").replace(
                    "efi=/boot/efi/EFI\n", f"efi={d}/EFI\n") + "\n"
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertEqual(os.listdir(f"{d}/run"), [], "the Guix section leaves its files behind")
            calls = Path(d, "calls").read_text().splitlines()
            if esp is not None:
                esp.clear()
                esp.update({str(f.relative_to(Path(d, "EFI"))): f.read_bytes()
                            for f in Path(d, "EFI").rglob("*") if f.is_file()})
        return r.returncode, r.stdout, calls

    UNBUILT = "dwarves-1.29 grub-pc-2.14 guix-1.5.0-7.5ceffb6 libcap-ng-0.9.6 linux-libre-7.3.5 qemu-minimal-10.2.1"

    def test_guix_package_builds_of_a_plan(self):
        """package_builds over the real lists (guix15-bios's reconfigures, t2v-20261121T1624-bd34
        and t2v-20261120T0601-2cfb on Chopin): the packages head would build, never the system's
        own derivations, sources, locales or a pull's guix-COMMIT, in a dry run's words or a real
        run's, its header glued to a progress line or not."""
        sec = self.sections()["Guix"]
        fn = re.search(r"^    package_builds\(\) \{\n.*?^    \}\n", sec, re.M | re.S)[0]
        unbuilt = (self.GUIX_FIX / "guix-reconfigure-unbuilt.out").read_text()
        built = (self.GUIX_FIX / "guix-reconfigure-substituted.out").read_text()
        pull = ("The following derivations would be built:\n"
                "   /gnu/store/f52x4lax7hk1bydxiwc2b0r8wib8vhip-guix-5cea8de04-modules.drv\n"
                "   /gnu/store/6f6p028i9wxkxf4xch2r55bx2qwscr87-guix-5cea8de04.drv\n"
                "   /gnu/store/apq6mnzjjgvcajlpm7gbpi07ppw6ikj9-guix-daemon.drv\n\n")
        glued = unbuilt.replace("100.0%\nThe following derivations will be built:",
                                "100.0%\r\x1b[KThe following derivations will be built:")
        self.assertNotEqual(glued, unbuilt)
        for text, want in ((unbuilt, self.UNBUILT), (unbuilt.replace("will be", "would be"), self.UNBUILT),
                           (glued, self.UNBUILT), (built, ""), (built.replace("will be", "would be"), ""),
                           (pull, ""), (pull + unbuilt, self.UNBUILT), ("", "")):
            r = subprocess.run(["sh", "-c", textwrap.dedent(fn) + "package_builds | sort -u | paste -sd ' ' -"],
                               input=text, capture_output=True, text=True)
            self.assertEqual(r.stdout.strip(), want, text[:200])
        # a list ends at its first other line: the download list's store items aren't builds
        r = subprocess.run(["sh", "-c", textwrap.dedent(fn) + "package_builds"], capture_output=True, text=True,
                           input="The following derivation would be built:\n   /gnu/store/aaaa-system.drv\n"
                                 "603.9 MB would be downloaded:\n   /gnu/store/bbbb-linux-libre-7.3.5.drv\n")
        self.assertEqual(r.stdout, "")

    def test_guix_holds_back_a_head_the_substitute_servers_havent_built(self):
        """Head with packages the substitute servers have no build of yet (guix-1.5.0-7.5ceffb6
        on 2026-11-21, a build that timed out after 3600 s of silence): the pull is rolled back,
        no reconfigure runs, one line names them, and the update exits 0, as one with nothing
        to take.  Its lines are known for the guix guests, and the hold line for them only."""
        plan = (self.GUIX_FIX / "guix-reconfigure-unbuilt.out").read_text().replace("will be", "would be")
        rc, out, calls = self.run_guix(plan)
        self.assertEqual(rc, 0, out)
        self.assertIn("pull --roll-back", calls)
        self.assertNotIn("system reconfigure --allow-downgrades /etc/config.scm", calls)
        self.assertEqual(calls[:3], ["pull", "describe", "system reconfigure --dry-run --allow-downgrades /etc/config.scm"])
        held = [x for x in out.splitlines() if x.startswith("in-guest: held back")]
        self.assertEqual(held, [f"in-guest: held back: the substitute servers have no build yet of head's {self.UNBUILT}: "
                                "kept the previous pull (guix pull --roll-back), no reconfigure"], out)
        self.assertTrue(out.rstrip().endswith("in-guest: updated"), out)
        # (guix describe's line is each guest's, in its baseline)
        mine = [x for x in out.splitlines() if not x.startswith("in-guest: Generation ")]
        self.assertEqual(self.unknown_lines("guix", mine), [], out)
        self.assertEqual(self.unknown_lines("apt", held), held)
        self.assertEqual(len(self.unknown_lines("guix", [held[0] + " (and more)"])), 1)
        # what the servers have built: the reconfigure, no roll-back
        rc, out, calls = self.run_guix((self.GUIX_FIX / "guix-reconfigure-substituted.out").read_text())
        self.assertEqual(rc, 0, out)
        self.assertIn("system reconfigure --allow-downgrades /etc/config.scm", calls)
        self.assertNotIn("pull --roll-back", calls)
        self.assertNotIn("held back", out)
        # a dry run that fails (no download to retry) stops the update, its output shown
        rc, out, calls = self.run_guix("guix system: error: failed to load '/etc/config.scm':\n", plan_rc=1)
        self.assertEqual(rc, 1, out)
        self.assertIn("failed to load", out)
        self.assertEqual(calls, ["pull", "describe", "system reconfigure --dry-run --allow-downgrades /etc/config.scm"])

    def test_guix_grub_cfg_is_the_reconfigures(self):
        """guix system delete-generations reinstalls grub.cfg from Guix's default
        bootloader-configuration (reinstall-bootloader: gfxterm, timeout 5, no serial), not
        config.scm's (terminal-outputs console serial, timeout 2): guix15-lvm and guix15-zfs,
        updated three times, showed no GRUB menu on the serial console (HoltTest2
        t2h-20261204T0706-2db0, "GRUB's menu never showed 'GNU system, old configurations'").  So
        the old generations go before the reconfigure, whose grub.cfg is the last one written,
        and the current one and the new one are left; a hold deletes no system generation."""
        subst = (self.GUIX_FIX / "guix-reconfigure-substituted.out").read_text()
        held = (self.GUIX_FIX / "guix-reconfigure-unbuilt.out").read_text().replace("will be", "would be")
        gens = ("per-user", "system", "system-3-link", "system-4-link")
        rc, out, calls = self.run_guix(subst, profiles=gens)
        self.assertEqual(rc, 0, out)
        sys = [c for c in calls if c.startswith("system ") and "--dry-run" not in c]
        self.assertEqual(sys, ["system delete-generations 3",
                               "system reconfigure --allow-downgrades /etc/config.scm"], calls)
        # a first update (the install's generation alone): nothing to delete
        rc, out, calls = self.run_guix(subst, profiles=("per-user", "system", "system-1-link"))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("delete-generations", " ".join(c for c in calls if c.startswith("system ")), calls)
        # more than two (an image updated before this): all but the current one
        rc, out, calls = self.run_guix(subst, profiles=("system", "system-2-link", "system-10-link", "system-9-link"))
        self.assertEqual(rc, 0, out)
        self.assertIn("system delete-generations 2,9", calls)
        self.assertLess(calls.index("system delete-generations 2,9"),
                        calls.index("system reconfigure --allow-downgrades /etc/config.scm"))
        # held back: no reconfigure, so no system generation deleted (grub.cfg left as it is)
        rc, out, calls = self.run_guix(held, profiles=gens)
        self.assertEqual(rc, 0, out)
        self.assertFalse([c for c in calls if c.startswith("system delete-generations")], calls)
        # a reconfigure that fails stops the update; the guest's disk is the run's overlay
        self.assertIn("fetched guix system reconfigure --allow-downgrades /etc/config.scm || exit 1",
                      self.sections()["Guix"])

    def test_guix_fallback_grub_follows_the_installed_one(self):
        """guix/install.sh's copy of GRUB at EFI/BOOT/BOOTX64.EFI, which no reconfigure rewrites
        (guix15-lvm and guix15-zfs, 2026-12-04: GRUB 2.12's core under 2.14's modules, grub
        rescue at every fresh boot): an update leaves it EFI/Guix/grubx64.efi's bytes, a step
        when it changed it, whether head was taken or held back; nothing without both files."""
        subst = (self.GUIX_FIX / "guix-reconfigure-substituted.out").read_text()
        held = (self.GUIX_FIX / "guix-reconfigure-unbuilt.out").read_text().replace("will be", "would be")
        step = "in-guest: step: EFI/BOOT/BOOTX64.EFI is EFI/Guix/grubx64.efi again"
        for plan in (subst, held):
            esp = {"Guix/grubx64.efi": b"grub 2.14", "BOOT/BOOTX64.EFI": b"grub 2.12"}
            rc, out, _ = self.run_guix(plan, esp=esp)
            self.assertEqual(rc, 0, out)
            self.assertEqual(esp, {"Guix/grubx64.efi": b"grub 2.14", "BOOT/BOOTX64.EFI": b"grub 2.14"})
            self.assertEqual([x for x in out.splitlines() if x.startswith("in-guest: step:")], [step], out)
            self.assertTrue(out.rstrip().endswith("in-guest: updated"), out)
            self.assertEqual(self.unknown_lines("guix", [step]), [])
            # the same bytes already: no step, so no merge on its account
            rc, out, _ = self.run_guix(plan, esp=esp)
            self.assertEqual(rc, 0, out)
            self.assertNotIn("step:", out)
        # guix15-bios (no ESP), or an ESP without the copy: nothing made
        for esp in ({}, {"Guix/grubx64.efi": b"grub 2.14"}):
            before = dict(esp)
            rc, out, _ = self.run_guix(subst, esp=esp)
            self.assertEqual((rc, esp), (0, before), out)
            self.assertNotIn("step:", out)

    def test_dragonfly_pkg_fetches_the_catalogue_whole_and_is_tried_again(self):
        """pkg's update kept the image's old catalogue when its data.pkg was cut off (dragonfly6,
        t2v-20261119T0157-c8c7: "Avalon repository is up to date", then the mirror had none of
        git-lite 2.49.0's packages): the catalogue is fetched whole (pkg update -f) before the
        upgrade, and a pkg that failed at a download runs again, 10 more times at most, after
        another whole fetch (not before an update's own retry); its last tail is a known flake.
        pkg 2.8's package fetch cut off says only "An error occurred while fetching package"
        (dragonfly6, t2v-20261119T0726-e436: python312 for git-lite)."""
        for error in ("pkg: cached package libidn2-2.3.8: missing or size mismatch, cannot continue",
                      "Unable to update repository Avalon",
                      "pkg: An error occurred while fetching package",
                      "pkg: https://mirror-master.dragonflybsd.org/dports/x/LATEST/data.pkg: Operation timed out"):
            with self.subTest(error=error[:40]):
                rc, n, out = self.run_fetched("DragonFly", 2, error)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: a download failed", out)
                rc, n, out = self.run_fetched("DragonFly", 99, error)
                self.assertEqual((rc, n), (100, 11), out)
                if "timed out" not in error:
                    self.assert_flake("dragonfly6", out, "DragonFly")
        rc, n, out = self.run_fetched("DragonFly", 99, "pkg: No packages available to install matching 'gitt'")
        self.assertEqual((rc, n), (100, 1), out)
        sec = self.sections()["DragonFly"]
        self.assertRegex(sec, r"fetched pkg update -f \|\| exit 1\n\s*fetched pkg upgrade -y \|\| exit 1")
        self.assertIn("fetched pkg install -y git-lite", sec)
        # A retry fetches the catalogue whole first, unless it retries that fetch itself.
        m = re.search(r"^( *)fetched\(\) \{\n.*?^\1\}\n", sec, re.M | re.S)
        with tempfile.TemporaryDirectory() as d:
            fn = textwrap.dedent(m[0]).replace("/tmp/bko-", f"{d}/bko-")
            for args, want in (("pkg install -y git-lite", ["pkg install -y git-lite", "pkg update -f", "pkg install -y git-lite"]),
                               ("pkg update -f", ["pkg update -f", "pkg update -f"])):
                with self.subTest(args=args):
                    Path(d, "calls").write_text("")
                    script = textwrap.dedent(f"""\
                        say() {{ :; }}
                        sleep() {{ :; }}
                        pkg() {{
                            echo "pkg $*" >>{d}/calls
                            [ "$(grep -c . {d}/calls)" -gt 1 ] || {{ echo "Unable to update repository Avalon"; return 3; }}
                        }}
                        """) + fn + f"fetched {args}\n"
                    r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
                    self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                    self.assertEqual(Path(d, "calls").read_text().splitlines(), want)
        # git ls-remote runs again while it fails, and its commit is what the section compares
        self.assertIn("head=$(lsremote refs/heads/$branch) || exit 1", sec)
        self.assertNotRegex(sec, r"(head|built)=\$\(git ls-remote")

    def test_apt_lock_held_by_the_guests_own_apt_is_waited_out(self):
        """apt-get clean (and any apt-get) stopped by the lists' or the archives' lock that an apt
        of the guest's own holds, which DPkg::Lock::Timeout doesn't wait for (pop24, GuestTest2
        t2v-20261118T1426-76be attempt 1): tried again, 10 more times at most.  dpkg's own lock
        has waited 900 s already: no more."""
        for error in ("E: Could not get lock /var/lib/apt/lists/lock. It is held by process 2213 (apt-get)",
                      "E: Could not get lock /var/cache/apt/archives/lock. It is held by process 7 (apt-get)"):
            with self.subTest(error=error):
                rc, n, out = self.run_fetched("Linux.apt", 2, error)
                self.assertEqual((rc, n), (0, 3), out)
                self.assertIn("in-guest: another apt holds apt's lock: apt-get again in 30 s (2 of 10)", out)
                rc, n, out = self.run_fetched("Linux.apt", 99, error)
                self.assertEqual((rc, n), (100, 11), out)
        rc, n, out = self.run_fetched("Linux.apt", 99, "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 9 (apt-get)")
        self.assertEqual((rc, n), (100, 1), out)

    # neon24's apt-get update against archive.neon.kde.org's 502s (a FREEZE run, 2026-11-20)
    UPDATE_OUT = ("Hit:1 http://archive.ubuntu.com/ubuntu noble InRelease\n"
                  "Err:5 https://archive.neon.kde.org/user noble InRelease\n  502  Bad Gateway [IP: 1.2.3.4 443]\n"
                  "Reading package lists...\n")
    UPDATE_ERR = ("E: Failed to fetch https://archive.neon.kde.org/user/dists/noble/InRelease  502  Bad Gateway [IP: 1.2.3.4 443]\n"
                  "E: The repository 'https://archive.neon.kde.org/user noble InRelease' no longer has a Release file.\n")

    def run_apt_update(self, fails, out=UPDATE_OUT, err=UPDATE_ERR):
        """Linux.apt's apt-get update loop around an apt-get that fails FAILS times printing OUT
        and ERR, then succeeds: (exit status, how many times it ran, stdout, stderr).  /run is a
        scratch folder and sleep does nothing."""
        m = re.search(r"^( *)tries=0\n\1until \$apt -o APT::Update::Error-Mode=any update .*?\n\1done\n.*?\n\1rm -f \S+ \S+\n",
                      self.sections()["Linux.apt"], re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "out").write_text(out)
            Path(d, "err").write_text(err)
            loop = textwrap.dedent(m[0]).replace("/run/", f"{d}/")
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                sleep() {{ :; }}
                aptget() {{
                    c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                    if [ "$c" -lt {fails} ]; then cat {d}/out; cat {d}/err >&2; return 100; fi
                    echo "Hit:1 http://archive.ubuntu.com/ubuntu noble InRelease"
                    echo "Get:5 https://archive.neon.kde.org/user noble InRelease [12.1 kB]"
                    echo "W: a warning of the try that worked" >&2
                }}
                apt=aptget
                (
                """) + loop + "); echo \"rc=$?\"\n"
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            count = int(Path(d, "count").read_text())
            self.assertEqual(sorted(os.listdir(d)), ["count", "err", "out"], "the loop leaves its files behind")
        return int(re.search(r"rc=(\d+)", r.stdout)[1]), count, r.stdout, r.stderr

    def test_apt_update_prints_only_the_try_that_worked(self):
        """apt-get update's failed tries are one line each, the first E: line in it (or the first
        Err: line and its reason); the try that worked is printed as apt-get wrote it, stdout and
        stderr (neon24: three 502s from archive.neon.kde.org left six lines GuestTest2's sweep
        judged new, though the update passed on try 4)."""
        rc, n, out, err = self.run_apt_update(3)
        self.assertEqual((rc, n), (0, 4), out + err)
        why = "E: Failed to fetch https://archive.neon.kde.org/user/dists/noble/InRelease  502  Bad Gateway [IP: 1.2.3.4 443]"
        self.assertEqual(out.splitlines(), [f"in-guest: apt-get update failed (try {i} of 60): {why}" for i in (1, 2, 3)] + [
            "Hit:1 http://archive.ubuntu.com/ubuntu noble InRelease",
            "Get:5 https://archive.neon.kde.org/user noble InRelease [12.1 kB]", "rc=0"])
        self.assertEqual(err, "W: a warning of the try that worked\n")
        # no E: line: the Err: line and the reason under it
        rc, n, out, err = self.run_apt_update(1, err="")
        self.assertEqual((rc, n), (0, 2), out + err)
        self.assertEqual(out.splitlines()[0], "in-guest: apt-get update failed (try 1 of 60): "
                         "Err:5 https://archive.neon.kde.org/user noble InRelease 502 Bad Gateway [IP: 1.2.3.4 443]")
        rc, n, out, err = self.run_apt_update(1, out="", err="")
        self.assertEqual(out.splitlines()[0], "in-guest: apt-get update failed (try 1 of 60): no E: or Err: line")
        rc, n, out, err = self.run_apt_update(0)
        self.assertEqual((rc, n, err), (0, 1, "W: a warning of the try that worked\n"))
        self.assertNotIn("in-guest:", out)

    def test_apt_update_that_keeps_failing_ends_with_its_last_try(self):
        """60 failed tries: exit status 1, 59 summary lines, then the last try's output whole, so
        the failure tail (vm-update: stdout then stderr, the last 8 lines) is what apt-get said and
        flakes.json's E: Failed to fetch rule still reads it."""
        rc, n, out, err = self.run_apt_update(99)
        self.assertEqual((rc, n), (1, 60), out + err)
        lines = out.splitlines()
        self.assertEqual(sum(x.startswith("in-guest: apt-get update failed (try ") for x in lines), 59)
        self.assertTrue(lines[58].startswith("in-guest: apt-get update failed (try 59 of 60): E: Failed to fetch "))
        self.assertEqual("\n".join(lines[59:]) + "\n", self.UPDATE_OUT + "rc=1\n")
        self.assertEqual(err, self.UPDATE_ERR)
        flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
        tail = (out.replace("rc=1\n", "") + err).strip().splitlines()[-8:]
        self.assertTrue(any(re.search(f["pattern"], "\n".join(tail), re.M) for f in flakes
                            if f["pattern"].startswith("\\bE: Failed to fetch")), tail)

    def unknown_lines(self, pm, lines):
        """Those of LINES that known-lines.json leaves for PM's guests (normalized as the sweep does)."""
        if str(T2) not in sys.path:
            sys.path.insert(0, str(T2))
            self.addCleanup(sys.path.remove, str(T2))
        from t2lib import guest_judge as J
        pats = J.known_filter(json.loads((T2 / "guest" / "known-lines.json").read_text()), pm)
        return [x for x in lines if not any(p.search(J.normalize(x)) for p in pats)]

    def stub_bin(self, name, body):
        """A folder with NAME, a sh script BODY, in it: for the front of PATH."""
        b = Path(tempfile.mkdtemp(prefix="t2-stub-"))
        self.addCleanup(shutil.rmtree, b, True)
        (b / name).write_text("#!/bin/sh\n" + body)
        (b / name).chmod(0o755)
        return str(b)

    def run_fetched_as(self, section, argv, fails, error, rc=100):
        """SECTION's fetched() running ARGV, whose command (a stub) fails FAILS times, printing a
        progress line, ERROR and a line on stderr, exiting RC, then works; the stub runs with any
        other arguments (pkg update -f before a DragonFly retry) as a no-op.  (exit status, how
        many times ARGV ran, stdout, stderr)"""
        m = re.search(r"^( *)fetched\(\) \{\n.*?^\1\}\n", self.sections()[section], re.M | re.S)
        self.assertIsNotNone(m, section)
        name, args = argv.split(" ", 1)
        with tempfile.TemporaryDirectory() as d:
            b = self.stub_bin(name, textwrap.dedent(f"""\
                [ "$*" = "{args}" ] || exit 0
                c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                if [ "$c" -lt {fails} ]; then echo "progress of try $((c + 1))"; printf '%s\\n' "$ERR"; echo "W: its stderr" >&2; exit {rc}; fi
                echo "the try that worked"
                """))
            fn = textwrap.dedent(m[0]).replace("/run/", f"{d}/").replace("/tmp/bko-", f"{d}/bko-")
            script = 'say() { echo "in-guest: $*"; }\nsleep() { :; }\n' + fn + f'fetched {argv}; echo "rc=$?"\n'
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True,
                               env={**os.environ, "ERR": error, "PATH": f"{b}:{os.environ['PATH']}"})
            count = int(Path(d, "count").read_text())
            self.assertEqual(sorted(os.listdir(d)), ["count"], "fetched() leaves its files behind")
        return int(re.search(r"rc=(\d+)", r.stdout)[1]), count, r.stdout, r.stderr

    # (section, the guests' pm, what the section runs, a try's error, how many tries more at most)
    FETCHED = (
        ("Linux.apt", "apt", "apt-get -y install --only-upgrade bash",
         "E: Failed to fetch https://ppa.launchpadcontent.net/x/y/ubuntu/pool/main/y.deb  503  Service Unavailable [IP: 1.2.3.4 443]", 10),
        ("Linux.apt", "apt", "apt-get -y clean", "E: Could not get lock /var/lib/apt/lists/lock. It is held by process 2213 (apt-get)", 10),
        ("Linux.pacman", "pacman", "pacman -Su --noconfirm",
         "error: failed retrieving file 'breeze-6.8.3-1-x86_64.pkg.tar.zst' from geo.mirror.pkgbuild.com : "
         "Operation too slow. Less than 1 bytes/sec transferred the last 10 seconds", 10),
        ("Linux.ostree", "rpm-ostree", "rpm-ostree upgrade",
         "error: Importing: Unencapsulating base: Reading large regfile: unexpected end of file", 10),
        ("Linux.xbps", "xbps", "xbps-install -yu",
         "ERROR: [trans] failed to download `gawk-5.4.2_1' package from `https://repo-default.voidlinux.org/current': Input/output error", 10),
        ("Linux.xbps", "xbps", "xbps-install -Syu xbps",
         "ERROR: [reposync] failed to fetch file `https://repo-default.voidlinux.org/current/x86_64-repodata': Operation timed out", 10),
        ("Guix", "guix", "guix pull", "guix pull: error: Git error: SSL error: syscall failure: ", 20),
        ("Guix", "guix", "guix system reconfigure --allow-downgrades /etc/config.scm",
         "substitution of /gnu/store/0123abcd-linux-libre-6.17.12 failed", 20),
        ("DragonFly", "dragonfly", "pkg upgrade -y", "pkg: An error occurred while fetching package", 10),
        ("DragonFly", "dragonfly", "pkg update -f", "Unable to update repository Avalon", 10),
    )

    def test_fetched_tries_tried_again_are_one_line_each(self):
        """Every fetched() (apt, pacman, rpm-ostree, xbps, Guix, DragonFly's pkg), as apt-get
        update's loop (neon24, 2026-11-20): a try tried again is one line, the retry line with the
        error that made it one, which known-lines.json accepts for that section's guests; its own
        lines never reach the log.  The try that worked is printed alone; the last of a failure that
        persists is printed whole, ending the log."""
        for section, pm, argv, error, most in self.FETCHED:
            with self.subTest(section=section, argv=argv):
                rc, n, out, err = self.run_fetched_as(section, argv, 2, error)
                self.assertEqual((rc, n, err), (0, 3, ""), out)
                lines = out.splitlines()
                self.assertEqual(lines[2:], ["the try that worked", "rc=0"], out)
                for i, x in enumerate(lines[:2], 1):
                    self.assertRegex(x, rf"^in-guest: .* again in \d+ s \({i} of {most}\): {re.escape(error)}$")
                self.assertEqual(self.unknown_lines(pm, lines[:2]), [], lines[:2])
                rc, n, out, err = self.run_fetched_as(section, argv, 99, error)
                self.assertEqual((rc, n, err), (100, most + 1, ""), out)
                lines = out.splitlines()
                self.assertEqual(lines[most:most + 3], [f"progress of try {most + 1}", error, "W: its stderr"], out)
                # (xbps then says why a 0 or 17 is no success: here 100 stays)
                self.assertEqual(lines[most + 3:], (["in-guest: xbps-install's repodata sync failed (1 [reposync] errors): "
                                                     "not run on stale repodata"] if "[reposync]" in error else []) + ["rc=100"])
                # an error the section doesn't retry: the try's output whole, at once
                rc, n, out, err = self.run_fetched_as(section, argv, 99, "E: Sub-process /usr/bin/dpkg returned an error code (1)")
                self.assertEqual((rc, n), (100, 1), out)
                self.assertEqual(out.splitlines(), ["progress of try 1", "E: Sub-process /usr/bin/dpkg returned an error code (1)",
                                                    "W: its stderr", "rc=100"])
        # a progress bar's frames (\r) in the line that made a retry: one line still
        rc, n, out, err = self.run_fetched_as("Guix", "guix pull", 1, "50%\rguix pull: error: Git error: SSL error: syscall failure: ")
        self.assertEqual((rc, n), (0, 2), out)
        self.assertEqual(out.splitlines()[0], "in-guest: a download failed: guix pull again in 60 s (1 of 20): "
                         "50%guix pull: error: Git error: SSL error: syscall failure: ")

    def test_retry_lines_known_for_their_guests_only(self):
        """The retry lines are accepted only for their own package manager's guests, and only in
        their own words: a line that merely starts like one, or the try's error alone, stays."""
        line = "in-guest: a download failed: pacman again in 30 s (1 of 10): error: failed retrieving file 'x' from m : 404"
        self.assertEqual(self.unknown_lines("pacman", [line]), [])
        for pm in ("apt", "xbps", "guix", None):
            self.assertEqual(self.unknown_lines(pm, [line]), [line], pm)
        for pm, x in (("apt", "in-guest: a download failed: apt-get again in 30 s (1 of 10)"),
                      ("apt", "in-guest: flatpak update failed"),
                      ("portage", "in-guest: emerge --sync failed: again in 60 s"),
                      ("ips", "in-guest: pkg update failed (1)"),
                      ("ips", "in-guest: a publisher's repository can't be reached"),
                      ("snap", "in-guest: snap refresh --list failed (1)"),
                      ("dragonfly", "in-guest: git ls-remote https://github.com/DragonFlyBSD/DragonFlyBSD.git refs/heads/x kept failing"),
                      ("pacman", "error: failed retrieving file 'x' from m : 404")):
            self.assertEqual(self.unknown_lines(pm, [x]), [x], (pm, x))

    def run_emerge_sync(self, fails, error, secs=5):
        """Linux.portage's emerge --sync loop under a stub emerge that fails FAILS times with ERROR on
        stderr, each try taking SECS s (a list: the first try's, the second's...) of a stand-in
        clock, which sleep moves too: (exit status, its lines, stderr, when each try began, the
        clock at the end)."""
        secs = " ".join(map(str, secs if isinstance(secs, list) else [secs] * 5))
        sec = self.sections()["Linux.portage"]
        self.assertNotIn("emerge --sync -q $o || exit 1", sec)
        m = re.search(r"^( *)SYNC_BUDGET=\d+\n\1t0=[^\n]*\n\1tries=0\n\1until emerge --sync .*?\n\1done\n(?:\1(?:cat|rm) [^\n]*\n)*",
                      sec, re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "clock").write_text(f"{self.NOW}\n")
            Path(d, "error").write_text(error)
            b = self.stub_bin("emerge", textwrap.dedent(f"""\
                [ "$*" = "--sync -q --color=n --nospinner" ] || exit 2
                now=$(cat {d}/clock); echo $now >>{d}/began
                c=$(grep -c . {d}/began); set -- {secs}; shift $((c - 1)); echo $((now + $1)) >{d}/clock
                if [ "$c" -le {fails} ]; then
                    echo ">>> Syncing repository 'gentoo' into '/var/db/repos/gentoo'... ($c)"
                    cat {d}/error >&2; exit 1
                fi
                echo ">>> Syncing repository 'gentoo' into '/var/db/repos/gentoo'... done"
                echo " * IMPORTANT: 2 news items need reading for repository 'gentoo'." >&2
                """))
            code = (f'say() {{ echo "in-guest: $*"; }}\ndate() {{ cat {d}/clock; }}\n'
                    f'sleep() {{ echo $(($(cat {d}/clock) + $1)) >{d}/clock.new; mv {d}/clock.new {d}/clock; }}\n'
                    'o="--color=n --nospinner"\n(\n' + textwrap.dedent(m[0]).replace("/run/", f"{d}/") + '); echo "rc=$?"\n')
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
            self.assertEqual(sorted(os.listdir(d)), ["began", "clock", "error"], "the loop leaves its files behind")
            began = [int(x) - self.NOW for x in Path(d, "began").read_text().split()]
            end = int(Path(d, "clock").read_text()) - self.NOW
        lines = r.stdout.splitlines()
        self.assertRegex(lines[-1], r"^rc=\d+$")
        return int(lines[-1][3:]), lines[:-1], r.stderr, began, end

    SYNCING = ">>> Syncing repository 'gentoo' into '/var/db/repos/gentoo'... "

    def test_emerge_sync_tries_tried_again_are_one_line_each(self):
        """emerge --sync again while it fails (a Manifest mismatch, gentoo-systemd 2026-11-17), up
        to 5 times: a failed try is one line, its first !!! line, and the try that worked is
        printed alone, stdout and stderr; the last of 5 failed tries is printed whole."""
        error = "!!! Manifest mismatch for metadata/Manifest.gz\n"
        for fails, want_rc in ((2, 0), (99, 1)):
            with self.subTest(fails=fails):
                rc, lines, err, began, _ = self.run_emerge_sync(fails, error)
                tried = min(fails, 4)
                self.assertEqual((rc, began), (want_rc, [65 * i for i in range(tried + 1)]), lines)
                self.assertEqual(lines[:tried], [f"in-guest: emerge --sync failed: again in 60 s ({i} of 4): "
                                                 "!!! Manifest mismatch for metadata/Manifest.gz" for i in range(1, tried + 1)])
                self.assertEqual(self.unknown_lines("portage", lines[:tried]), [])
                if want_rc == 0:
                    self.assertEqual(lines[tried:], [self.SYNCING + "done"])
                    self.assertEqual(err, " * IMPORTANT: 2 news items need reading for repository 'gentoo'.\n")
                else:
                    self.assertEqual(lines[tried:], [self.SYNCING + "(5)"])
                    self.assertEqual(err, error)

    def test_emerge_sync_gives_up_on_slow_tries_before_t2_does(self):
        """Tries that each take Portage's 1200 s of key refreshes (t2v-20261225T0654-dcbb-r2): no
        third one, the second's output is printed whole, and the retry line has the line after
        the "!!!" one, which names the cause.  Whatever each try takes up to that, the loop ends
        within 3000 s of t2's 5400 s for the whole job."""
        error = ("!!! Manifest verification impossible due to keyring problem:\n"
                 "OpenPGP keyring refresh failed:\n\ngpg: keyserver refresh failed: No route to host\r\ngpg: more\n")
        rc, lines, err, began, end = self.run_emerge_sync(99, error, 1200)
        self.assertEqual((rc, began, end), (1, [0, 1260], 2460), lines)
        retry = ("in-guest: emerge --sync failed: again in 60 s (1 of 4): !!! Manifest verification impossible due to keyring "
                 "problem: OpenPGP keyring refresh failed: gpg: keyserver refresh failed: No route to host")
        self.assertEqual(lines, [retry, "in-guest: emerge --sync failed: no more tries after 2460 s (2 of 5 made)", self.SYNCING + "(2)"])
        self.assertEqual(err, error.replace("\r\n", "\n"))
        self.assertEqual(self.unknown_lines("portage", [retry]), [])
        # a slow try, then one that works
        rc, lines, err, began, _ = self.run_emerge_sync(1, error, 1200)
        self.assertEqual((rc, began, lines), (0, [0, 1260], [retry, self.SYNCING + "done"]))
        budget = int(re.search(r"^ *SYNC_BUDGET=(\d+)$", self.sections()["Linux.portage"], re.M)[1])
        # ([1200, 477, 1200]: the last try begins 3 s inside the budget)
        for secs in (5, 300, 390, 391, 540, 840, 841, 1200, [1200, 477, 1200], [1200, 480]):
            with self.subTest(secs=secs):
                rc, lines, err, began, end = self.run_emerge_sync(99, error, secs)
                self.assertEqual(rc, 1)
                self.assertLess(began[-1], budget)
                self.assertTrue(len(began) == 5 or end + 60 >= budget, (began, end))
                self.assertLessEqual(end, 3000)
        # an error of no such form, and none at all
        for error, why in (("rsync error: timeout (code 30)\nnext\n", "rsync error: timeout (code 30)"), ("what\n", "no !!! or error line")):
            self.assertEqual(self.run_emerge_sync(1, error)[1][0], f"in-guest: emerge --sync failed: again in 60 s (1 of 4): {why}")

    def run_binhost_index(self, fails, error=None, rc=0):
        """Linux.portage's fetch of the binhost's index under a stub emerge that says ERROR on stderr
        FAILS times, and exits RC each time: (exit status, its lines, how many tries, the seconds slept)."""
        m = re.search(r"^( *)tries=0\n\1while :; do\n\1    emerge -puDN [^\n]*>/run/bko-index\.out .*?\n\1done\n",
                      self.sections()["Linux.portage"], re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "error").write_text(self.NO_INDEX if error is None else error)
            b = self.stub_bin("emerge", textwrap.dedent(f"""\
                [ "$*" = "-puDN --color=n --nospinner @world" ] || exit 2
                echo x >>{d}/calls
                echo "[ebuild     U  ] sys-libs/glibc-2.44-r9 [2.43-r4]"
                [ "$(grep -c . {d}/calls)" -gt {fails} ] || cat {d}/error >&2
                exit {rc}
                """))
            code = (f'say() {{ echo "in-guest: $*"; }}\nsleep() {{ echo $1 >>{d}/slept; }}\n'
                    'o="--color=n --nospinner"\n(\n' + textwrap.dedent(m[0]).replace("/run/", f"{d}/") + '); echo "rc=$?"\n')
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
            self.assertEqual(r.stderr, "")
            self.assertFalse(Path(d, "bko-index.out").exists(), "the loop leaves its file behind")
            calls = len(Path(d, "calls").read_text().split())
            slept = sum(map(int, Path(d, "slept").read_text().split())) if Path(d, "slept").exists() else 0
        lines = r.stdout.splitlines()
        return int(lines[-1][3:]), lines[:-1], calls, slept

    # gentoo-systemd's stderr (t2v-20261231T1624-089d)
    NO_INDEX = (
        "\n\n!!! [gentoo] Error fetching binhost package info from 'https://distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64'\n"
        "!!! [gentoo] <urlopen error [Errno -2] Name or service not known>\n\n\n!!! The following installed packages are masked:\n")

    def test_portage_waits_for_the_binhosts_index(self):
        """An index that can't be fetched leaves emerge its old copy and exit status 0: it is tried
        again, a line a try, before the plan; after 10 tries the update stops with a line that
        flakes.json knows.  Nothing else emerge says or returns makes another try."""
        why = ("!!! [gentoo] Error fetching binhost package info from 'https://distfiles.gentoo.org/releases/amd64/binpackages/23.0/x86-64' "
               "!!! [gentoo] <urlopen error [Errno -2] Name or service not known>")
        again = lambda n: [f"in-guest: the binhost's index wasn't fetched: again in 60 s ({i} of 9): {why}" for i in range(1, n + 1)]  # noqa: E731
        self.assertEqual(self.run_binhost_index(0), (0, [], 1, 0))
        self.assertEqual(self.run_binhost_index(2), (0, again(2), 3, 120))
        gone = f"in-guest: the binhost's index couldn't be fetched (10 tries): {why}"
        self.assertEqual(self.run_binhost_index(99), (1, again(9) + [gone], 10, 540))
        self.assertEqual(self.unknown_lines("portage", again(9)), [])
        self.assertEqual(self.unknown_lines("portage", [gone]), [gone])
        from t2lib import guest_judge   # (unknown_lines has put T2 on sys.path)
        flakes = json.loads((TESTVM / "test2/guest/flakes.json").read_text(encoding="utf-8"))
        self.assertIsNotNone(guest_judge.match_flake("gentoo-systemd", again(9)[-7:] + [gone], flakes))
        self.assertIsNone(guest_judge.match_flake("gentoo-systemd", again(8), flakes))
        for rc in (0, 1):
            self.assertEqual(self.run_binhost_index(99, "!!! The following installed packages are masked:\n", rc), (0, [], 1, 0))
        # and it comes between the sync and the first plan
        sec = self.sections()["Linux.portage"]
        self.assertLess(sec.index("until emerge --sync"), sec.index(">/run/bko-index.out"))
        self.assertLess(sec.index(">/run/bko-index.out"), sec.index("HOLD_DAYS="))

    def run_flatpak(self, fails):
        """Linux.apt's flatpak update on elementary under a stub flatpak whose update fails FAILS
        times: (exit status, stdout, stderr, how many updates ran)."""
        sec = self.sections()["Linux.apt"]
        a = sec.index("        if grep -qs '^ID=elementary$' /etc/os-release && has flatpak; then\n")
        block = sec[a:sec.index("\n        fi\n", a) + len("\n        fi\n")]
        with tempfile.TemporaryDirectory() as d:
            Path(d, "os-release").write_text("ID=elementary\n")
            b = self.stub_bin("flatpak", textwrap.dedent(f"""\
                case $1 in
                list) echo "org.gnome.Epiphany/x86_64/stable	true" ;;
                uninstall) echo "Nothing unused to uninstall" ;;
                update)
                    c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                    echo "Looking for updates..."
                    if [ "$c" -lt {fails} ]; then
                        echo "error: While pulling runtime/io.elementary.Platform/x86_64/8.2 from remote appcenter: Curl error: Timeout was reached" >&2
                        exit 1
                    fi
                    echo "Updates complete." ;;
                esac
                """))
            code = ('has() { command -v "$1" >/dev/null 2>&1; }\nsay() { echo "in-guest: $*"; }\n'
                    'step() { echo "in-guest: step: $*"; }\nsleep() { :; }\n(\n'
                    + textwrap.dedent(block).replace("/etc/os-release", f"{d}/os-release").replace("/run/", f"{d}/")
                    + '); echo "rc=$?"\n')
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
            self.assertEqual(sorted(os.listdir(d)), ["count", "os-release"], "the loop leaves its files behind")
            return int(re.search(r"rc=(\d+)", r.stdout)[1]), r.stdout, r.stderr, int(Path(d, "count").read_text())

    def test_flatpak_update_tries_tried_again_are_one_line_each(self):
        """elementary's flatpak update, tried up to 10 times: a failed try is one line, its error:
        line (accepted for the apt guests), and the try that worked is printed alone; the 10th
        failure is printed whole."""
        error = ("error: While pulling runtime/io.elementary.Platform/x86_64/8.2 from remote appcenter: "
                 "Curl error: Timeout was reached")
        rc, out, err, n = self.run_flatpak(2)
        self.assertEqual((rc, n, err), (0, 3, ""), out)
        lines = out.splitlines()
        self.assertEqual(lines, [f"in-guest: flatpak update failed: again in 30 s ({i} of 10): {error}" for i in (1, 2)]
                         + ["Looking for updates...", "Updates complete.", "Nothing unused to uninstall", "rc=0"])
        self.assertEqual(self.unknown_lines("apt", lines[:2]), [])
        rc, out, err, n = self.run_flatpak(99)
        self.assertEqual((rc, n, err), (1, 10, error + "\n"), out)
        self.assertEqual(out.splitlines()[9:], ["Looking for updates...", "in-guest: flatpak update failed", "rc=1"])

    def test_snap_refresh_tries_tried_again_are_one_line_each(self):
        """Linux.apt's snap refresh: a try the store failed in transit is one line, its url.Error
        line (accepted for the apt guests); its own lines never reach the log, though the snaps it
        refreshed still make the step line."""
        for err in (self.SNAP_TIMEOUT, self.SNAP_RESET):
            with self.subTest(err=err[60:100]):
                rc, out, n = self.run_snapd_refresh("hwctl 1.2 from Someone refreshed\n",
                                                    ("snapd 2.78 from Canonical** refreshed\n" + err, 1), (err, 1))
                self.assertEqual((rc, n), (0, 3), out)
                why = err.splitlines()[1]
                lines = out.splitlines()
                self.assertEqual(lines[:2], [f"in-guest: the snap store didn't answer: snap refresh again in 30 s ({i} of 10): {why}"
                                             for i in (1, 2)])
                self.assertEqual(lines[2:], ["hwctl 1.2 from Someone refreshed", "in-guest: step: snapd: refreshed hwctl snapd ",
                                             "fell-through"])
                self.assertEqual(self.unknown_lines("apt", lines[:2]), [])

    def test_snapcore_tries_tried_again_are_one_line_each(self):
        """Ubuntu Core's refresh --list and --no-wait: a try the store failed in transit is one
        line, its url.Error line, accepted for uc24 (known-lines.json's snap); its own lines never
        reach the log."""
        done = ["none", "7  Done  today  today  Refresh"]
        for arg in ("list", "no-wait"):
            with self.subTest(arg=arg):
                rc, out, calls = self.run_snapcore(done, fails={arg: (2, self.SNAP_TIMEOUT)})
                self.assertEqual(rc, 0, out)
                self.assertNotIn("error: cannot perform the following tasks", out)
                why = self.SNAP_TIMEOUT.splitlines()[1]
                retries = [x for x in out.splitlines() if "didn't answer" in x]
                self.assertEqual(retries, [f"in-guest: the snap store didn't answer: snap refresh --{arg} again in 30 s ({i} of 10): {why}"
                                           for i in (1, 2)])
                self.assertEqual(self.unknown_lines("snap", retries), [])
        spec = json.loads((T2 / "guest" / "spec.json").read_text())
        self.assertIn("entry:testvm/test2/guest/known-lines.json#snap", spec["entries"]["uc24"].get("judge", []))

    def test_dragonfly_git_tries_tried_again_are_one_line_each(self):
        """DragonFly's git ls-remote and shallow clone, run again while they fail: a failed try is
        one line, its fatal: line (accepted for dragonfly6), git's own stderr only from the try that
        worked or the last."""
        sec = self.sections()["DragonFly"]
        fatal = "fatal: unable to access 'https://github.com/DragonFlyBSD/DragonFlyBSD.git/': Could not resolve host: github.com"
        m = re.search(r"^( *)lsremote\(\) \{\n.*?^\1\}\n", sec, re.M | re.S)
        self.assertIsNotNone(m)
        for fails, want in ((2, 0), (99, 1)):
            with self.subTest(what="ls-remote", fails=fails), tempfile.TemporaryDirectory() as d:
                b = self.stub_bin("git", textwrap.dedent(f"""\
                    c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                    if [ "$c" -lt {fails} ]; then echo "{fatal}" >&2; exit 128; fi
                    printf 'abc123\\trefs/heads/DragonFly_RELEASE_6_4\\n'
                    """))
                code = ('say() { echo "in-guest: $*"; }\nsleep() { :; }\nrepo=https://github.com/DragonFlyBSD/DragonFlyBSD.git\n'
                        + textwrap.dedent(m[0]).replace("/tmp/bko-", f"{d}/bko-")
                        + 'head=$(lsremote refs/heads/DragonFly_RELEASE_6_4); echo "rc=$? head=$head"\n')
                r = subprocess.run(["sh", "-c", code], capture_output=True, text=True,
                                   env={**os.environ, "PATH": f"{b}:{os.environ['PATH']}"})
                self.assertEqual(sorted(os.listdir(d)), ["count"], "lsremote leaves its files behind")
                lines = r.stderr.splitlines()
                tried = min(fails, 10)
                self.assertEqual(lines[:tried], ["in-guest: git ls-remote https://github.com/DragonFlyBSD/DragonFlyBSD.git failed: "
                                                 f"again in 30 s ({i} of 10): {fatal}" for i in range(1, tried + 1)], r.stderr)
                self.assertEqual(self.unknown_lines("dragonfly", lines[:tried]), [])
                if want == 0:
                    self.assertEqual((r.stdout, lines[tried:]), ("rc=0 head=abc123\n", []))
                else:
                    self.assertEqual(r.stdout, "rc=1 head=\n")
                    self.assertEqual(lines[tried:], [fatal, "in-guest: git ls-remote https://github.com/DragonFlyBSD/DragonFlyBSD.git "
                                                     "refs/heads/DragonFly_RELEASE_6_4 kept failing"])
        m = re.search(r"^( *)n=0\n\1until make -C /usr src-create-shallow .*?\n\1done\n(?:\1(?:cat|rm) [^\n]*\n)*", sec, re.M | re.S)
        self.assertIsNotNone(m)
        reset = "fatal: unable to access 'https://github.com/DragonFlyBSD/DragonFlyBSD.git/': Recv failure: Connection reset by peer"
        for fails, want in ((2, 0), (99, 1)):
            with self.subTest(what="clone", fails=fails), tempfile.TemporaryDirectory() as d:
                code = textwrap.dedent(f"""\
                    say() {{ echo "in-guest: $*"; }}
                    sleep() {{ :; }}
                    make() {{
                        c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                        echo "Cloning into '/usr/src'..." >&2; mkdir -p {d}/src
                        if [ "$c" -lt {fails} ]; then echo "{reset}" >&2; echo "*** Error code 128" >&2; return 2; fi
                        echo "make: checked out"
                    }}
                    branch=DragonFly_RELEASE_6_4 repo=https://github.com/DragonFlyBSD/DragonFlyBSD.git
                    (
                    """) + textwrap.dedent(m[0]).replace("/tmp/bko-", f"{d}/bko-").replace("/usr/src", f"{d}/src") + '); echo "rc=$?"\n'
                r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
                left = sorted(os.listdir(d))
                lines = r.stdout.splitlines()
                tried = min(fails, 5)
                self.assertEqual(lines[:tried], [f"in-guest: the shallow clone of https://github.com/DragonFlyBSD/DragonFlyBSD.git failed: "
                                                 f"again in 60 s ({i} of 5): {reset}" for i in range(1, tried + 1)], r.stdout)
                self.assertEqual(self.unknown_lines("dragonfly", lines[:tried]), [])
                self.assertEqual(lines[tried:], [f"rc={want}"])
                if want == 0:
                    self.assertEqual((r.stderr, left), ("Cloning into '/usr/src'...\n", ["count", "src"]))
                else:
                    self.assertEqual(r.stderr, f"Cloning into '/usr/src'...\n{reset}\n*** Error code 128\n")
                    self.assertEqual(left, ["count", "src"])

    def test_pops_updaters_masked_before_apt(self):
        """Pop!_OS's pop-system-updater and pop-upgrade run apt-get update on their own (pop24's
        lock, t2v-20261118T1426-76be): masked for the boot where they're installed, before the
        first apt-get."""
        apt = self.sections()["Linux.apt"]
        mask = "systemctl mask --runtime --now com.system76.SystemUpdater.service pop-upgrade.service"
        self.assertIn(mask, apt)
        self.assertIn("if has pop-system-updater || has pop-upgrade; then", apt)
        self.assertLess(apt.index(mask), apt.index("$apt -o APT::Update::Error-Mode=any update"))

    def test_apt_batches_take_dependencies_first(self):
        """apt's batches go dependencies first (libpcre2-8-0 before libglib2.0-0t64: pikaos4,
        2026-11-18): each package once, alternatives and arch-qualified names count, virtual
        ones and packages not upgraded don't, a cycle is cut, an unlisted package keeps its place."""
        apt = self.sections()["Linux.apt"]
        m = re.search(r"^( *)deps_first\(\) \{\n.*?^\1\}\n", apt, re.M | re.S)
        self.assertIsNotNone(m)
        self.assertIn('order=$(deps_first "$@"); [ -z "$order" ] || set -- $order', apt)
        listing = textwrap.dedent("""\
            bash
              PreDepends: libc6
              PreDepends: libtinfo6
            libglib2.0-0t64
              Depends: libc6
              Depends: libpcre2-8-0
             |Depends: <libffi-virt>
              Depends: libffi8:any
            libgcc-s1:i386
              Depends: gcc-16-base:i386
            <mailx>
            cyc-a
              Depends: cyc-b
            cyc-b
              Depends: cyc-a
            libpcre2-8-0
              Depends: libc6
            """)
        pkgs = ["bash", "libglib2.0-0t64", "unlisted", "libgcc-s1", "cyc-a", "cyc-b",
                "libpcre2-8-0", "libffi8", "gcc-16-base", "libgcc-s1"]
        with tempfile.TemporaryDirectory() as d:
            stub = Path(d, "apt-cache")
            stub.write_text(f"#!/bin/sh\ncat <<'EOF'\n{listing}EOF\n")
            stub.chmod(0o755)
            script = textwrap.dedent(m[0]) + 'deps_first "$@"; echo "rc=$?"; deps_first; echo "rc=$?"\n'
            env = dict(os.environ, PATH=f"{d}:{os.environ['PATH']}")
            r = subprocess.run(["sh", "-c", script, "sh", *pkgs], capture_output=True, text=True, env=env)
        self.assertEqual(r.stdout.split(), [
            "bash", "libpcre2-8-0", "libffi8", "libglib2.0-0t64", "unlisted", "gcc-16-base",
            "libgcc-s1", "cyc-b", "cyc-a", "rc=0", "rc=0"], r.stderr)

    def run_leave_out(self, dist, batch, without="", dist_rc=0, batch_rc=0, without_rc=0):
        """Linux.apt's dist_sim, then leave_out for the batch dbus-daemon curl, under an apt-get
        whose simulations print DIST (dist-upgrade), BATCH, and WITHOUT (the batch with a "NAME-").
        (stdout's lines, $out, the apt-get calls)."""
        apt = self.sections()["Linux.apt"]
        m = re.search(r"^( *)sim_new\(\) \{.*?^\1leave_out\(\) \{\n.*?^\1\}\n", apt, re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            for name, text in (("dist", dist), ("batch", batch), ("without", without)):
                Path(d, name).write_text(text)
            stub = Path(d, "apt-get")
            stub.write_text(f"""#!/bin/sh
echo "$*" >>{d}/calls
case "$* " in
*dist-upgrade*) cat {d}/dist; exit {dist_rc} ;;
*"- "*) cat {d}/without; exit {without_rc} ;;
*) cat {d}/batch; exit {batch_rc} ;;
esac
""")
            stub.chmod(0o755)
            code = (f'say() {{ echo "in-guest: $*"; }}\napt="{stub} -y"\n' + textwrap.dedent(m[0]).replace("/run/", d + "/")
                    + 'out=stale; dist_sim; leave_out dbus-daemon curl; echo out=$out\n')
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            *said, out = r.stdout.splitlines()
            return said, out.removeprefix("out="), Path(d, "calls").read_text().splitlines()

    def test_apt_batches_install_only_what_the_whole_upgrade_would(self):
        """A batch with dbus-daemon but not dbus-user-session made apt install dbus-broker
        (ubuntu26-raid, GuestTest2 t2v-20261227T2020-69ee): what a batch would newly install and
        the dist-upgrade wouldn't is left out, when apt can do the batch without it."""
        kernel = "Inst linux-image-7 (7.0 Ubuntu:26.04 [amd64])\n"
        up = "Inst dbus-daemon [1-4] (1-4.1 Ubuntu:26.04 [amd64]) [dbus-user-session:amd64 ]\nInst curl [8-1] (8-2 Ubuntu:26.04 [amd64])\n"
        broker = "Inst dbus-broker (37-5 Ubuntu:26.04/resolute [amd64])\nConf dbus-broker (37-5 Ubuntu:26.04/resolute [amd64])\n"
        session = "Inst dbus-user-session [1-4] (1-4.1 Ubuntu:26.04 [amd64])\n"
        dist = "-y -s dist-upgrade"
        plain = "-y -s install --only-upgrade dbus-daemon curl"
        left = "in-guest: this batch leaves out what the whole upgrade wouldn't install: dbus-broker"
        kept = "in-guest: this batch installs what the whole upgrade wouldn't: dbus-broker"
        self.assertEqual(self.run_leave_out(kernel + up + session, up + broker, up + session),
                         ([left], "dbus-broker-", [dist, plain, plain + " dbus-broker-"]))
        # Nothing new, or only what the dist-upgrade installs too: the batch goes as it is.
        for batch in (up, up + kernel):
            self.assertEqual(self.run_leave_out(kernel + up, batch), ([], "", [dist, plain]))
        # The dist-upgrade installs nothing new, or installs it itself.
        self.assertEqual(self.run_leave_out(up, up + broker, up + session)[1], "dbus-broker-")
        self.assertEqual(self.run_leave_out(up + broker, up + broker), ([], "", [dist, plain]))
        # apt can't without it, takes another in its place, or removes more: as it is, and said.
        for kw in ({"without": "", "without_rc": 100}, {"without": up + "Inst other-bus (1 Ubuntu:26.04 [amd64])\n"},
                   {"without": up + "Remv dbus-user-session [1-4]\n"}):
            with self.subTest(**kw):
                self.assertEqual(self.run_leave_out(up, up + broker, **kw)[:2], ([kept], ""))
        # A simulation that fails decides nothing: the real run reports the error.
        self.assertEqual(self.run_leave_out("", up + broker, dist_rc=100), ([], "", [dist]))
        self.assertEqual(self.run_leave_out(up, "", batch_rc=100), ([], "", [dist, plain]))
        apt = self.sections()["Linux.apt"]
        self.assertRegex(apt, r"\n *leave_out \$batch\n *fetched \$apt install --only-upgrade \$batch \$out && fetched \$apt clean \|\| exit 1\n")
        self.assertRegex(apt, r"\n *dist_sim\n *while \[ \$# -gt 0 \]; do\n")

    def test_pikaos_apt_runs_without_pikmans_hook(self):
        """pikman-update-manager 4.4 deletes the script its 1.3.2's Post-Invoke hook calls, and
        the apt that installs it fails (pikaos4 and pikaos4-luks, GuestTest2
        t2v-20261227T2020-69ee): on PikaOS only, apt's copy of apt.conf.d goes without that
        hook; the guest's own files stay."""
        apt = self.sections()["Linux.apt"]
        m = re.search(r"^( *)sm=90-anduinos.*?^\1fi\n", apt, re.M | re.S)
        self.assertIsNotNone(m)
        hook, other = "99dpkgpikmanreload", "50appstream"
        for osid, files, copy in (("pika", (hook, other), {other}), ("pika", (hook, other, "20packagekit"), {other}),
                                  ("pika", (other,), None), ("pika", (other, "20packagekit"), {other}),
                                  ("debian", (hook, other), None), ("debian", (hook, other, "20packagekit"), {hook, other})):
            with self.subTest(osid=osid, files=files), tempfile.TemporaryDirectory() as d:
                parts = Path(d, "etc/apt/apt.conf.d")
                parts.mkdir(parents=True)
                Path(d, "run").mkdir()
                Path(d, "etc/os-release").write_text(f"NAME=x\nID={osid}\n")
                for f in files:
                    (parts / f).write_text("x\n")
                code = 'say() { echo "$*"; }\n' + textwrap.dedent(m[0]).replace("/run/", d + "/run/").replace("/etc/", d + "/etc/")
                r = subprocess.run(["sh", "-c", code + 'echo "conf=$APT_CONFIG"\n'], capture_output=True, text=True,
                                   env={"PATH": os.environ["PATH"]})
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertEqual({p.name for p in parts.iterdir()}, set(files))
                got = Path(d, "run/bko-apt.conf.d")
                self.assertEqual({p.name for p in got.iterdir()} if got.exists() else None, copy)
                self.assertEqual(r.stdout.splitlines()[-1], "conf=" + (f"{d}/run/bko-apt.conf" if copy else ""))
                self.assertEqual("pikman" in r.stdout, osid == "pika" and hook in files)

    def run_grubpc(self, devices="0", empty="0", upgradable=True, efi=False, mbr=b"\xebc\x90" + b"\0" * 381 + b"GRUB \0Geom",
                   disks="vda disk"):
        """Linux.apt's grub-pc install-device block, with debconf, apt, findmnt and lsblk stand-ins:
        DEVICES and EMPTY are debconf-communicate's answers for grub-pc/install_devices and
        grub-pc/install_devices_empty, MBR the disk's first bytes, DISKS lsblk's NAME TYPE lines
        (the scratch folder before each name).  Returns (stdout, the selections set, $grubpc_dev)."""
        apt = self.sections()["Linux.apt"]
        m = re.search(r"^( *)grubpc_q\(\) \{.*?\n\1grubpc_dev=\n\1if .*?^\1fi\n", apt, re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "boot/grub/i386-pc").mkdir(parents=True)
            if efi:
                Path(d, "sys/firmware/efi").mkdir(parents=True)
            Path(d, "vda").write_bytes(mbr)
            block = textwrap.dedent(m[0]).replace("/sys/firmware/efi", f"{d}/sys/firmware/efi") \
                .replace("[ -d /boot/grub/i386-pc ]", f"[ -d {d}/boot/grub/i386-pc ]")
            lsblk = "\n".join(f"{d}/{x}" for x in disks.splitlines())
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                apt() {{ [ "$*" = "list --upgradable" ] || return 2; echo "Listing..."; {"echo 'grub-pc/stable-security 2.12-9+deb13u4 amd64 [upgradable from: 2.12-9+deb13u2]'" if upgradable else ":"}; }}
                findmnt() {{ [ "$*" = "-no SOURCE -T /boot/grub" ] && echo "/dev/vda1[/boot]"; }}
                lsblk() {{ [ "$*" = "-lnps -o NAME,TYPE /dev/vda1" ] && printf '%s\\n' "/dev/vda1 part" "$(cat {d}/lsblk)"; }}
                """) + block + 'echo "dev=$grubpc_dev"\n'
            Path(d, "lsblk").write_text(lsblk + "\n")
            bin_ = Path(d, "bin")
            bin_.mkdir()
            Path(bin_, "debconf-communicate").write_text(textwrap.dedent(f"""\
                #!/bin/sh
                [ "$1" = grub-pc ] || exit 2
                read q n
                case $n in grub-pc/install_devices) echo '{devices}' ;; grub-pc/install_devices_empty) echo '{empty}' ;; *) echo "10 $n doesn't exist"; exit 10 ;; esac
                """))
            Path(bin_, "debconf-set-selections").write_text(f"#!/bin/sh\ncat >>{d}/set\n")
            for f in bin_.iterdir():
                f.chmod(0o755)
            env = dict(os.environ, PATH=f"{bin_}:{os.environ['PATH']}")
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env=env)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            sel = Path(d, "set").read_text().replace(d, "D") if Path(d, "set").exists() else ""
            out = r.stdout.replace(d, "D")
        return out.splitlines()[:-1], sel, out.splitlines()[-1][len("dev="):]

    def test_grub_pc_with_no_install_device_is_given_the_grub_disk_for_the_upgrade(self):
        """grub-pc's postinst under noninteractive debconf fails the upgrade when
        grub-pc/install_devices is empty (mx25, grub-pc 2.12-9+deb13u4, GuestTest2
        t2v-20261121T1316-3466): for the upgrade, debconf names the one disk under /boot/grub
        whose first sector is GRUB's, and the empty answer is put back after the upgrade."""
        out, sel, dev = self.run_grubpc()
        self.assertEqual(out, ["in-guest: grub-pc's install device for this update: D/vda (debconf names none)"])
        self.assertEqual(sel, "grub-pc grub-pc/install_devices multiselect D/vda\n")
        self.assertEqual(dev, "D/vda")
        for devices in ("0 ",):
            self.assertEqual(self.run_grubpc(devices=devices)[2], "D/vda")
        apt = self.sections()["Linux.apt"]
        self.assertRegex(apt, r"fetched \$apt dist-upgrade .*\|\| exit 1\n *if \[ -n \"\$grubpc_dev\" \]; then\n"
                              r" *echo \"grub-pc grub-pc/install_devices multiselect\" \| debconf-set-selections \|\| exit 1\n")
        self.assertLess(apt.index("grubpc_dev="), apt.index("apt-mark showhold >/run/bko-held"))
        # left alone: a device named, the empty answer confirmed, no new grub-pc, booted by UEFI
        for kw in ({"devices": "0 /dev/vda"}, {"devices": "10 grub-pc/install_devices doesn't exist"},
                   {"empty": "0 true"}, {"upgradable": False}, {"efi": True}):
            with self.subTest(**kw):
                self.assertEqual(self.run_grubpc(**kw), ([], "", ""))
        # no GRUB disk to name: a warning, nothing set (the postinst then fails as before)
        for kw in ({"mbr": b"\0" * 512}, {"disks": "vda disk\nvdb disk"}, {"disks": ""}):
            with self.subTest(**kw):
                out, sel, dev = self.run_grubpc(**kw)
                self.assertEqual((sel, dev), ("", ""))
                self.assertEqual(len(out), 1)
                self.assertTrue(out[0].startswith("in-guest: warning: debconf names no install device for grub-pc"), out)

    def run_kho(self, config=True, booted="root=ZFS=rpool/ROOT/pve-1 boot=zfs", grub=True, grub_cfg=False,
                pbt=True, uuids="06D4-31B8\n", kernel_cmdline="root=ZFS=rpool/ROOT/pve-1 boot=zfs console=ttyS0,115200n8\n",
                zfs=True, refresh_rc=0):
        """Linux.apt's kho=off blocks in a scratch root D, with update-grub and proxmox-boot-tool
        stand-ins (PBT: the tool is there; UUIDS and KERNEL_CMDLINE its two files, None for no
        file).  Returns (exit status, stdout, the stand-ins' calls, /etc/kernel/cmdline after or
        None, whether GRUB's drop-in is there after)."""
        apt = self.sections()["Linux.apt"]
        m = re.search(r"^( *)kho=\n\1if grep -qs '\^CONFIG_KEXEC_HANDOVER_ENABLE_DEFAULT=y'.*?\n\1    exit 4\n\1fi\n", apt, re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            for sub in ("boot", "proc", "etc/default", "etc/kernel", "sys/module", "bin"):
                Path(d, sub).mkdir(parents=True)
            if config:
                Path(d, "boot/config-7.0.14-28-pve").write_text("CONFIG_KEXEC_HANDOVER=y\nCONFIG_KEXEC_HANDOVER_ENABLE_DEFAULT=y\n")
            Path(d, "proc/cmdline").write_text(booted + "\n")
            if grub:
                Path(d, "etc/default/grub").write_text('GRUB_CMDLINE_LINUX_DEFAULT="quiet"\n')
                Path(d, "bin/update-grub").write_text(f"#!/bin/sh\necho update-grub >>{d}/calls\n")
            if grub_cfg:
                Path(d, "etc/default/grub.d").mkdir()
                Path(d, "etc/default/grub.d/bko-kho.cfg").write_text("x\n")
            if pbt:
                Path(d, "bin/proxmox-boot-tool").write_text(f'#!/bin/sh\necho "proxmox-boot-tool $*" >>{d}/calls\nexit {refresh_rc}\n')
            if uuids is not None:
                Path(d, "etc/kernel/proxmox-boot-uuids").write_text(uuids)
            if kernel_cmdline is not None:
                Path(d, "etc/kernel/cmdline").write_text(kernel_cmdline)
            if zfs:
                Path(d, "sys/module/zfs").mkdir()
            Path(d, "bin/uname").write_text("#!/bin/sh\necho 7.0.14-28-pve\n")
            for f in Path(d, "bin").iterdir():
                f.chmod(0o755)
            block = textwrap.dedent(m[0])
            for p in ("/boot/config-", "/proc/cmdline", "/etc/default/grub", "/etc/kernel/", "/sys/module/zfs"):
                block = block.replace(p, d + p)
            script = textwrap.dedent("""\
                has() { command -v "$1" >/dev/null 2>&1; }
                say() { echo "in-guest: $*"; }
                step() { echo "in-guest: step: $*"; }
                """) + block + 'echo "went on"\n'
            env = dict(os.environ, PATH=f"{d}/bin:{os.environ['PATH']}")
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env=env)
            self.assertEqual(r.stderr, "")
            calls = Path(d, "calls").read_text().splitlines() if Path(d, "calls").exists() else []
            after = Path(d, "etc/kernel/cmdline").read_text() if Path(d, "etc/kernel/cmdline").exists() else None
            return (r.returncode, r.stdout.replace(d, "").splitlines(), calls, after,
                    Path(d, "etc/default/grub.d/bko-kho.cfg").exists())

    KHO_GRUB = "in-guest: step: kernel command line: kho=off (kexec handover's scratch area took most of RAM)"
    KHO_PBT = "in-guest: step: kernel command line: kho=off in /etc/kernel/cmdline too (proxmox-boot-tool's systemd-boot entries)"
    KHO_REBOOT = "in-guest: reboot first: kho=off, before ZFS's ARC runs the update short of kernel memory"

    def test_kho_off_reaches_proxmox_boot_tools_systemd_boot_entries(self):
        """proxmox9 boots through systemd-boot, whose entries proxmox-boot-tool writes from
        /etc/kernel/cmdline: GRUB's drop-in alone left KHO's scratch area reserved, and the guest
        was reset in the update's last step (GuestTest2 t2v-20261123T1729-550e).  The line gets
        kho=off, the ESPs are written again, and one reboot follows both changes."""
        rc, out, calls, after, cfg = self.run_kho()
        self.assertEqual((rc, out), (4, [self.KHO_GRUB, self.KHO_PBT, self.KHO_REBOOT]))
        self.assertEqual(calls, ["update-grub", "proxmox-boot-tool refresh"])
        self.assertEqual(after, "root=ZFS=rpool/ROOT/pve-1 boot=zfs console=ttyS0,115200n8 kho=off\n")
        self.assertTrue(cfg)
        self.assertRegex(VU.REBOOT_FIRST.search("\n".join(out))[1], "^kho=off, before ZFS")
        # the boot after: kho=off on the command line, nothing more to do
        rc, out, calls, again, cfg = self.run_kho(booted="root=ZFS=rpool/ROOT/pve-1 boot=zfs kho=off", grub_cfg=True, kernel_cmdline=after)
        self.assertEqual((rc, out, calls, again), (0, ["went on"], [], after))
        # an image that has GRUB's drop-in already (an earlier update's) and still boots with KHO
        rc, out, calls, after, cfg = self.run_kho(grub_cfg=True, kernel_cmdline="root=ZFS=rpool/ROOT/pve-1 boot=zfs  \n")
        self.assertEqual((rc, out), (4, [self.KHO_PBT, self.KHO_REBOOT]))
        self.assertEqual((calls, after), (["proxmox-boot-tool refresh"], "root=ZFS=rpool/ROOT/pve-1 boot=zfs kho=off\n"))
        # no newline at its end (GNU sed adds none, BSD sed one)
        self.assertEqual(self.run_kho(kernel_cmdline="root=/dev/x")[3].rstrip("\n"), "root=/dev/x kho=off")
        # both changed already and the boot still has no kho=off: no second reboot, no loop
        rc, out, calls, after, cfg = self.run_kho(grub_cfg=True, kernel_cmdline="root=ZFS=rpool/ROOT/pve-1 kho=off\n")
        self.assertEqual((rc, out, calls), (0, ["went on"], []))
        # a refresh that fails stops the update
        rc, out, calls, after, cfg = self.run_kho(refresh_rc=1)
        self.assertEqual((rc, out), (1, [self.KHO_GRUB, self.KHO_PBT]))
        # no ZFS: both changes, and the update goes on without a reboot first
        self.assertEqual(self.run_kho(zfs=False)[:2], (0, [self.KHO_GRUB, self.KHO_PBT, "went on"]))

    def test_kho_off_elsewhere_is_grubs_drop_in_alone(self):
        """A guest with no proxmox-boot-tool, or one whose ESPs it doesn't keep (no
        proxmox-boot-uuids: an LVM install), keeps GRUB's drop-in alone, as before; no
        /etc/kernel/cmdline is made or changed.  A kernel without KHO by default changes nothing."""
        line = "root=ZFS=rpool/ROOT/pve-1 boot=zfs console=ttyS0,115200n8\n"
        for kw in ({"pbt": False, "uuids": None, "kernel_cmdline": None}, {"pbt": False}, {"uuids": None}, {"uuids": ""},
                   {"kernel_cmdline": None}, {"kernel_cmdline": ""}):
            with self.subTest(**kw):
                rc, out, calls, after, cfg = self.run_kho(**kw)
                self.assertEqual((rc, out, calls, cfg), (4, [self.KHO_GRUB, self.KHO_REBOOT], ["update-grub"], True))
                self.assertEqual(after, kw.get("kernel_cmdline", line))
        rc, out, calls, after, cfg = self.run_kho(config=False)
        self.assertEqual((rc, out, calls, after, cfg), (0, ["went on"], [], line, False))
        # systemd-boot alone (no GRUB to configure): the tool's line still gets it
        rc, out, calls, after, cfg = self.run_kho(grub=False)
        self.assertEqual((rc, out, calls, cfg), (4, [self.KHO_PBT, self.KHO_REBOOT], ["proxmox-boot-tool refresh"], False))

    APT_JOBS_BLOCK = r"^( *)if \[ -d /run/systemd/system \]; then\n\1    systemctl mask --runtime --now packagekit\.service.*?\n\1fi\n"

    def run_apt_jobs(self, states):
        """Linux.apt's block that holds the guest's own apt jobs, with systemctl and sleep
        stand-ins: STATES are what `systemctl is-active apt-daily.service
        apt-daily-upgrade.service` prints at each ask (the last one again after them).
        Returns (stdout, systemctl's calls, sleeps)."""
        m = re.search(self.APT_JOBS_BLOCK, self.sections()["Linux.apt"], re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            Path(d, "run/systemd/system").mkdir(parents=True)
            Path(d, "states").write_text("".join(s.replace(" ", "\\n") + "\n" for s in states))
            block = textwrap.dedent(m[0]).replace("/run/systemd/system", d + "/run/systemd/system")
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                has() {{ return 1; }}
                sleep() {{ echo "$*" >>{d}/sleeps; }}
                systemctl() {{
                    echo "$*" >>{d}/calls
                    case "$1" in
                    is-active)
                        s=$(head -n 1 {d}/states)
                        [ "$(wc -l <{d}/states)" -gt 1 ] && tail -n +2 {d}/states >{d}/states.new && mv {d}/states.new {d}/states
                        printf "$s\\n"
                        case $s in active*) return 0 ;; *) return 3 ;; esac ;;
                    esac
                }}
                """) + block
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            read = lambda f: Path(d, f).read_text().splitlines() if Path(d, f).exists() else []
            return r.stdout.splitlines(), read("calls"), read("sleeps")

    def test_apt_jobs_running_are_waited_for_not_killed(self):
        """A boot's apt-daily.service (a oneshot the timer's catch-up starts at boot) that
        systemctl stop kills fails "with result 'signal'" (Main process exited,
        code=killed, status=15/TERM) in the guest's journal: ubuntu24-luks, GuestTest2
        t2v-20261208T0611-2f86, killed the second in-guest.sh started.  So the timers are
        stopped first, a run they started is waited for (5 s apart, 15 min at most), and
        only then are the services stopped: a no-op once they ended, or a queued start
        cancelled.  Nothing is printed and no step is taken."""
        timers = "stop apt-daily.timer apt-daily-upgrade.timer"
        ask = "is-active apt-daily.service apt-daily-upgrade.service"
        services = "stop apt-daily.service apt-daily-upgrade.service"
        mask = "mask --runtime --now packagekit.service"
        # nothing running: no wait
        self.assertEqual(self.run_apt_jobs(["inactive inactive"]), ([], [mask, timers, ask, services], []))
        self.assertEqual(self.run_apt_jobs(["failed inactive"]), ([], [mask, timers, ask, services], []))
        # apt-daily running (a oneshot is "activating" while it runs), then apt-daily-upgrade
        # after it (After=apt-daily.service): waited out, the services stopped only then
        out, calls, sleeps = self.run_apt_jobs(["activating inactive", "activating inactive",
                                                "inactive activating", "deactivating inactive",
                                                "inactive inactive"])
        self.assertEqual((out, calls, sleeps), ([], [mask, timers] + [ask] * 5 + [services], ["5"] * 4))
        # one still running after 15 min: stopped as before
        out, calls, sleeps = self.run_apt_jobs(["inactive active"])
        self.assertEqual((out, calls[:2], calls[-1], sleeps), ([], [mask, timers], services, ["5"] * 180))
        self.assertEqual(calls.count(ask), 180)
        apt = re.search(self.APT_JOBS_BLOCK, self.sections()["Linux.apt"], re.M | re.S)[0]
        self.assertNotRegex(apt, r"\bstep ")
        self.assertNotRegex(apt, r"systemctl stop [^\n]*timer[^\n]*\.service")

    WATCHDOG_BLOCK = r"^( *)if \[ -d /run/systemd/system \] && \[ -x /usr/sbin/watchdog-mux \].*?\n\1fi\n"

    def run_watchdog(self, mux=True, active=True, client=False, states=("inactive",), systemd=True):
        """Linux.apt's watchdog-mux block in a scratch root, with a systemctl stand-in:
        watchdog-mux.service is ACTIVE, has an HA CLIENT (its /run/watchdog-mux.active), and
        STATES are the watchdog devices' states once it is stopped.  Returns (stdout,
        systemctl's calls)."""
        m = re.search(self.WATCHDOG_BLOCK, self.sections()["Linux.apt"], re.M | re.S)
        self.assertIsNotNone(m)
        with tempfile.TemporaryDirectory() as d:
            for sub in ("run", "usr/sbin", "sys/class/watchdog"):
                Path(d, sub).mkdir(parents=True)
            if systemd:
                Path(d, "run/systemd/system").mkdir(parents=True)
            if mux:
                Path(d, "usr/sbin/watchdog-mux").write_text("#!/bin/sh\n")
                Path(d, "usr/sbin/watchdog-mux").chmod(0o755)
            if client:
                Path(d, "run/watchdog-mux.active").mkdir()
            for i, s in enumerate(states):
                Path(d, f"sys/class/watchdog/watchdog{i}").mkdir()
                Path(d, f"sys/class/watchdog/watchdog{i}/state").write_text(s + "\n")
            block = textwrap.dedent(m[0])
            for p in ("/run/systemd/system", "/usr/sbin/watchdog-mux", "/run/watchdog-mux.active", "/sys/class/watchdog/"):
                block = block.replace(p, d + p)
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                systemctl() {{
                    echo "$*" >>{d}/calls
                    case "$*" in "-q is-active watchdog-mux.service") return {0 if active else 3} ;; esac
                    echo "Created symlink"
                }}
                """) + block
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            calls = Path(d, "calls").read_text().splitlines() if Path(d, "calls").exists() else []
            return r.stdout.replace(d, "D").splitlines(), calls

    def test_proxmox_watchdog_mux_is_stopped_and_masked_for_the_update(self):
        """watchdog-mux arms softdog with a 10 s timeout on every Proxmox VE boot: a guest that
        stalls that long in an upgrade is reset with no console line (proxmox9, GuestTest2
        t2v-20261123T1729-550e).  With no HA client it is stopped, which disarms the watchdog,
        and masked in /run, so that pve-ha-manager's restarts don't start it again; nothing is
        printed, and no step: the reboot after the update starts it as ever."""
        asked = "-q is-active watchdog-mux.service"
        self.assertEqual(self.run_watchdog(), ([], [asked, "mask --runtime --now watchdog-mux.service"]))
        self.assertEqual(self.run_watchdog(states=())[0], [])
        # left alone: not Proxmox VE, not running, an HA client connected (stopping it then
        # would leave the watchdog armed and unfed), no systemd
        self.assertEqual(self.run_watchdog(mux=False), ([], []))
        self.assertEqual(self.run_watchdog(active=False), ([], [asked]))
        self.assertEqual(self.run_watchdog(client=True), ([], []))
        self.assertEqual(self.run_watchdog(systemd=False), ([], []))
        # a watchdog still armed afterwards is said, for the log of the reset that follows
        out, calls = self.run_watchdog(states=("inactive", "active"))
        self.assertEqual(out, ["in-guest: warning: D/sys/class/watchdog/watchdog1 is still armed after watchdog-mux was stopped"])
        apt = self.sections()["Linux.apt"]
        self.assertNotRegex(re.search(self.WATCHDOG_BLOCK, apt, re.M | re.S)[0], r"\bstep ")
        # after the reboot-first exit: the boot that runs the update is the one it is masked on
        self.assertLess(apt.index("exit 4"), apt.index("[ -x /usr/sbin/watchdog-mux ]"))

    # oi2610's pkg update when pkg.openindiana.org stalled (GuestTest2 t2v-20261118T2305-edbb):
    # a warning, "No updates available" and exit 4, as with nothing to update.
    IPS_STALL = textwrap.dedent("""\
        No updates available for this image.

        WARNING: Errors were encountered when attempting to retrieve package
        catalog information. Packages added to the affected publisher repositories since
        the last retrieval may not be available.

        Errors were encountered when attempting to contact repository for publisher 'openindiana.org'.

        Unable to contact valid package repository: https://pkg.openindiana.org/hipster/
        Encountered the following error(s):
          Framework stall:
        URL: 'https://pkg.openindiana.org/hipster' (happened 4 times)

        """)
    IPS_REFRESH_STALL = ("pkg: 0/1 catalogs successfully updated:\n\n"
                         "Unable to contact valid package repository: https://pkg.openindiana.org/hipster/\n"
                         "Encountered the following error(s):\n  Framework stall:\n"
                         "URL: 'https://pkg.openindiana.org/hipster' (happened 4 times)\n")

    def run_sunos(self, refresh, update):
        """The SunOS section with pkg a stand-in: REFRESH and UPDATE are [(exit status, output)],
        one per call, the last one repeated.  /tmp is a scratch folder, sleep does nothing.
        Returns (exit status, refreshes, updates, output); 0 is the section running to its end."""
        with tempfile.TemporaryDirectory() as d:
            for name, calls in (("refresh", refresh), ("update", update)):
                for i, (rc, out) in enumerate(calls):
                    Path(d, f"{name}.{i}.out").write_text(out)
                    Path(d, f"{name}.{i}.rc").write_text(str(rc))
                Path(d, f"{name}.last").write_text(str(len(calls) - 1))
            body = self.sections()["SunOS"].replace("/tmp/", f"{d}/")
            script = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                sleep() {{ :; }}
                beadm() {{ :; }}
                zfs() {{ case "$*" in *" name /") echo rpool/ROOT/oi ;; *" origin "*) echo - ;; *" snapshot "*) ;; *) return 2 ;; esac; }}
                pkg() {{
                    case $1 in set-property) return 0 ;; refresh) [ "$2" = --full ] || return 2 ;; update) ;; *) return 2 ;; esac
                    n=$(cat {d}/$1.count 2>/dev/null || echo 0); echo $((n + 1)) >{d}/$1.count
                    last=$(cat {d}/$1.last); [ "$n" -le "$last" ] || n=$last
                    cat {d}/$1.$n.out; return $(cat {d}/$1.$n.rc)
                }}
                """) + textwrap.dedent(body) + "\necho end\n"
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
            count = [int(Path(d, f"{n}.count").read_text()) if Path(d, f"{n}.count").exists() else 0
                     for n in ("refresh", "update")]
            left = {f for f in os.listdir(d) if f.startswith("bko-")}
            if r.returncode == 0:
                self.assertEqual(left, set(), "the section leaves its files behind")
        self.assertEqual(r.returncode == 0, r.stdout.rstrip().endswith("end"), r.stdout + r.stderr)
        return r.returncode, count[0], count[1], r.stdout

    def test_sunos_nothing_to_update_is_no_failure(self):
        for rc, out in ((4, "No updates available for this image.\n"), (0, "Packages to update: 3\n")):
            with self.subTest(rc=rc):
                got = self.run_sunos([(0, "")], [(rc, out)])
                self.assertEqual(got[:3], (0, 1, 1), got[3])
                self.assertIn(out.strip(), got[3])

    def test_sunos_unreachable_repository_fails(self):
        """A publisher's repository pkg can't reach: pkg update's exit 4 then is no "nothing to
        update" (t2v-20261118T2305-edbb oi2610, never updated yet "updated")."""
        # refresh can't reach it, ever: 10 tries, then a failure whose tail is a known flake
        rc, nr, nu, out = self.run_sunos([(1, self.IPS_REFRESH_STALL)], [(4, "No updates available for this image.\n")])
        self.assertEqual((rc, nr, nu), (1, 10, 0), out)
        self.assertIn("in-guest: a publisher's repository can't be reached", out)
        flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
        sys.path.insert(0, str(T2))
        self.addCleanup(sys.path.remove, str(T2))
        from t2lib import guest_judge as J
        self.assertIsNotNone(J.match_flake("oi2610", out.rstrip().splitlines()[-8:], flakes), out)
        # refresh says nothing's wrong yet exits 0 with the warning: as bad
        rc, nr, nu, out = self.run_sunos([(0, self.IPS_REFRESH_STALL)], [(4, "")])
        self.assertEqual((rc, nr, nu), (1, 10, 0), out)
        # refresh fine, pkg update's own refresh stalls: exit 4 and the warning, always
        rc, nr, nu, out = self.run_sunos([(0, "")], [(4, self.IPS_STALL)])
        self.assertEqual((rc, nr, nu), (1, 10, 10), out)
        self.assertNotIn("in-guest: updated", out)
        # ... twice, then it gets through: updated
        rc, nr, nu, out = self.run_sunos([(1, self.IPS_REFRESH_STALL), (0, "")],
                                         [(4, self.IPS_STALL), (4, self.IPS_STALL), (0, "Packages to update: 3\n")])
        self.assertEqual((rc, nr, nu), (0, 4, 3), out)
        # updated from the old catalog (0 and the warning): fails at once, not tried again
        rc, nr, nu, out = self.run_sunos([(0, "")], [(0, "Packages to update: 3\n" + self.IPS_STALL)])
        self.assertEqual((rc, nr, nu), (1, 1, 1), out)
        self.assertIn("in-guest: pkg update couldn't reach a publisher's repository", out)
        # any other failure: at once
        rc, nr, nu, out = self.run_sunos([(0, "")], [(1, "pkg: no solution was found\n")])
        self.assertEqual((rc, nr, nu), (1, 1, 1), out)
        self.assertIn("in-guest: pkg update failed (1)", out)

    def test_sunos_tries_tried_again_are_one_line_each(self):
        """A pkg refresh or pkg update that couldn't reach a publisher's repository, tried again,
        is one line with its first line that says so (accepted for the ips guests); its own lines
        never reach the log (oi2610's pkg update printed its whole "Framework stall" each try).
        The try that worked is printed alone, the last that failed whole."""
        rc, nr, nu, out = self.run_sunos([(0, "")], [(4, self.IPS_STALL), (4, self.IPS_STALL), (0, "Packages to update: 3\n")])
        self.assertEqual((rc, nr, nu), (0, 3, 3), out)
        why = "WARNING: Errors were encountered when attempting to retrieve package"
        lines = out.splitlines()
        self.assertEqual(lines, [f"in-guest: pkg update couldn't reach a publisher's repository (try {i} of 10): {why}" for i in (1, 2)]
                         + ["Packages to update: 3", "end"])
        self.assertEqual(self.unknown_lines("ips", lines[:2]), [])
        rc, nr, nu, out = self.run_sunos([(1, self.IPS_REFRESH_STALL), (0, self.IPS_REFRESH_STALL), (0, "")],
                                         [(4, "No updates available for this image.\n")])
        self.assertEqual((rc, nr, nu), (0, 3, 1), out)
        lines = out.splitlines()
        why = "Unable to contact valid package repository: https://pkg.openindiana.org/hipster/"
        self.assertEqual(lines, [f"in-guest: pkg refresh --full failed (try 1 of 10): {why}",
                                 f"in-guest: pkg refresh --full couldn't reach a publisher's repository (try 2 of 10): {why}",
                                 "No updates available for this image.", "end"])
        self.assertEqual(self.unknown_lines("ips", lines[:2]), [])
        # one that never gets through: 9 lines, then the 10th try whole
        rc, nr, nu, out = self.run_sunos([(0, "")], [(4, self.IPS_STALL)])
        self.assertEqual((rc, nr, nu), (1, 10, 10), out)
        self.assertEqual(sum(x.startswith("in-guest: pkg update couldn't reach") for x in out.splitlines()), 9, out)
        self.assertTrue(out.endswith(self.IPS_STALL + "in-guest: a publisher's repository can't be reached\n"), out)

    def test_sunos_full_disk_fails_at_once(self):
        """A full disk is no network problem (oi2610, t2v-20261225T0654-dcbb: 10 tries of pkg
        refresh, then "a publisher's repository can't be reached"): the output whole, then what is
        wrong, with no other try, and no known flake that would run the update again."""
        enospc = ('Traceback (most recent call last):\n  File "/usr/bin/pkg", line 5794, in handle_errors\n'
                  "OSError: [Errno 28] No space left on device\n")
        flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
        sys.path.insert(0, str(T2))
        self.addCleanup(sys.path.remove, str(T2))
        from t2lib import guest_judge as J
        ok = (0, "")
        for what, refresh, update, want in (
                ("pkg refresh --full", [(1, enospc)], [ok], (1, 1, 0)),
                ("pkg refresh --full", [(0, enospc)], [ok], (1, 1, 0)),
                # with a stall in the same output too: still the disk
                ("pkg refresh --full", [(1, self.IPS_REFRESH_STALL + enospc)], [ok], (1, 1, 0)),
                ("pkg refresh --full", [(1, self.IPS_REFRESH_STALL), (1, enospc)], [ok], (1, 2, 0)),
                ("pkg update", [ok], [(1, enospc)], (1, 1, 1)),
                ("pkg update", [ok], [(4, self.IPS_STALL + enospc)], (1, 1, 1)),
                ("pkg update", [ok], [(0, enospc)], (1, 1, 1))):
            with self.subTest(what=what, refresh=refresh, update=update):
                rc, nr, nu, out = self.run_sunos(refresh, update)
                self.assertEqual((rc, nr, nu), want, out)
                self.assertTrue(out.endswith(enospc + f"in-guest: {what} failed: the guest's disk is full\n"), out)
                self.assertNotIn("can't be reached", out)
                self.assertIsNone(J.match_flake("oi2610", out.rstrip().splitlines()[-3:], flakes), out)

    def run_redox(self, fails):
        """The Redox section under a stub pkg whose update times out FAILS times: (exit status,
        output, how many times it ran)."""
        with tempfile.TemporaryDirectory() as d:
            code = textwrap.dedent(f"""\
                say() {{ echo "in-guest: $*"; }}
                sleep() {{ :; }}
                pkg() {{
                    c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
                    echo "Downloading kernel ($((c + 1)))"
                    if [ "$c" -lt {fails} ]; then echo "Download error: https://static.redox-os.org/pkg/x86_64-unknown-redox/kernel.pkgar: operation timed out"; return 0; fi
                    echo "Installed kernel"
                }}
                (
                """) + textwrap.dedent(self.sections()["Redox"]).replace("/tmp/", f"{d}/") + '); echo "rc=$?"\n'
            r = subprocess.run(["sh", "-c", code], capture_output=True, text=True)
            n = int(Path(d, "count").read_text())
            if r.stdout.endswith("rc=0\n"):
                self.assertEqual(os.listdir(d), ["count"], "the section leaves its files behind")
        return int(re.search(r"rc=(\d+)", r.stdout)[1]), r.stdout, n

    def test_redox_tries_tried_again_are_one_line_each(self):
        """Redox's pkg update, again while a download times out: a timed-out try is one line, the
        line that says so, and the try that worked is printed alone; the 5th timeout whole."""
        why = "Download error: https://static.redox-os.org/pkg/x86_64-unknown-redox/kernel.pkgar: operation timed out"
        rc, out, n = self.run_redox(2)
        self.assertEqual((rc, n), (0, 3), out)
        self.assertEqual(out.splitlines(), [f"in-guest: a download timed out: again in 20 s ({i} of 4): {why}" for i in (1, 2)]
                         + ["Downloading kernel (3)", "Installed kernel", "rc=0"])
        rc, out, n = self.run_redox(99)
        self.assertEqual((rc, n), (1, 5), out)
        self.assertEqual(out.splitlines()[4:], ["Downloading kernel (5)", why, "in-guest: pkg's downloads timed out 5 times", "rc=1"])

    def test_linux_common_holds_no_package_manager(self):
        """Linux.common names a package manager only in what picks its code (an if, elif or for
        line and its continuations, or the f= file one tests), never in that code."""
        prev = ""
        for line in self.sections()["Linux.common"].splitlines():
            code = line.strip()
            test = code.startswith(("if ", "elif ", "for ", "f=")) or prev.endswith(("&&", "\\", "||"))
            if not code.startswith("#") and not test:
                for word in ("apt-get", "dnf", "pacman", "zypper", "xbps", "moss", "emerge"):
                    self.assertNotIn(word, code)
            prev = code

    def chunks(self):
        """[(section, [lines], first, last)]: each stretch of the file one section holds (0-based)."""
        out, cur = [], None
        for i, line in enumerate(self.TEXT.splitlines()):
            m = re.match(r"\s*# t2-section: (\S+)\s*$", line)
            if m:
                cur = m[1]
                out.append([cur, [], i + 1, i])
            elif cur:
                out[-1][1].append(line)
                out[-1][3] = i
        return [tuple(c) for c in out if c[1]]

    def test_early_sections_end_the_script(self):
        """The guests of the sections before Linux.common key none of what comes after them: each
        such section's code ends in exit 0, so none of them falls through into it."""
        for sec, body, a, b in self.chunks():
            if sec in ("NixOS", "Guix", "Linux.portage", "Linux.slackpkg", "Linux.abroot", "Linux.steamos", "Linux.snapcore", "Linux.sysupdate"):
                code = [l.strip() for l in body if l.strip() and not l.lstrip().startswith("#")]
                if code:
                    self.assertEqual(code[-1], "exit 0", f"{sec} at line {a + 1}")

    def test_sections_hold_bodies_only(self):
        """Soundness of the section keys: a guest's own section holds only code its guests alone
        run.  So each stretch of one (a run of Linux.* stretches, for Linux.common) parses alone,
        and sits between what picks it (a then, do, else or case pattern line) and that test's
        end (fi, elif, else, done, ;;): the tests are the prologue's, or Linux.common's."""
        lines = self.TEXT.splitlines()

        def code(i):
            return "" if lines[i].lstrip().startswith("#") else re.sub(r"\s+#[^'\"]*$", "", lines[i]).strip()

        def near(i, step):
            while 0 <= i < len(lines):
                if code(i):
                    return code(i)
                i += step
            return ""

        def runs():
            out, lin = [], []
            for sec, body, a, b in self.chunks():
                if sec == "prologue":
                    continue
                out.append((sec, list(body), a, b))
                if not sec.startswith("Linux."):
                    continue
                if lin and lin[-1][3] + 1 == a - 1:         # the next stretch, after its marker
                    lin[-1] = ("Linux.*", lin[-1][1] + body, lin[-1][2], b)
                else:
                    lin.append(("Linux.*", list(body), a, b))
            return out + lin

        for sec, body, a, b in runs():
            if sec == "Linux.common" or not any(code(i) for i in range(a, b + 1)):
                continue
            text = "\n".join(body) + "\n"
            r = subprocess.run(["sh", "-n"], input=text, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{sec} at line {a + 1} doesn't parse alone: {r.stderr.strip()}")
            before, after = near(a - 1, -1), near(b + 1, 1)
            self.assertTrue(re.search(r"(\bthen|\bdo|^else|^[^()\s]+\))$", before), f"{sec} at line {a + 1}: after {before!r}")
            self.assertTrue(re.match(r"(fi|elif|else|done|esac)\b|;;", after), f"{sec} at line {a + 1}: before {after!r}")

    def test_what_is_not_a_fix_is_no_step(self):
        for text in ('"updated"', "NILFS: $((", "no packages at", "is the one installed", "holds NetBSD", "$(uname -srm)",
                     "base system: current", "base system: rebuilding"):
            for line in self.TEXT.splitlines():
                if text in line and line.lstrip().startswith("step "):
                    self.fail(line)

    def test_the_silent_fixes_are_guarded_steps(self):
        t = self.TEXT
        self.assertIn('if ! grep -qF "\\"nixpkgs=$url\\"" /etc/nixos/configuration.nix; then', t)
        self.assertIn("if apt-mark showhold | grep -qx snapd; then", t)
        self.assertIn('if [ -z "$(ls /etc/openssl/certs)" ]; then', t)
        self.assertIn('if [ "$repo" != "$pkgs" ]; then', self.sections()["NetBSD"])
        self.assertIn("if cmp -s /usr/pkg/etc/sysupgrade.conf.new /usr/pkg/etc/sysupgrade.conf; then", t)
        self.assertIn("[ \"$(systemctl show -p LoadState --value 'xfs_healer@-.service' 2>/dev/null)\" = loaded ]; then",
                      self.sections()["Linux.apt"])
        pac = self.sections()["Linux.pacman"]
        self.assertIn("if has pacman-mirrors && grep -qs '^ID=\"*manjaro' /etc/os-release; then", pac)
        self.assertIn('if [ -n "$why" ]; then', pac)

    def test_netbsd_postinstall_fixes_rc_d(self):
        """A netbsd-11 daily's new /etc/rc.d/network failed postinstall's rc check, and with it
        sysupgrade (t2v-20261117T1639-dc6b), as its new /etc/defaults/rc.conf did the defaults
        check (t2v-20261227T2020-69ee): sysupgrade.conf has postinstall fix both as well."""
        m = re.search(r'^POSTINSTALL_AUTOFIX="([^"]*)"$', self.sections()["NetBSD"], re.M)
        self.assertIsNotNone(m)
        self.assertEqual(set(m[1].split()), {"obsolete", "mtree", "opensslcertsrehash", "rc", "defaults"})

    PKGS = "https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/amd64/11.1/All"
    OLD = "https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/amd64/11.0/All"

    def run_pkgin_repo(self, repo, answers):
        """NetBSD's pkgin repository block under a stub ftp.  REPO: repositories.conf's text;
        ANSWERS: what each ftp says in turn, (exit status, stderr), the last one again when they
        run out.  sleep does nothing.  (exit status, output, ftp's arguments, the file after)"""
        d = Path(tempfile.mkdtemp(prefix="t2-pkgin-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "repositories.conf").write_text(repo)
        for i, (rc, text) in enumerate(answers):
            (d / f"ftp{i}").write_text(f"{rc}\n{text}\n")
        (d / "bin" / "ftp").write_text(f"""#!/bin/sh
echo "$*" >>{d}/calls
i=$(($(wc -l <{d}/calls) - 1)); [ -f {d}/ftp$i ] || i={len(answers) - 1}
sed 1d {d}/ftp$i >&2; exit $(head -n1 {d}/ftp$i)
""")
        (d / "bin" / "ftp").chmod(0o755)
        for name in ("cat", "sed", "head", "wc"):
            os.symlink(shutil.which(name), d / "bin" / name)
        m = re.search(r'^( *)repo=\$\(cat /usr/pkg/etc/pkgin/repositories.conf.*?^\1fi\n', self.sections()["NetBSD"],
                      re.M | re.S)
        self.assertIsNotNone(m)
        block = textwrap.dedent(m[0]).replace("/usr/pkg/etc/pkgin/repositories.conf", f"{d}/repositories.conf")
        code = (f'pkgs={self.PKGS}\nsay() {{ echo "in-guest: $*"; }}\nstep() {{ echo "in-guest: step: $*"; }}\n'
                'sleep() { :; }\n' + block + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return r.returncode, r.stdout + r.stderr, calls, (d / "repositories.conf").read_text()

    def test_netbsd_pkgin_moves_to_the_release_when_its_summary_downloads(self):
        rc, out, calls, conf = self.run_pkgin_repo(self.OLD + "\n", [(0, "")])
        self.assertEqual((rc, conf), (0, self.PKGS + "\n"), out)
        self.assertEqual(calls, [f"-V -o /dev/null {self.PKGS}/pkg_summary.bz2"])
        self.assertEqual(out, f"in-guest: step: pkgin's repository is {self.PKGS}\nfell-through\n")

    def test_netbsd_pkgin_on_the_release_asks_nothing(self):
        """t2v-20261118T0942-226e (choubox): a guest already on 11.1's repository probed it, the
        probe failed once, and the update said "no packages" for a repository it was using."""
        rc, out, calls, conf = self.run_pkgin_repo(self.PKGS + "\n", [(1, "ftp: never")])
        self.assertEqual((rc, out, calls, conf), (0, "fell-through\n", [], self.PKGS + "\n"))

    def test_netbsd_pkgin_stays_when_the_release_has_no_packages_yet(self):
        rc, out, calls, conf = self.run_pkgin_repo(self.OLD + "\n", [(1, "ftp: Error retrieving file `404 Not Found'")])
        self.assertEqual((rc, conf, len(calls)), (0, self.OLD + "\n", 1), out)
        self.assertEqual(out, f"in-guest: no packages at {self.PKGS} yet: pkgin stays on {self.OLD}\nfell-through\n")

    def test_netbsd_pkgin_probe_that_fails_otherwise_is_tried_again(self):
        flake = (1, "ftp: Can't connect to `151.101.2.132:443': Connection refused")
        rc, out, calls, conf = self.run_pkgin_repo(self.OLD + "\n", [flake, (0, "")])
        self.assertEqual((rc, conf, len(calls)), (0, self.PKGS + "\n", 2), out)
        self.assertIn("step: pkgin's repository is", out)
        rc, out, calls, conf = self.run_pkgin_repo(self.OLD + "\n", [flake])
        self.assertEqual((rc, conf, len(calls)), (0, self.OLD + "\n", 3), out)
        self.assertEqual(out, f"in-guest: {self.PKGS}/pkg_summary.bz2 didn't download ({flake[1]}): "
                              f"pkgin stays on {self.OLD}\nfell-through\n")

    DAILY = "https://nycdn.netbsd.org/pub/NetBSD-daily/netbsd-11/latest/amd64"

    def run_daily_sums(self, answers):
        """NetBSD's fetch of the daily's SHA512 files under a stub ftp.  ANSWERS: what each ftp
        says in turn, (exit status, stderr), the last one again when they run out; one that
        succeeds writes "sum of URL" to its -o file.  sleep does nothing; /var/db is a scratch
        folder.  (exit status, output, ftp's URLs, the files left in /var/db {name: text})"""
        d = Path(tempfile.mkdtemp(prefix="t2-daily-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "db").mkdir()
        for i, (rc, text) in enumerate(answers):
            (d / f"ftp{i}").write_text(f"{rc}\n{text}\n")
        (d / "bin" / "ftp").write_text(f"""#!/bin/sh
[ "$1" = -V ] && [ "$2" = -o ] || exit 99
echo "$4" >>{d}/calls
i=$(($(wc -l <{d}/calls) - 1)); [ -f {d}/ftp$i ] || i={len(answers) - 1}
rc=$(head -n1 {d}/ftp$i)
[ "$rc" = 0 ] && echo "sum of $4" >"$3"
sed 1d {d}/ftp$i >&2; exit $rc
""")
        (d / "bin" / "ftp").chmod(0o755)
        for name in ("cat", "sed", "head", "wc", "rm"):
            os.symlink(shutil.which(name), d / "bin" / name)
        m = re.search(r'^( *)sums=/var/db/bko-netbsd-daily\.sha512\n.*?^\1rm -f \$sums\.sets \$sums\.kernel\n',
                      self.sections()["NetBSD"], re.M | re.S)
        self.assertIsNotNone(m)
        block = textwrap.dedent(m[0]).replace("/var/db/", f"{d}/db/")
        code = (f'releasedir={self.DAILY}\nsay() {{ echo "in-guest: $*"; }}\nstep() {{ echo "in-guest: step: $*"; }}\n'
                'sleep() { :; }\n' + block + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        left = {p.name: p.read_text() for p in (d / "db").iterdir()}
        return r.returncode, r.stdout + r.stderr, calls, left

    def test_netbsd_daily_sums_download(self):
        rc, out, calls, left = self.run_daily_sums([(0, "")])
        sets, kernel = f"{self.DAILY}/binary/sets/SHA512", f"{self.DAILY}/binary/kernel/SHA512"
        self.assertEqual((rc, out, calls), (0, "fell-through\n", [sets, kernel]))
        self.assertEqual(left, {"bko-netbsd-daily.sha512.new": f"sum of {sets}\nsum of {kernel}\n"})

    def test_netbsd_daily_sums_failure_is_tried_again_and_said(self):
        """t2v-20261209T0015-4bb8 (clementi): both attempts of netbsd11's update ended here, within
        seconds, exit 1 with nothing said: ftp's output went to /dev/null and one try was all."""
        flake = (1, "ftp: Error retrieving file `503 Service Unavailable'")
        rc, out, calls, left = self.run_daily_sums([(0, ""), flake, (0, "")])
        self.assertEqual((rc, out, len(calls)), (0, "fell-through\n", 3))
        self.assertEqual(set(left), {"bko-netbsd-daily.sha512.new"})
        rc, out, calls, left = self.run_daily_sums([flake])
        sets = f"{self.DAILY}/binary/sets/SHA512"
        self.assertEqual((rc, left), (1, {}), out)
        self.assertEqual(calls, [sets] * 5)
        self.assertEqual(out, f"in-guest: {sets} didn't download ({flake[1]})\n")

    def run_mirrors(self, statuses, os_id="manjaro", mirrors=True, fasttrack_rc=0):
        """Linux.pacman's Manjaro mirror block under a stub pacman-mirrors.  STATUSES: what each
        `--status` says in turn, (exit status, text), the last one again when they run out;
        --fasttrack writes "new" to the list and exits FASTTRACK_RC.  sleep does nothing; /run and
        /etc are scratch folders.  (exit status, output, pacman-mirrors calls, the list after,
        what is left in /run)"""
        d = Path(tempfile.mkdtemp(prefix="t2-mirrors-"))
        self.addCleanup(shutil.rmtree, d, True)
        for sub in ("bin", "run", "etc"):
            (d / sub).mkdir()
        (d / "etc" / "mirrorlist").write_text("old\n")
        (d / "etc" / "os-release").write_text(f"NAME=x\nID={os_id}\nID_LIKE=arch\n")
        for i, (rc, text) in enumerate(statuses):
            (d / f"status{i}").write_text(f"{rc}\n{text}\n")
        if mirrors:
            (d / "bin" / "pacman-mirrors").write_text(f"""#!/bin/sh
echo "$*" >>{d}/calls
case "$1" in
--status)
    i=$(($(grep -c status {d}/calls) - 1)); [ -f {d}/status$i ] || i={len(statuses) - 1}
    sed 1d {d}/status$i; exit $(head -n1 {d}/status$i) ;;
--fasttrack) echo new >{d}/etc/mirrorlist; echo "Writing mirror list"; exit {fasttrack_rc} ;;
esac
""")
            (d / "bin" / "pacman-mirrors").chmod(0o755)
        for name in ("cp", "rm", "grep", "sed", "head"):
            os.symlink(shutil.which(name), d / "bin" / name)
        m = re.search(r"^( *)if has pacman-mirrors .*?^\1fi\n", self.sections()["Linux.pacman"], re.M | re.S)
        self.assertIsNotNone(m)
        block = (textwrap.dedent(m[0]).replace("/etc/pacman.d/mirrorlist", f"{d}/etc/mirrorlist")
                 .replace("/etc/os-release", f"{d}/etc/os-release").replace("/run/", f"{d}/run/"))
        code = ('has() { command -v "$1" >/dev/null 2>&1; }\nsay() { echo "in-guest: $*"; }\n'
                'step() { echo "in-guest: step: $*"; }\nsleep() { :; }\n' + block + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        out = (r.stdout + r.stderr).replace(str(d), "D")
        return r.returncode, out, calls, (d / "etc" / "mirrorlist").read_text(), sorted(os.listdir(d / "run"))

    def test_manjaro_mirrors_ranked_again_when_stale(self):
        """manjaro (built 2026-08-25): its first mirrors stopped syncing in June, so pacman -Sy
        read June's databases, updated nothing and downgraded archlinux-keyring (2026-11-17)."""
        for rc, text, why in ((4, "Mirror #1 -- 00:00 X https://m/", "its first mirror was behind"),
                              (5, "Mirror #3 https://m/ does not exist", "it named a mirror Manjaro no longer has"),
                              (1, " MIRRORLIST ERROR ", "it had no mirror pacman-mirrors could read")):
            with self.subTest(rc=rc):
                got, out, calls, lst, left = self.run_mirrors([(rc, text), (0, "Mirror #1 OK 00:05 Y https://n/")])
                self.assertEqual(got, 0, out)
                self.assertEqual(out.splitlines(), [
                    f"in-guest: step: mirrors: D/etc/mirrorlist ranked again by pacman-mirrors --fasttrack 5 ({why})",
                    "fell-through"])
                self.assertEqual(calls, ["--status", "--fasttrack 5", "--status"])
                self.assertEqual((lst, left), ("new\n", []))

    def test_manjaro_mirrors_up_to_date_are_left_alone(self):
        for kw in ({"statuses": [(0, "Mirror #1 OK 00:05 Y https://n/")]},
                   {"statuses": [(4, "behind")], "os_id": '"biglinux"'},
                   {"statuses": [(4, "behind")], "os_id": "arch"},
                   {"statuses": [(4, "behind")], "mirrors": False}):
            with self.subTest(**kw):
                rc, out, calls, lst, left = self.run_mirrors(**kw)
                self.assertEqual((rc, out, lst, left), (0, "fell-through\n", "old\n", []))
                self.assertFalse([c for c in calls if c != "--status"], calls)

    def test_manjaro_status_that_does_not_download_is_tried_again_then_left(self):
        fail = (1, "Downloading status failed!\nPlease check you network connection ...")
        rc, out, calls, lst, left = self.run_mirrors([fail, fail, (0, "Mirror #1 OK")])
        self.assertEqual((rc, lst, left, calls), (0, "old\n", [], ["--status"] * 3), out)
        self.assertEqual(out.count("didn't download: again in 30 s"), 2, out)
        self.assertNotIn("step:", out)
        rc, out, calls, lst, left = self.run_mirrors([fail])
        self.assertEqual((rc, lst, left, calls), (0, "old\n", [], ["--status"] * 11), out)
        self.assertTrue(out.endswith("in-guest: Manjaro's mirror status didn't download: D/etc/mirrorlist stays as it is\n"
                                     "fell-through\n"), out)
        self.assertNotIn("step:", out)

    def test_manjaro_new_list_that_will_not_come_right_fails_with_the_old_one_back(self):
        for kw in ({"statuses": [(4, "behind")]}, {"statuses": [(4, "behind"), (0, "OK")], "fasttrack_rc": 1},
                   {"statuses": [(4, "behind"), (1, "Downloading status failed!")]}):
            with self.subTest(**kw):
                rc, out, calls, lst, left = self.run_mirrors(**kw)
                self.assertEqual((rc, lst, left), (1, "old\n", []), out)
                self.assertNotIn("fell-through", out)
                self.assertNotIn("step:", out)
                self.assertEqual(calls.count("--fasttrack 5"), 11, calls)
                self.assertIn("gave no list whose first mirror is up to date: D/etc/mirrorlist is as it was", out)

    def test_manjaro_new_list_that_comes_right_on_a_later_try(self):
        rc, out, calls, lst, left = self.run_mirrors([(4, "behind"), (4, "behind"), (0, "OK")])
        self.assertEqual((rc, lst, left), (0, "new\n", []), out)
        self.assertEqual(calls, ["--status", "--fasttrack 5", "--status", "--fasttrack 5", "--status"])
        self.assertIn("gave no up-to-date list: again in 30 s (1 of 10)", out)
        self.assertIn("in-guest: step: mirrors: D/etc/mirrorlist ranked again", out)

    def test_manjaro_status_that_fails_otherwise_fails_the_update(self):
        rc, out, calls, lst, left = self.run_mirrors([(2, "Traceback (most recent call last):")])
        self.assertEqual((rc, lst, calls), (1, "old\n", ["--status"]), out)
        self.assertIn("in-guest: pacman-mirrors --status exited 2", out)

    PPD = "-Qq power-profiles-daemon-biglinux"   # asked on every pacman guest

    def run_keyrings(self, keyrings, newer, x11=False, si=None, rdd_rc=0, rc=0, installed=()):
        """Linux.pacman's -Sy, keyring and -Su lines under a stub pacman whose -Qqu names those
        of its arguments in NEWER (with none, every upgrade), and a fetched() that just runs.
        X11: plasma-x11-session is installed (-Qq); SI: what -Si plasma-workspace prints (None:
        "was not found", exit 1); -Rdd exits RDD_RC; INSTALLED: more packages -Qq finds, a pair
        (asked, printed) where another package provides it.  The block must exit RC.  The pacman
        calls, less PPD's when nothing of it is installed."""
        d = Path(tempfile.mkdtemp(prefix="t2-keyrings-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        if si is not None:
            (d / "si").write_text(si)
        qq = "".join(f'    [ "$2" = {a} ] && {{ echo {b}; exit 0; }}\n'
                     for a, b in (i if isinstance(i, tuple) else (i, i) for i in installed))
        (d / "bin" / "pacman").write_text(f"""#!/bin/sh
echo "$*" >>{d}/calls
case $1 in
-Qqu)
    shift; [ $# -gt 0 ] || {{ echo everything; exit 0; }}
    r=1
    for p; do case " {" ".join(newer)} " in *" $p "*) echo $p; r=0 ;; esac; done
    exit $r ;;
-Qq)
    [ "$2" = plasma-x11-session ] && [ {int(x11)} = 1 ] && {{ echo $2; exit 0; }}
{qq}    echo "error: package '$2' was not found" >&2; exit 1 ;;
-Si)
    [ "$LC_ALL" = C ] || {{ echo "Em conflito com : plasma-x11-session"; exit 0; }}
    [ -f {d}/si ] && {{ cat {d}/si; exit 0; }}
    echo "error: package '$2' was not found" >&2; exit 1 ;;
-Rdd)
    echo "removing $3..."; exit {rdd_rc} ;;
esac
""")
        (d / "bin" / "pacman").chmod(0o755)
        for name in ("awk", "cat"):
            os.symlink(shutil.which(name), d / "bin" / name)
        sec = self.sections()["Linux.pacman"]
        start = sec.index("        fetched pacman -Sy --noconfirm || exit 1")
        end = sec.index("|| exit 1\n", sec.index("fetched pacman -Su --noconfirm", start)) + len("|| exit 1\n")
        # A meminfo of its own: the Mac running the self-test has no /proc.
        (d / "meminfo").write_text("MemTotal:        6000000 kB\nMemAvailable:    5000000 kB\n")
        code = (f'keyrings="{" ".join(keyrings)}"\nfetched() {{ "$@"; }}\nhas() {{ return 1; }}\n'
                + textwrap.dedent(sec[start:end]).replace("/proc/meminfo", str(d / "meminfo")) + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        self.assertEqual((r.returncode, "fell-through" in r.stdout.splitlines()), (rc, rc == 0), r.stdout + r.stderr)
        self.assertEqual(r.stderr, "")
        # (less the downloads' sizing, -Sup: test_big_downloads_go_to_a_tmpfs_when_the_cache_has_no_room's)
        return [c for c in (d / "calls").read_text().splitlines()
                if not c.startswith("-Sup ") and (installed or c != self.PPD)]

    X11 = "-Qq plasma-x11-session"

    def run_cache(self, sizes, room_kib, avail_kib):
        """Linux.pacman from the downloads' sizing to the upgrade's end, under a stub pacman whose
        -Sup prints SIZES (bytes; None: it fails), a df whose cache file system has ROOM_KIB free
        and a meminfo with AVAIL_KIB available; mkdir, mount and umount only log.  (calls, stdout)."""
        d = Path(tempfile.mkdtemp(prefix="t2-pkgcache-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        sup = "exit 1" if sizes is None else "".join(f"echo {s}; " for s in sizes) + "exit 0"
        stubs = {"pacman": f'echo "pacman $*" >>{d}/calls\n'
                           f'case $1 in -Sup) echo ":: Replace foo with extra/bar? [Y/n]"; {sup} ;; esac\n',
                 "pacman-conf": "echo /var/cache/pacman/pkg/\n",
                 "df": f'echo "df $*" >>{d}/calls\necho "Filesystem 1024-blocks Used Available Capacity Mounted on"\n'
                       f'echo "/dev/mapper/root 14661632 10703220 {room_kib} 76% /"\n'}
        for name in ("mkdir", "mount", "umount"):
            stubs[name] = f'echo "{name} $*" >>{d}/calls\n'
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body)
            (d / "bin" / name).chmod(0o755)
        os.symlink(shutil.which("awk"), d / "bin" / "awk")
        (d / "meminfo").write_text(f"MemTotal:        6000000 kB\nMemAvailable:    {avail_kib} kB\n")
        sec = self.sections()["Linux.pacman"]
        start = sec.index("        pkgcache=\n")
        end = sec.index("\n", sec.index('[ -z "$pkgcache" ] || umount', start)) + 1
        code = ('up=\nfetched() { "$@"; }\nhas() { return 1; }\nsay() { echo "in-guest: $*"; }\n'
                'step() { echo "in-guest: step: $*"; }\n' + textwrap.dedent(sec[start:end]).replace("/proc/meminfo", str(d / "meminfo"))
                + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout + r.stderr)
        self.assertIn("fell-through", r.stdout.splitlines())
        return (d / "calls").read_text().splitlines(), r.stdout

    def test_big_downloads_go_to_a_tmpfs_when_the_cache_has_no_room(self):
        """pacman keeps what it fetched until the transaction ends, on the file system it unpacks
        to: omarchy's 14 GiB btrfs (3487852 KiB free) took 2026-12-08's 2607.30 MiB download and
        then failed, "could not extract /usr/bin/qemu-x86_64-static (Write failed)", both attempts
        (GuestTest2 t2v-20261208T0611-2f86, czerny).  Downloads that would leave under 2 GiB free
        go to a tmpfs when RAM holds them with 1.5 GiB to spare; else they stay, with a warning."""
        sup = "pacman -Sup --noconfirm --print-format %s"
        df = "df -Pk /var/cache/pacman/pkg"
        dl = 2733951795   # 2607.30 MiB, in two packages below
        calls, out = self.run_cache([dl - 1000000, 1000000], 3487852, 5500000)
        kib = dl // 1024
        self.assertEqual(calls, [sup, df, "mkdir -p /run/bko-pkgcache",
                                 f"mount -t tmpfs -o size={kib + kib // 10 + 262144}k,mode=0755 bko-pkgcache /run/bko-pkgcache",
                                 "pacman -Su --noconfirm --cachedir=/run/bko-pkgcache", "umount /run/bko-pkgcache"])
        self.assertIn("in-guest: step: pacman's downloads (2607 MiB) in a tmpfs at /run/bko-pkgcache: "
                      "/var/cache/pacman/pkg's file system has 3406 MiB free", out.splitlines())
        # Room enough (2 GiB left after them): the cache stays.
        calls, out = self.run_cache([dl], 3487852 + 2 * 1048576, 5500000)
        self.assertEqual(calls, [sup, df, "pacman -Su --noconfirm"])
        self.assertNotIn("in-guest:", out)
        # No RAM for them (1.5 GiB left after them, less 1 KiB): a warning, and the cache stays.
        calls, out = self.run_cache([dl], 3487852, kib + 1572863)
        self.assertEqual(calls, [sup, df, "pacman -Su --noconfirm"])
        self.assertIn("in-guest: warning: pacman's downloads (2607 MiB) would leave /var/cache/pacman/pkg's file system "
                      "798 MiB free, and 4143 MiB of RAM can't hold them: the upgrade may run out of room", out.splitlines())
        # Nothing to download, or -Sup failed: no sizing at all.
        for sizes in ([], None):
            with self.subTest(sizes=sizes):
                calls, out = self.run_cache(sizes, 1024, 5500000)
                self.assertEqual(calls, [sup, df, "pacman -Su --noconfirm"])
                self.assertNotIn("in-guest:", out)
        # The known-lines sweep drops the step line, never the warning.
        pats = json.loads((REPO / "testvm/test2/guest/known-lines.json").read_text())["pacman"]
        step = "in-guest: step: pacman's downloads (N MiB) in a tmpfs at /run/bko-pkgcache: /var/cache/pacman/pkg's file system has N MiB free"
        self.assertTrue(any(re.search(p, step) for p in pats))
        self.assertFalse(any(re.search(p, "in-guest: warning: pacman's downloads (N MiB) would leave /var/cache/pacman/pkg's "
                                          "file system N MiB free, and N MiB of RAM can't hold them") for p in pats))

    def test_only_newer_keyrings_are_installed(self):
        """pacman -S of a keyring the repositories have older downgrades it, --needed or not
        (manjaro's June databases: archlinux-keyring 20260727 -> 20260612, 2026-11-17)."""
        k = ["archlinux-keyring", "manjaro-keyring"]
        self.assertEqual(self.run_keyrings(k, ["manjaro-keyring"]),
                         ["-Sy --noconfirm", "-Qqu archlinux-keyring manjaro-keyring", self.X11,
                          "-S --noconfirm --needed manjaro-keyring", "-Su --noconfirm"])
        self.assertEqual(self.run_keyrings(k, []),
                         ["-Sy --noconfirm", "-Qqu archlinux-keyring manjaro-keyring", self.X11, "-Su --noconfirm"])
        # No keyring installed: -Qqu with no names would list every upgrade, so it doesn't run.
        self.assertEqual(self.run_keyrings([], []), ["-Sy --noconfirm", self.X11, "-Su --noconfirm"])

    # pacman -Si plasma-workspace on biglinux, 2026-11-24 (its Depends On line cut short)
    SI_68 = textwrap.dedent("""\
        Repository      : extra
        Name            : plasma-workspace
        Version         : 6.8.2-1
        Description     : KDE Plasma Workspace
        Groups          : plasma
        Provides        : None
        Depends On      : accountsservice  kwin  xorg-xwayland  zlib  plasma-integration
        Optional Deps   : appmenu-gtk-module: global menu support for some GTK3 applications
                          plasma-x11-session: not a line of conflicts
        Conflicts With  : plasma-wayland-session  plasma-x11-session
        Replaces        : None
        Download Size   : 21.45 MiB

        """)

    def test_plasma_x11_session_goes_before_a_plasma_that_conflicts_with_it(self):
        """Plasma 6.8's plasma-workspace conflicts with plasma-x11-session and replaces nothing:
        `pacman -Su --noconfirm` answers no to "Remove plasma-x11-session? [y/N]" and stops,
        "error: unresolvable package conflicts detected" (biglinux, GuestTest2
        t2v-20261123T2125-d754, both attempts; EndeavourOS's live image before it).  So it is
        removed first, on any distribution, after -Sy and only when the repositories'
        plasma-workspace names it."""
        rm = "-Rdd --noconfirm plasma-x11-session"
        si = "-Si plasma-workspace"
        self.assertEqual(self.run_keyrings([], [], x11=True, si=self.SI_68),
                         ["-Sy --noconfirm", self.X11, si, rm, "-Su --noconfirm"])
        k = ["biglinux-keyring"]
        self.assertEqual(self.run_keyrings(k, k, x11=True, si=self.SI_68),
                         ["-Sy --noconfirm", "-Qqu biglinux-keyring", self.X11, si, rm,
                          "-S --noconfirm --needed biglinux-keyring", "-Su --noconfirm"])
        conflicts = "Conflicts With  : plasma-wayland-session  plasma-x11-session\n"
        for what, text, removed in (
                ("a version with it", self.SI_68.replace("plasma-x11-session\nReplaces", "plasma-x11-session<6.8\nReplaces"), True),
                ("the only conflict", self.SI_68.replace(conflicts, "Conflicts With  : plasma-x11-session\n"), True),
                ("two repositories, the second's", self.SI_68.replace(conflicts, "Conflicts With  : None\n") + self.SI_68, True),
                ("Plasma 6.7", self.SI_68.replace(conflicts, "Conflicts With  : plasma-wayland-session\n"), False),
                ("no conflicts", self.SI_68.replace(conflicts, "Conflicts With  : None\n"), False),
                ("another package's name", self.SI_68.replace(conflicts, "Conflicts With  : plasma-x11-session-git  xplasma-x11-session\n"), False),
                ("no plasma-workspace in the repositories", None, False)):
            with self.subTest(what=what):
                self.assertNotEqual(text, self.SI_68)
                self.assertEqual(self.run_keyrings([], [], x11=True, si=text),
                                 ["-Sy --noconfirm", self.X11, si] + [rm] * removed + ["-Su --noconfirm"])
        # Not installed: the repositories aren't asked, and nothing is removed.
        self.assertEqual(self.run_keyrings([], [], x11=False, si=self.SI_68), ["-Sy --noconfirm", self.X11, "-Su --noconfirm"])
        # A removal that fails stops the update before the upgrade.
        self.assertEqual(self.run_keyrings([], [], x11=True, si=self.SI_68, rdd_rc=1, rc=1),
                         ["-Sy --noconfirm", self.X11, si, rm])
        # No distribution is named: endeavouros alone was, and biglinux failed.
        sec = self.sections()["Linux.pacman"]
        a = sec.index("if pacman -Qq plasma-x11-session")
        self.assertNotIn("os-release", sec[sec.rindex("\n        fi\n", 0, a):sec.index("\n        fi\n", a)])

    # BigLinux's, as `pacman -Si` prints it (2026-12-28).
    SI_PPD = textwrap.dedent("""\
        Repository      : biglinux-stable
        Name            : power-profiles-daemon-biglinux
        Version         : 26.12.16-1103
        Provides        : power-profiles-daemon=0.30
        Depends On      : glib2  glibc  libgcc  libgudev  polkit  upower
        Conflicts With  : power-profiles-daemon  tlp  biglinux-tlp-config  tlpui
        Replaces        : power-profiles-daemon
        Download Size   : 74.04 KiB
        """)

    def test_biglinux_power_profiles_daemon_takes_the_place_of_archs(self):
        """power-profiles-daemon-biglinux 26.12 provides, replaces and conflicts with Arch's
        power-profiles-daemon, which its 24.12 depended on, and pacman stops (biglinux, GuestTest2
        t2v-20261227T2020-69ee): Arch's is removed first, only where both are installed and the
        repositories' package names it in all three fields."""
        big, arch = "power-profiles-daemon-biglinux", "power-profiles-daemon"
        start, up = ["-Sy --noconfirm", self.X11, self.PPD], ["-Su --noconfirm"]
        asked, si, rm = f"-Qq {arch}", f"-Si {big}", f"-Rdd --noconfirm {arch}"
        self.assertEqual(self.run_keyrings([], [], installed=(big, arch), si=self.SI_PPD), start + [asked, si, rm] + up)
        for field in ("Provides        : power-profiles-daemon=0.30", "Conflicts With  : power-profiles-daemon",
                      "Replaces        : power-profiles-daemon"):
            with self.subTest(without=field):
                self.assertIn(field, self.SI_PPD)
                text = self.SI_PPD.replace(field, field.split(":")[0] + ": None")
                self.assertEqual(self.run_keyrings([], [], installed=(big, arch), si=text), start + [asked, si] + up)
        # Updated already (the new package provides the name), or Arch's alone: nothing goes.
        self.assertEqual(self.run_keyrings([], [], installed=(big, (arch, big)), si=self.SI_PPD), start + [asked] + up)
        self.assertEqual(self.run_keyrings([], [], installed=(arch,), si=self.SI_PPD), start + up)
        # A removal that fails stops the update before the upgrade.
        self.assertEqual(self.run_keyrings([], [], installed=(big, arch), si=self.SI_PPD, rdd_rc=1, rc=1),
                         start + [asked, si, rm])

    # endeavouros-grub's /etc/group and /etc/gshadow (2026-11-24, both cut short): the ISO's own
    # seven lines first, liveuser's removed, then systemd-sysusers's and the test user's.
    EOS_GROUP = "root:x:0:root\nadm:x:4:daemon\nwheel:x:10:tester\nuucp:x:14:\nnopasswdlogin:x:966:\nrfkill:x:983:\nsys:x:3:bin\n" \
                "mem:x:8:\nbin:x:1:daemon\n_talkd:x:967:\ntester:x:1000:\n"
    EOS_GSHADOW = "root:!*::root\nmem:!*::\nbin:!*::daemon\n_talkd:!*::\ntester:!::\n"
    EOS_ADDED = "adm:!*::daemon\nwheel:!*::tester\nuucp:!*::\nnopasswdlogin:!*::\nrfkill:!*::\nsys:!*::bin\n"

    def run_gshadow(self, group=EOS_GROUP, gshadow=EOS_GSHADOW, backup=None, readonly=False, times=1):
        """Linux.pacman's gshadow block, TIMES times, on a scratch /etc holding GROUP and GSHADOW
        (None: no such file) and gshadow- holding BACKUP; READONLY: /etc can't be written.  The
        tools are the host's.  (exit status, output, gshadow after, gshadow- after, what else is
        in /etc)"""
        d = Path(tempfile.mkdtemp(prefix="t2-gshadow-"))
        self.addCleanup(lambda: (os.chmod(d / "etc", 0o755), shutil.rmtree(d, True)))
        (d / "bin").mkdir()
        (d / "etc").mkdir()
        for name, text in (("group", group), ("gshadow", gshadow), ("gshadow-", backup)):
            if text is not None:
                (d / "etc" / name).write_text(text)
                os.chmod(d / "etc" / name, 0o600 if name.startswith("gshadow") else 0o644)
        for name in ("awk", "cut", "paste", "cp", "mv", "tail"):
            os.symlink(shutil.which(name), d / "bin" / name)
        sec = self.sections()["Linux.pacman"]
        m = re.search(r"^( *)if \[ -f /etc/group \] && \[ -f /etc/gshadow \]; then\n.*?^\1fi\n", sec + "\n", re.M | re.S)
        self.assertIsNotNone(m)
        # Before pacman runs at all: a timer that elapses during the upgrade finds the files right.
        self.assertLess(m.start(), sec.index("fetched pacman -Sy --noconfirm"))
        self.assertLess(m.start(), sec.index("keyrings=$(pacman -Qq"))
        block = textwrap.dedent(m[0]).replace("/etc/", f"{d}/etc/")
        code = 'step() { echo "in-guest: step: $*"; }\n' + block * times + "echo fell-through\n"
        if readonly:
            os.chmod(d / "etc", 0o555)
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        os.chmod(d / "etc", 0o755)
        read = lambda n: (d / "etc" / n).read_text() if (d / "etc" / n).exists() else None
        self.gshadow_modes = {n: stat.S_IMODE(os.stat(d / "etc" / n).st_mode) for n in ("gshadow", "gshadow-") if (d / "etc" / n).exists()}
        return (r.returncode, (r.stdout + r.stderr).replace(str(d), "D"), read("gshadow"), read("gshadow-"),
                sorted(set(os.listdir(d / "etc")) - {"group", "gshadow", "gshadow-"}))

    GSHADOW_STEP = ("in-guest: step: gshadow: entries for adm wheel uucp nopasswdlogin rfkill sys, "
                    "which D/etc/group has and D/etc/gshadow had not")

    def test_groups_gshadow_lacks_get_their_entries(self):
        """EndeavourOS's ISO names six groups in /etc/group that its /etc/gshadow hasn't, and an
        installed system keeps them: `grpck -r` exits 2, so Arch's daily shadow.service fails
        (endeavouros and endeavouros-grub, GuestTest2 t2v-20261123T2354-df7f: "shadow.service:
        Failed with result 'exit-code'." at midnight UTC, during the update).  Each gets a locked
        entry with the group's members, after the file's own lines; gshadow- is the file as it
        was, and its mode stays."""
        rc, out, gshadow, backup, left = self.run_gshadow(backup="older\n")
        self.assertEqual((rc, out.splitlines()), (0, [self.GSHADOW_STEP, "fell-through"]))
        self.assertEqual((gshadow, backup, left), (self.EOS_GSHADOW + self.EOS_ADDED, self.EOS_GSHADOW, []))
        # A second run finds nothing to do: a step on every run would merge every run.
        rc, out, gshadow, backup, left = self.run_gshadow(times=2)
        self.assertEqual((rc, out.splitlines()), (0, [self.GSHADOW_STEP, "fell-through"]))
        self.assertEqual((gshadow, backup, left), (self.EOS_GSHADOW + self.EOS_ADDED, self.EOS_GSHADOW, []))
        # A last line with no newline gets one first; a name twice in group gets one entry;
        # NIS's + and - lines and an empty one get none.
        rc, out, gshadow, backup, left = self.run_gshadow(group="root:x:0:\n+nis\n-wheel\n\nlp:x:7:a,b\nlp:x:7:c\n+\n",
                                                          gshadow="root:!*::")
        self.assertEqual((rc, gshadow, backup, left), (0, "root:!*::\nlp:!*::a,b\n", "root:!*::", []), out)
        self.assertIn("step: gshadow: entries for lp, which", out)

    def test_gshadow_mode_is_kept(self):
        self.assertEqual(self.run_gshadow()[0], 0)
        self.assertEqual(self.gshadow_modes, {"gshadow": 0o600, "gshadow-": 0o600})

    def test_gshadow_that_agrees_is_left_alone(self):
        whole = self.EOS_GSHADOW + self.EOS_ADDED
        for what, kw, after in (("every group has its entry", {"gshadow": whole}, whole),
                                ("an entry no group has", {"gshadow": whole + "gone:!::\n"}, whole + "gone:!::\n"),
                                ("no gshadow: no shadowed groups", {"gshadow": None}, None),
                                ("no group", {"group": None}, self.EOS_GSHADOW)):
            with self.subTest(what=what):
                self.assertEqual(self.run_gshadow(backup="older\n", **kw), (0, "fell-through\n", after, "older\n", []))

    def test_gshadow_that_cant_be_written_fails_the_update(self):
        rc, out, gshadow, backup, left = self.run_gshadow(readonly=True)
        self.assertEqual((rc, gshadow, backup), (1, self.EOS_GSHADOW, None), out)
        self.assertNotIn("fell-through", out)

    def test_install_live_gives_the_same_entries(self):
        """arch/install-live.sh, for a guest built from now on: the same awk program on the
        target's files, run here under bash with a stub arch-chroot (its grpck -r)."""
        text = (TESTVM / "arch" / "install-live.sh").read_text()
        prog = re.search(r"awk -F: -v s=/etc/gshadow ('.*?') /etc/group", self.sections()["Linux.pacman"], re.S)
        live = re.search(r"awk -F: -v s=/mnt/etc/gshadow ('.*?') /mnt/etc/group", text, re.S)
        self.assertEqual(" ".join(live[1].split()), " ".join(prog[1].split()))
        m = re.search(r"^miss=\$\(awk .*?^fi\n", text, re.M | re.S)
        self.assertIsNotNone(m)
        # After the test user is made (useradd -G wheel writes no entry wheel lacks) and before the target is unmounted.
        self.assertLess(text.index("useradd -m -s /bin/bash -c \"Test user\" -G wheel tester"), m.start())
        self.assertLess(m.end(), text.index("umount -R /mnt"))
        for grpck_rc, rc in ((0, 0), (2, 1)):
            with self.subTest(grpck_rc=grpck_rc):
                d = Path(tempfile.mkdtemp(prefix="t2-gshadow-live-"))
                self.addCleanup(shutil.rmtree, d, True)
                (d / "etc").mkdir()
                (d / "bin").mkdir()
                (d / "etc" / "group").write_text(self.EOS_GROUP)
                (d / "etc" / "gshadow").write_text(self.EOS_GSHADOW)
                (d / "bin" / "arch-chroot").write_text(f"#!/bin/sh\necho \"arch-chroot $*\"\nexit {grpck_rc}\n")
                (d / "bin" / "arch-chroot").chmod(0o755)
                code = "set -euo pipefail\n" + m[0].replace("/mnt/etc/", f"{d}/etc/") + "echo fell-through\n"
                r = subprocess.run(["bash", "-c", code], capture_output=True, text=True,
                                   env={"PATH": f"{d / 'bin'}:{os.environ['PATH']}"})
                self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
                lines = ["BACKOTTER-INFO: gshadow entries for adm wheel uucp nopasswdlogin rfkill sys, "
                         "which /etc/group has and /etc/gshadow hadn't", "arch-chroot /mnt grpck -r"]
                self.assertEqual(r.stdout.splitlines(), lines + (["fell-through"] if rc == 0 else ["grpck -r still fails with those entries"]))
                self.assertEqual(((d / "etc" / "gshadow").read_text(), (d / "etc" / "gshadow-").read_text()),
                                 (self.EOS_GSHADOW + self.EOS_ADDED, self.EOS_GSHADOW))
        # Files that agree (the other distributions' images): nothing is written or run.
        d = Path(tempfile.mkdtemp(prefix="t2-gshadow-live-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "etc").mkdir()
        (d / "etc" / "group").write_text("root:x:0:root\n")
        (d / "etc" / "gshadow").write_text("root:!*::root\n")
        r = subprocess.run(["bash", "-c", "set -euo pipefail\n" + m[0].replace("/mnt/etc/", f"{d}/etc/") + "echo fell-through\n"],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout, r.stderr, sorted(os.listdir(d / "etc"))), (0, "fell-through\n", "", ["group", "gshadow"]))

    def run_grub(self, was="grub 2:2.12-3", now="grub 2:2.14-1", efi=True, esps=None, mounted=None,
                 i386=False, disks=None, hook=False, install_rc=0):
        """Linux.pacman's GRUB blocks (read before the upgrade, act after it) around a stand-in
        upgrade, under stub pacman (-Qo of grub-install says WAS, then NOW; None: no owner),
        grub-install, grub-mkconfig, findmnt and lsblk.  EFI: /sys/firmware/efi is there.  ESPS:
        {mount point (efi, boot/efi, boot): {path under it: contents}}; MOUNTED: the vfat mount
        points /proc/mounts lists (default: every one of ESPS).  I386: /boot/grub/i386-pc is there;
        DISKS: {name: first sector} lsblk names as /boot/grub's disks.  HOOK: the upgrade rewrites
        the ESPs' grubx64.efi (a distribution's install-grub).  grub-install writes "new" to the
        image it installs.  (exit status, output, calls, {ESP file: contents after})"""
        d = Path(tempfile.mkdtemp(prefix="t2-grub-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        esps = esps or {}
        for mp, files in esps.items():
            for rel, text in files.items():
                (d / mp / rel).parent.mkdir(parents=True, exist_ok=True)
                (d / mp / rel).write_text(text)
        (d / "mounts").write_text("".join(f"/dev/vda1 {d}/{mp} vfat rw 0 0\n" for mp in (esps if mounted is None else mounted))
                                  + f"/dev/vda2 {d}/boot ext4 rw 0 0\n")
        if efi:
            (d / "sys-efi").mkdir()
        if i386:
            (d / "boot" / "grub" / "i386-pc").mkdir(parents=True)
        for name, sector in (disks or {}).items():
            (d / name).write_bytes(sector)
        (d / "version").write_text(was or "")
        stubs = {
            "pacman": f"""[ "$*" = "-Qo /usr/bin/grub-install" ] || exit 2
v=$(cat {d}/version); [ -n "$v" ] || {{ echo "error: No package owns /usr/bin/grub-install" >&2; exit 1; }}
echo "/usr/bin/grub-install is owned by $v" """,
            "grub-install": f"""echo "grub-install $*" >>{d}/calls
for a; do case $a in --efi-directory=*) e=${{a#*=}} ;; --bootloader-id=*) i=${{a#*=}} ;; esac; done
[ -z "$i" ] || echo new >"$e/EFI/$i/grubx64.efi"
echo "Installing for x86_64-efi platform."; exit {install_rc}""",
            "grub-mkconfig": f'echo "grub-mkconfig $*" >>{d}/calls; echo "Generating grub configuration file ..."',
            "findmnt": f'echo "findmnt $*" >>{d}/calls; echo "/dev/vda2[/@]"',
            "lsblk": f"""echo "lsblk $*" >>{d}/calls; echo "/dev/vda2 part"
for n in {" ".join(disks or {})}; do echo "{d}/$n disk"; done""",
        }
        if not shutil.which("sha256sum"):
            stubs["sha256sum"] = "exec shasum -a 256"
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body + "\n")
            (d / "bin" / name).chmod(0o755)
        sec = self.sections()["Linux.pacman"]
        read = sec[sec.index("        grubv() {"):sec.index("        # Then only the keyrings")]
        act = sec[sec.index("        # A new grub:"):sec.index("        yes | pacman -Scc")]
        self.assertIn("for ge in /efi /boot/efi /boot; do", read)
        read = (read.replace("for ge in /efi /boot/efi /boot; do", f"for ge in {d}/efi {d}/boot/efi {d}/boot; do")
                .replace("/sys/firmware/efi", f"{d}/sys-efi").replace("/proc/mounts", f"{d}/mounts")
                .replace("[ -d /boot/grub/i386-pc ]", f"[ -d {d}/boot/grub/i386-pc ]"))
        upgrade = f'echo "{now or ""}" >{d}/version\n'
        if hook:
            upgrade += f'for f in {d}/*/EFI/*/grubx64.efi {d}/boot/efi/EFI/*/grubx64.efi; do [ ! -f "$f" ] || echo hooked >"$f"; done\n'
        code = ('say() { echo "in-guest: $*"; }\nstep() { echo "in-guest: step: $*"; }\n'
                + textwrap.dedent(read) + upgrade + textwrap.dedent(act) + "echo fell-through\n")
        env = dict(os.environ, PATH=f"{d / 'bin'}:{os.environ['PATH']}")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env=env)
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        files = {f"{mp}/{rel}": (d / mp / rel).read_text().strip() for mp, fs in esps.items() for rel in fs}
        return r.returncode, (r.stdout + r.stderr).replace(str(d), "D"), [c.replace(str(d), "D") for c in calls], files

    def test_grub_upgrade_reinstalls_uefi_grub_and_its_fallback_copy(self):
        """endeavouros-grub, GuestTest2 t2v-20261118T0617-4a11: Arch's grub upgrade only says to
        run grub-install and grub-mkconfig.  As install-live.sh installed it: the ESP's id,
        --no-nvram, and the fallback copy the firmware boots, rewritten as well."""
        rc, out, calls, files = self.run_grub(esps={"efi": {"EFI/endeavouros/grubx64.efi": "old", "EFI/boot/bootx64.efi": "old"}})
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["grub-install --target=x86_64-efi --efi-directory=D/efi --bootloader-id=endeavouros --no-nvram",
                                 "grub-mkconfig -o /boot/grub/grub.cfg"])
        self.assertEqual(files, {"efi/EFI/endeavouros/grubx64.efi": "new", "efi/EFI/boot/bootx64.efi": "new"})
        self.assertIn("in-guest: step: grub 2:2.12-3 -> grub 2:2.14-1: GRUB reinstalled (x86_64-efi) as EFI/endeavouros "
                      "in the ESP at D/efi, and its copy EFI/boot/bootx64.efi; grub.cfg remade\n", out)
        self.assertTrue(out.endswith("fell-through\n"), out)
        # Garuda's ESP at /boot/efi, its fallback something else (left, and named); a hook that
        # rewrote the image during the upgrade doesn't hide the copy that was there before.
        rc, out, calls, files = self.run_grub(esps={"boot/efi": {"EFI/Garuda/grubx64.efi": "old", "EFI/BOOT/BOOTX64.EFI": "shim"}})
        self.assertEqual((rc, files["boot/efi/EFI/BOOT/BOOTX64.EFI"]), (0, "shim"), out)
        self.assertIn("--efi-directory=D/boot/efi --bootloader-id=Garuda --no-nvram", calls[0])
        self.assertIn("EFI/Garuda in the ESP at D/boot/efi; EFI/BOOT/BOOTX64.EFI left as it was: not a copy of "
                      "EFI/Garuda/grubx64.efi; grub.cfg remade", out)
        rc, out, calls, files = self.run_grub(esps={"boot/efi": {"EFI/manjaro/grubx64.efi": "old", "EFI/boot/bootx64.efi": "old"}},
                                              hook=True)
        self.assertEqual((rc, files["boot/efi/EFI/boot/bootx64.efi"]), (0, "new"), out)

    def test_grub_upgrade_reinstalls_bios_grub_to_its_disk(self):
        """arch, cachyos, artix-*: grub-install --target=i386-pc to the one disk under /boot/grub
        whose first sector is GRUB's boot.img."""
        mbr = b"\xeb\x63\x90" + b"\0" * 0x17d + b"GRUB \0Geom\0Hard Disk\0Read\0 Error\r\n"
        rc, out, calls, files = self.run_grub(efi=False, i386=True, disks={"vda": mbr})
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["findmnt -no SOURCE -T /boot/grub", "lsblk -lnps -o NAME,TYPE /dev/vda2",
                                 "grub-install --target=i386-pc D/vda", "grub-mkconfig -o /boot/grub/grub.cfg"])
        self.assertIn("in-guest: step: grub 2:2.12-3 -> grub 2:2.14-1: GRUB reinstalled (i386-pc) to D/vda; grub.cfg remade\n", out)

    def test_grub_target_in_doubt_is_named_and_left(self):
        """No grub-install where GRUB's boot code can't be found, or could be in two places."""
        mbr = b"\0" * 0x180 + b"GRUB \0Geom\0"
        for kw, why in (
                ({"esps": {"efi": {"EFI/endeavouros/grubx64.efi": "old"}}, "mounted": []},
                 "no EFI/*/grubx64.efi in a vfat ESP mounted at /efi, /boot/efi or /boot"),
                ({"esps": {"efi": {"EFI/systemd/systemd-bootx64.efi": "sd"}}},
                 "no EFI/*/grubx64.efi in a vfat ESP mounted at /efi, /boot/efi or /boot"),
                ({"esps": {"efi": {"EFI/arch/grubx64.efi": "a", "EFI/endeavouros/grubx64.efi": "b"}}},
                 "2 EFI/*/grubx64.efi in the mounted ESPs, the last EFI/endeavouros in D/efi"),
                ({"efi": False, "i386": True, "disks": {"vda": b"\0" * 512}},
                 "the first sector of D/vda, under /boot/grub's file system, isn't GRUB's"),
                ({"efi": False, "i386": True, "disks": {"vda": mbr, "vdb": mbr}},
                 "/boot/grub's file system (/dev/vda2) is on more than one disk: D/vda D/vdb"),
                ({"efi": False, "i386": True}, "/boot/grub's file system (/dev/vda2) is on no disk lsblk shows"),
                ({"efi": False}, "not booted by UEFI, and no /boot/grub/i386-pc")):
            with self.subTest(why=why):
                rc, out, calls, files = self.run_grub(**kw)
                self.assertEqual(rc, 0, out)
                self.assertFalse([c for c in calls if c.startswith("grub-")], calls)
                self.assertEqual(out, f"in-guest: warning: grub 2:2.12-3 -> grub 2:2.14-1, and GRUB is not installed again: {why}\n"
                                      "fell-through\n")

    def test_no_grub_upgrade_touches_nothing(self):
        esps = {"efi": {"EFI/endeavouros/grubx64.efi": "old"}}
        for kw in ({"now": "grub 2:2.12-3"}, {"was": None, "now": "grub 2:2.14-1"}, {"was": "grub 2:2.12-3", "now": None},
                   {"was": None, "now": None, "efi": False}):
            with self.subTest(**kw):
                rc, out, calls, files = self.run_grub(esps=esps, **kw)
                self.assertEqual((rc, out, files), (0, "fell-through\n", {"efi/EFI/endeavouros/grubx64.efi": "old"}))
                self.assertFalse([c for c in calls if c.startswith("grub-")], calls)

    def test_grub_install_that_fails_fails_the_update(self):
        rc, out, calls, files = self.run_grub(esps={"efi": {"EFI/endeavouros/grubx64.efi": "old"}}, install_rc=1)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("fell-through", out)
        self.assertNotIn("step:", out)

    def run_xfs_healer(self, load_state="loaded", rootfs="btrfs", systemd=True, systemctl=True, mask_rc=0):
        """Linux.apt's xfs_healer@-.service block under stub systemctl and findmnt: LOAD_STATE,
        what `systemctl show -p LoadState` says; ROOTFS, findmnt's FSTYPE of /.  PATH holds the
        stubs only, so with SYSTEMCTL false there is none.  (exit status, output, systemctl calls)"""
        d = Path(tempfile.mkdtemp(prefix="t2-xfs-healer-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "run-systemd").mkdir()
        stubs = {"findmnt": f'[ "$*" = "-no FSTYPE /" ] && echo "{rootfs}"'}
        if systemctl:
            stubs["systemctl"] = f"""echo "$*" >>{d}/calls
case "$1" in
show) echo {load_state} ;;
mask) exit {mask_rc} ;;
reset-failed) echo "Unit not loaded." >&2; exit 1 ;;
esac"""
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body + "\n")
            (d / "bin" / name).chmod(0o755)
        sec = self.sections()["Linux.apt"]
        block = sec[sec.index("if [ -d /run/systemd/system ] && has systemctl &&\n            [ \"$(systemctl show -p LoadState"):]
        block = block.replace("/run/systemd/system", str(d / ("run-systemd" if systemd else "absent")))
        code = ('has() { command -v "$1" >/dev/null 2>&1; }\nstep() { echo "in-guest: step: $*"; }\n'
                + block + "\necho fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return r.returncode, r.stdout, calls

    def test_xfs_healer_masked_off_xfs_roots(self):
        """xfsprogs 7.2.0 enables xfs_healer@-.service on every system, and it fails on a root
        that isn't XFS (pikaos4-luks: btrfs on dm-crypt, "degraded" after the update's reboot)."""
        rc, out, calls = self.run_xfs_healer()
        self.assertEqual(rc, 0, out)
        self.assertEqual(out.splitlines(), ["in-guest: step: xfs_healer@-.service masked: / is btrfs, not XFS",
                                            "fell-through"])
        self.assertEqual(calls, ["show -p LoadState --value xfs_healer@-.service", "mask xfs_healer@-.service",
                                 "reset-failed xfs_healer@-.service"])

    def test_xfs_healer_left_alone_elsewhere(self):
        for kw in ({"rootfs": "xfs"}, {"load_state": "masked"}, {"load_state": "not-found"}, {"rootfs": ""},
                   {"systemd": False}, {"systemctl": False}):
            with self.subTest(**kw):
                rc, out, calls = self.run_xfs_healer(**kw)
                self.assertEqual((rc, out), (0, "fell-through\n"))
                self.assertFalse([c for c in calls if not c.startswith("show ")], calls)

    def test_xfs_healer_mask_that_fails_fails_the_update(self):
        rc, out, calls = self.run_xfs_healer(mask_rc=1)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("fell-through", out)
        self.assertNotIn("reset-failed xfs_healer@-.service", calls)

    def run_apk_fsfreeze(self, fstype="xfs", alpine=True, tools=(), add_rc=0):
        """Linux.apk's /boot freeze-tool block under stub stat and apk: FSTYPE, stat's file system
        type of /boot; ALPINE, os-release says ID=alpine; TOOLS, the freeze tools there are
        (fsfreeze, xfs_io, xfs_freeze).  PATH holds the stubs only.  (exit status, output, apk
        calls)"""
        d = Path(tempfile.mkdtemp(prefix="t2-apk-fsfreeze-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "os-release").write_text("ID=alpine\n" if alpine else "ID=postmarketos\n")
        stubs = {"stat": f'[ "$*" = "-f -c %T /boot" ] && echo {fstype}',
                 "apk": f'echo "$*" >>{d}/calls; exit {add_rc}',
                 "grep": f'exec {shutil.which("grep")} "$@"'}
        for tool in tools:
            stubs[tool] = "exit 0"
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body + "\n")
            (d / "bin" / name).chmod(0o755)
        sec = self.sections()["Linux.apk"]
        block = sec[sec.index("        if grep -qs '^ID=alpine$' /etc/os-release && [ \"$(stat -f -c %T /boot"):]
        block = block.replace("/etc/os-release", str(d / "os-release"))
        code = 'has() { command -v "$1" >/dev/null 2>&1; }\n' + block + "\necho fell-through\n"
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True, env={"PATH": str(d / "bin")})
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return r.returncode, r.stdout, calls

    def test_apk_fsfreeze_on_an_xfs_boot(self):
        """vm-update's REBOOT freezes an XFS /boot, and busybox has no fsfreeze: Alpine gets
        xfsprogs-extra's xfs_io (alpine324-lvm), never util-linux-misc, whose /sbin/hwclock
        replaces busybox's and fails OpenRC's hwclock service at every boot ("select() to
        /dev/rtcN to wait for clock tick timed out", t2v-20261205T0734-6e63)."""
        rc, out, calls = self.run_apk_fsfreeze()
        self.assertEqual((rc, out, calls), (0, "fell-through\n", ["add xfsprogs-extra"]))
        self.assertNotIn("apk add util-linux-misc", self.sections()["Linux.apk"])

    def test_apk_fsfreeze_left_alone_elsewhere(self):
        for kw in ({"fstype": "ext2/ext3"}, {"tools": ("fsfreeze",)}, {"tools": ("xfs_io",)},
                   {"tools": ("xfs_freeze",)}, {"alpine": False}):
            with self.subTest(**kw):
                self.assertEqual(self.run_apk_fsfreeze(**kw), (0, "fell-through\n", []))

    def test_apk_fsfreeze_add_that_fails_fails_the_update(self):
        rc, out, calls = self.run_apk_fsfreeze(add_rc=1)
        self.assertEqual((rc, out), (1, ""))

    def run_snapd_refresh(self, refresh_out, *more):
        """Linux.apt's snap refresh after apt under a stub snap that prints REFRESH_OUT; given
        MORE, (output, exit status) pairs, it prints and exits with each of them in turn first.
        REFRESH_OUT None: MORE's last again once they run out.  (exit status, output, how many
        times snap ran)"""
        d = Path(tempfile.mkdtemp(prefix="t2-snapd-refresh-"))
        self.addCleanup(shutil.rmtree, d, True)
        tries = [*more] if refresh_out is None else [*more, (refresh_out, 0)]
        for i, (text, rc) in enumerate(tries):
            (d / f"out.{i}").write_text(text)
            (d / f"rc.{i}").write_text(f"{rc}\n")
        (d / "snap").write_text(textwrap.dedent(f"""\
            #!/bin/sh
            c=$(cat {d}/count 2>/dev/null || echo 0); echo $((c + 1)) >{d}/count
            [ "$c" -lt {len(tries)} ] || c={len(tries) - 1}
            cat {d}/out.$c; exit $(cat {d}/rc.$c)
            """))
        (d / "snap").chmod(0o755)
        sec = self.sections()["Linux.apt"]
        a = sec.index('        if [ -n "$snapd" ]; then\n            snap_settle\n')
        block = sec[a:sec.index("\n        fi\n", a) + len("\n        fi\n")]
        self.assertIn("snap refresh 2>&1", block)
        code = ('step() { echo "in-guest: step: $*"; }\nsay() { echo "in-guest: $*"; }\nsnap_settle() { :; }\n'
                "sleep() { :; }\nsnapd=yes\n" + block + "echo fell-through\n")
        r = subprocess.run(["/bin/sh", "-c", code], capture_output=True, text=True,
                           env={"PATH": f"{d}:/usr/bin:/bin"})
        return r.returncode, r.stdout, int((d / "count").read_text())

    def test_snapd_refreshed_snaps_sorted(self):
        """snap refresh lists the snaps it refreshed in no fixed order, and the step line was a new
        log line every pass (ubuntu26-luks: "snapd core24 hwctl", then "hwctl snapd core24")."""
        lines = {"snapd": "snapd 2.78 from Canonical** refreshed\n",
                 "core24": "core24 20260101 from Canonical** refreshed\n",
                 "hwctl": "hwctl 1.2 from Someone refreshed\n"}
        for order in (("snapd", "core24", "hwctl"), ("hwctl", "snapd", "core24")):
            with self.subTest(order=order):
                rc, out, _ = self.run_snapd_refresh("".join(lines[n] for n in order))
                self.assertEqual(rc, 0, out)
                self.assertIn("in-guest: step: snapd: refreshed core24 hwctl snapd \n", out)
                self.assertTrue(out.endswith("fell-through\n"), out)
        rc, out, n = self.run_snapd_refresh("All snaps up to date.\n")
        self.assertEqual((rc, out, n), (0, "All snaps up to date.\nfell-through\n", 1))

    # snap's own lines for a store that failed in transit (GuestTest2 t2v-20261118T1426-76be,
    # attempt 1 of ubuntu26-zfs and of ubuntu26-raid).
    SNAP_TIMEOUT = ('error: cannot perform the following tasks:\n- Monitoring snaps "core24", "hwctl", "snapd" to'
                    ' determine whether extra refresh steps are required (Post "https://api.snapcraft.io/v2/snaps/'
                    'refresh": net/http: request canceled while waiting for connection (Client.Timeout exceeded'
                    ' while awaiting headers))\n')
    SNAP_RESET = ('error: cannot perform the following tasks:\n- Download snap "hwctl" (131) from channel'
                  ' "latest/stable/ubuntu-26.04" (Get "https://api.snapcraft.io/api/v1/snaps/download/'
                  '9gTfXKJi0rgBnay9fPx90keffqR2l9fX_131.snap": read tcp 10.0.2.15:43138->185.125.190.109:443:'
                  ' read: connection reset by peer)\n')

    def test_snap_refresh_tried_again_when_the_store_fails_in_transit(self):
        """A store request that timed out or a download whose connection was reset is tried again,
        10 more times at most, 30 s apart; the snaps any try refreshed make the step line."""
        for err in (self.SNAP_TIMEOUT, self.SNAP_RESET):
            with self.subTest(err=err[60:100]):
                rc, out, n = self.run_snapd_refresh("hwctl 1.2 from Someone refreshed\n",
                                                    ("snapd 2.78 from Canonical** refreshed\n" + err, 1), (err, 1))
                self.assertEqual((rc, n), (0, 3), out)
                self.assertEqual(out.count("in-guest: the snap store didn't answer: snap refresh again in 30 s"), 2, out)
                self.assertIn("in-guest: step: snapd: refreshed hwctl snapd \n", out)
                self.assertTrue(out.endswith("fell-through\n"), out)
                rc, out, n = self.run_snapd_refresh(None, (err, 1))
                self.assertEqual((rc, n), (1, 11), out)
                self.assertTrue(out.endswith(err + "in-guest: snap refresh failed\n"), out)
                self.assertNotIn("fell-through", out)

    def test_snap_refresh_other_failures_stop_at_once(self):
        rc, out, n = self.run_snapd_refresh(None, ('error: cannot refresh "hwctl": snap "hwctl" has running apps (hwctl)\n', 1))
        self.assertEqual((rc, n), (1, 1), out)
        self.assertTrue(out.endswith("in-guest: snap refresh failed\n"), out)

    def test_shell_parses(self):
        r = subprocess.run(["sh", "-n", str(TESTVM / "update" / "in-guest.sh")], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_snapcore_before_the_others(self):
        """Ubuntu Core (ubuntu-core.md U4): its base snap may hold dpkg's files, but snapd is its
        package manager: its branch comes before Linux.common's, needs root's snap and
        os-release's ID, holds the auto-refreshes again, and stops at a pending restart."""
        t, sec = self.TEXT, self.sections()["Linux.snapcore"]
        self.assertLess(t.index("# t2-section: Linux.snapcore"), t.index("# t2-section: Linux.common"))
        for needle in ("snap refresh --no-wait", "snap refresh --hold",
                       "All snaps up to date", "/run/systemd/shutdown/scheduled", 'say "updated"'):
            self.assertIn(needle, sec)
        for needle in ("/var/lib/snapd/modeenv", "^ID=ubuntu-core$"):     # its test: the prologue's
            self.assertIn(needle, self.sections()["prologue"])
        code = "\n".join(l for l in sec.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn("apt", code)
        self.assertNotIn("--unhold", code)

    def run_snapcore(self, changes, up_to_date=False, scheduled_at=None, fails=None, stopped_at=None):
        """The Linux.snapcore section under a stub snap: CHANGES, the line `snap changes` gives
        at each call (none: no change), the last repeated; SCHEDULED_AT, the call from which a
        shutdown is scheduled; FAILS, {"list" or "no-wait": (K, TEXT)}: that `snap refresh
        --ARG` prints TEXT and exits 1 its first K times; STOPPED_AT, the `snap changes` call
        from which snapd has stopped for its reboot (a shutdown scheduled): that call and every
        snap call after it hangs, its socket taking the connection and no snapd answering.
        timeout(1) is the real one, cut to 1 s.  (exit status, output, the snap calls)"""
        d = Path(tempfile.mkdtemp(prefix="t2-snapcore-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "modeenv").write_text("mode=run\nbase=core24_2307.snap\n")
        (d / "os-release").write_text('NAME="Ubuntu Core"\nID=ubuntu-core\nVERSION_ID="24"\n')
        (d / "changes").write_text("\n".join(changes) + "\n")
        (d / "list").write_text("All snaps up to date.\n" if up_to_date else
                                "Name       Version   Rev   Size  Publisher    Notes\npc-kernel  6.8.0-150 4001  333MB canonical**  kernel\n")
        sched = d / "scheduled"
        fails = dict(fails or {})
        for arg in ("list", "no-wait"):
            k, text = fails.get(arg, (0, ""))
            (d / f"{arg}.k").write_text(f"{k}\n")
            (d / f"{arg}.err").write_text(text)
        fail = ('a=${2#--}; i=$(cat $d/$a.i 2>/dev/null || echo 0); echo $((i + 1)) >$d/$a.i\n'
                '    if [ $i -lt $(cat $d/$a.k) ]; then cat $d/$a.err; exit 1; fi\n    ')
        hang = f"exec {shutil.which('sleep')} 8"       # longer than the run's own timeout below
        # The Mac running the self-test has no timeout(1): one as it does it (exit 124).
        (d / "timeout.py").write_text(f"#!{sys.executable}\nimport subprocess, sys\ntry:\n"
                                      "    sys.exit(subprocess.run(sys.argv[2:], timeout=float(sys.argv[1])).returncode)\n"
                                      "except subprocess.TimeoutExpired:\n    sys.exit(124)\n")
        (d / "timeout.py").chmod(0o755)
        stubs = {
            "uname": "echo Linux", "sleep": "true",
            "timeout": f'shift\nexec {shutil.which("timeout") or d / "timeout.py"} 1 "$@"',
            "snap": f"""d={d}
echo "$*" >>$d/calls
[ ! -e $d/stopped ] || {hang}
case "$1 $2" in
"changes "*)
    n=$(cat $d/n 2>/dev/null || echo 0); n=$((n + 1)); echo $n >$d/n
    {f'[ $n -lt {scheduled_at} ] || : >{sched}' if scheduled_at else ':'}
    {f'[ $n -lt {stopped_at} ] || {{ : >{sched}; : >$d/stopped; {hang}; }}' if stopped_at else ':'}
    echo "ID   Status  Spawn               Ready  Summary"
    line=$(sed -n "${{n}}p" $d/changes); [ -n "$line" ] || line=$(tail -n 1 $d/changes)
    [ "$line" = none ] || echo "$line" ;;
"refresh --list") {fail}cat $d/list ;;
"refresh --no-wait") {fail}echo 7 ;;
"refresh --hold") echo held ;;
"tasks "*) echo "Status  Spawn  Ready  Summary" ;;
esac""",
        }
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body + "\n")
            (d / "bin" / name).chmod(0o755)
        sec = self.sections()["Linux.snapcore"]
        for path, to in (("/var/lib/snapd/modeenv", d / "modeenv"), ("/etc/os-release", d / "os-release"),
                         ("/run/systemd/shutdown/scheduled", sched)):
            sec = sec.replace(path, str(to))
        code = ('has() { command -v "$1" >/dev/null 2>&1; }\nsay() { echo "in-guest: $*"; }\n'
                'step() { echo "in-guest: step: $*"; }\n' + sec + "\necho fell-through\n")
        env = dict(os.environ, PATH=f"{d / 'bin'}:{os.environ['PATH']}")
        r = subprocess.run(["sh", "-c", code], capture_output=True, text=True, env=env, timeout=6)
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return r.returncode, r.stdout, calls

    def run_sysupdate(self, before, after, fails=0, delta=True, timers=()):
        """The Linux.sysupdate section under stubs: BEFORE and AFTER, sysupdate_stub()'s versions; FAILS, how many
        `updatectl update` fail first; DELTA, kde-linux-sysupdated's socket active; TIMERS enabled.
        (exit status, output, the calls)"""
        d = Path(tempfile.mkdtemp(prefix="t2-sysupdate-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        (d / "lib").mkdir()
        (d / "run").mkdir()
        (d / "os-release").write_text("IMAGE_ID=kde-linux\nIMAGE_VERSION=2\n")
        (d / "lib" / "esp.transfer").write_text("[Target]\nPathRelativeTo=boot\n")
        sysupdate_stub(d / "su", before)
        sysupdate_stub(d / "su.after", after)
        stubs = {
            "uname": "echo Linux", "sleep": "true", "journalctl": "echo journal >>%s/calls" % d,
            "updatectl": f"""echo "updatectl $*" >>{d}/calls
[ "$(cat)" = "" ] || echo STDIN-NOT-NULL
[ "$1" = vacuum ] && {{ rm -f {d}/half; exit 0; }}
[ ! -e {d}/half ] || {{ echo 'Vacuum it to try installing again.'; exit 1; }}
printf '\\033[2K\\r 10%%\\r 99%%\\033[0m\\r\\n------\\n\\nsome line\\r\\nsome line\\n'
n=$(cat {d}/n 2>/dev/null || echo 0); echo $((n + 1)) >{d}/n
[ $n -ge {fails} ] || {{ echo boom; : >{d}/half; exit 1; }}
cp {d}/su.after {d}/su""",
            "systemctl": f"""echo "systemctl $*" >>{d}/calls
case "$*" in
"is-enabled "*) case " {' '.join(timers)} " in *" $2 "*) echo enabled ;; *) echo disabled; exit 1 ;; esac ;;
"-q is-active "*) {'[ ! -e %s/stopped ]' % d if delta else 'exit 3'} ;;
"stop "*) : >{d}/stopped ;;
esac""",
        }
        for name, body in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + body + "\n")
            (d / "bin" / name).chmod(0o755)
        sec = self.sections()["Linux.sysupdate"]
        for path, to in (("/usr/lib/systemd/systemd-sysupdate", d / "su"), ("/run/bko", d / "run/bko")):
            sec = sec.replace(path, str(to))
        code = ('has() { command -v "$1" >/dev/null 2>&1; }\nsay() { echo "in-guest: $*"; }\n'
                'step() { echo "in-guest: step: $*"; }\nif true; then\n' + sec + "\nfi\necho fell-through\n")
        env = dict(os.environ, PATH=f"{d / 'bin'}:{os.environ['PATH']}")
        r = subprocess.run(["sh", "-c", code], capture_output=True, text=True, env=env, input="the script")
        calls = (d / "calls").read_text().splitlines()
        self.assertNotIn("fell-through", r.stdout)
        self.assertNotIn("STDIN-NOT-NULL", r.stdout)
        return r.returncode, r.stdout, calls

    def test_sysupdate_before_the_others(self):
        t = self.TEXT
        self.assertLess(t.index("# t2-section: Linux.sysupdate"), t.index("# t2-section: Linux.common"))
        for needle in ("/usr/lib/sysupdate.d/*.transfer", "^IMAGE_VERSION="):      # its test: the prologue's
            self.assertIn(needle, self.sections()["prologue"])

    def test_sysupdate_a_new_version(self):
        # the oldest went before the download; what was there may be one version, and its leftovers count for nothing
        for before in ({"2": "", "1": "incomplete"}, {"2": ""}, {"3": "partial", "2": ""}, {"3": "pending", "2": ""}):
            rc, out, calls = self.run_sysupdate(before, {"3": "", "2": ""}, timers=("systemd-sysupdate-update.timer",))
            self.assertEqual(rc, 0, out)
            was = ",".join(v for v, st in before.items() if st not in ("partial", "pending"))
            self.assertIn(f"in-guest: step: sysupdate: version 3 installed (was {was}, now 3,2)\n", out)
            self.assertEqual(VU.SU_NEWEST.search(out)[1], "3")
            self.assertIn("in-guest: step: systemd-sysupdate-update.timer disabled\n", out)
            self.assertIn("systemctl -q disable --now systemd-sysupdate-update.timer", calls)
            self.assertEqual(calls.count("updatectl update"), 1)
            self.assertEqual(out.count("some line"), 1)
            self.assertNotIn(" 10%", out)          # (of a redrawn line, the last state)
            self.assertTrue(out.endswith("in-guest: updated\n"), out)

    def test_sysupdate_nothing_newer(self):
        rc, out, _ = self.run_sysupdate({"2": "", "1": ""}, {"2": "", "1": ""})
        self.assertEqual(rc, 0, out)
        self.assertIn("in-guest: sysupdate: nothing newer than 2, nothing changed\n", out)
        self.assertEqual((VU.SU_NEWEST.search(out)[1], VU.parse_steps(out)), ("2", []))

    def test_sysupdate_failures(self):
        rc, out, calls = self.run_sysupdate({"2": "", "1": ""}, {"3": "", "2": ""}, fails=1)
        self.assertEqual(rc, 0, out)
        self.assertIn("in-guest: updatectl update failed (1): again in 60 s (1 of 2): boom\n", out)
        self.assertIn("systemctl stop kde-linux-sysupdated.socket kde-linux-sysupdated.service", calls)
        # a half download is refused until it is vacuumed (seen 2026-12-03)
        self.assertEqual([c for c in calls if c.startswith("updatectl")], ["updatectl update", "updatectl vacuum", "updatectl update"])
        self.assertEqual(VU.SU_NEWEST.search(out)[1], "3")
        rc, out, calls = self.run_sysupdate({"2": "", "1": ""}, {"3": ""}, fails=9, delta=False)
        self.assertEqual((rc, calls.count("updatectl update")), (1, 3), out)
        self.assertTrue(out.endswith("in-guest: updatectl update failed (1)\n"), out)
        self.assertFalse([c for c in calls if c.startswith("systemctl stop")])
        self.assertIsNone(VU.SU_NEWEST.search(out))
        # an update that ends well but leaves no finished version
        rc, out, _ = self.run_sysupdate({"2": ""}, {"3": "partial"})
        self.assertEqual(rc, 1, out)

    def test_snapcore_restart_pending(self):
        rc, out, calls = self.run_snapcore(["none", "7  Doing  today at 12:00 UTC  -  Refresh snaps",
                                            "7  Wait   today at 12:00 UTC  -  Refresh snaps"])
        self.assertEqual(rc, 0, out)
        self.assertIn("in-guest: snapcore: refresh change 7", out)
        self.assertEqual(VU.SNAP_PENDING.search(out)[1], "7")
        self.assertIn("refresh --hold", calls)
        self.assertNotIn("fell-through", out)
        # a shutdown snapd scheduled says the same
        rc, out, _ = self.run_snapcore(["none", "7  Doing  today at 12:00 UTC  -  Refresh snaps"], scheduled_at=2)
        self.assertEqual((rc, VU.SNAP_PENDING.search(out)[1]), (0, "7"), out)

    def test_snapcore_restart_pending_while_snapd_stops(self):
        """uc24 (t2v-20261208T1625-150b, both tries): snapd, its refresh linked, schedules the
        reboot and stops; a `snap changes` asked meanwhile never returns (the socket takes the
        connection, no snapd answers), so the wait never saw the shutdown, and the reboot
        dropped its SSH (255).  Each turn looks for the shutdown first, and every snap call
        there is bounded: the restart is pending, said before the reboot."""
        doing = "7  Doing  today at 12:00 UTC  -  Refresh snaps"
        for scheduled_at, stopped_at in ((3, 3), (2, 3), (None, 4)):
            with self.subTest(scheduled_at=scheduled_at, stopped_at=stopped_at):
                rc, out, calls = self.run_snapcore(["none", doing], scheduled_at=scheduled_at, stopped_at=stopped_at)
                self.assertEqual((rc, VU.SNAP_PENDING.search(out)[1]), (0, "7"), out)
                self.assertNotIn("fell-through", out)

    def test_snapcore_done_and_nothing_to_do(self):
        rc, out, calls = self.run_snapcore(["none", "7  Doing  today  -  Refresh", "7  Done  today  today  Refresh"])
        self.assertEqual(rc, 0, out)
        self.assertIn('in-guest: updated', out)
        self.assertIsNone(VU.SNAP_PENDING.search(out))
        self.assertEqual(calls[-1], "refresh --hold")
        rc, out, calls = self.run_snapcore(["none"], up_to_date=True)
        self.assertEqual(rc, 0, out)
        self.assertIn("nothing changed", out)
        self.assertNotIn("refresh --no-wait", calls)

    def test_snapcore_failures(self):
        rc, out, _ = self.run_snapcore(["none", "7  Error  today  today  Refresh"])
        self.assertEqual(rc, 1, out)
        self.assertIn("ended Error", out)
        # a change already waiting for its restart: that one is pending, no new refresh
        rc, out, calls = self.run_snapcore(["5  Wait  today  -  Refresh"])
        self.assertEqual((rc, VU.SNAP_PENDING.search(out)[1]), (0, "5"), out)
        self.assertNotIn("refresh --no-wait", calls)

    def test_snapcore_store_failing_in_transit_is_tried_again(self):
        """Ubuntu Core's refresh --list and --no-wait, like Linux.apt's snap refresh: a store
        request that timed out or a connection reset is tried again, 10 more times at most."""
        done = ["none", "7  Done  today  today  Refresh"]
        for err in (self.SNAP_TIMEOUT, self.SNAP_RESET):
            for arg in ("list", "no-wait"):
                with self.subTest(arg=arg, err=err[60:100]):
                    rc, out, calls = self.run_snapcore(done, fails={arg: (2, err)})
                    self.assertEqual(rc, 0, out)
                    self.assertEqual(calls.count(f"refresh --{arg}"), 3, calls)
                    self.assertEqual(out.count(f"in-guest: the snap store didn't answer: snap refresh --{arg} again in 30 s"), 2, out)
                    self.assertIn("in-guest: snapcore: refresh change 7\n", out)
                    self.assertIn("in-guest: updated", out)
                    rc, out, calls = self.run_snapcore(done, fails={arg: (99, err)})
                    self.assertEqual(rc, 1, out)
                    self.assertEqual(calls.count(f"refresh --{arg}"), 11, calls)
                    self.assertTrue(out.endswith(err + f"in-guest: snap refresh --{arg} failed" + (" (1)" if arg == "list" else "") + "\n"), out)
                    self.assertNotIn("fell-through", out)

    def test_snapcore_other_store_failures_stop_at_once(self):
        err = 'error: cannot refresh: snap "pc-kernel" has "install-snap" change in progress\n'
        for arg in ("list", "no-wait"):
            with self.subTest(arg=arg):
                rc, out, calls = self.run_snapcore(["none"], fails={arg: (99, err)})
                self.assertEqual(rc, 1, out)
                self.assertEqual(calls.count(f"refresh --{arg}"), 1, calls)
                self.assertNotIn("didn't answer", out)

    def run_be_prune(self, listing):
        """The SunOS section's boot-environment pruning (its lines up to the first `done || exit 1`)
        over a stand-in beadm whose `list -H` prints LISTING: (exit status, output, beadm's calls)."""
        lines = self.sections()["SunOS"].splitlines()
        start = next(i for i, x in enumerate(lines) if "beadm list -H" in x)
        end = next(i for i in range(start, len(lines)) if lines[i].strip() == "done || exit 1")
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "listing").write_text(listing)
            (d / "beadm").write_text(f'#!/bin/sh\necho "$*" >>{d}/calls\n'
                                     f'case "$1" in list) cat {d}/listing ;; destroy) [ -n "$3" ] && [ "$3" != fails ] || exit 1 ;; esac\n')
            (d / "beadm").chmod(0o755)
            script = 'say() { echo "in-guest: $*"; }\n' + "\n".join(lines[start:end + 1]) + "\necho fell-through\n"
            p = subprocess.run(["/bin/sh", "-c", script], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}"})
            calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return p.returncode, p.stdout + p.stderr, calls

    def test_sunos_be_prune_inactive_flags_empty(self):
        """oi2610's beadm list -H (OI 2026.10, t2v-20261204T0725-2db8): an inactive boot environment's
        flags field is empty, which once shifted the name out of the awk's fields and destroyed ""."""
        listing = ("openindiana;be64f0b3-2972-49a8-acee-36c2834559b6;;;7495680;static;1794638400\n"
                   "openindiana-2026:11:16;2c9ba27e-1243-417d-9e94-c83c5ec74b37;;;8406528;static;1794823356\n"
                   "openindiana-2026:12:02;7797c209-04dc-49eb-8f30-2dabf5ea807a;NR;/;8629478400;static;1796188376\n")
        rc, out, calls = self.run_be_prune(listing)
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["list -H", "destroy -Ffs openindiana"], out)
        self.assertIn("in-guest: removing the old boot environment openindiana\n", out)
        self.assertIn("fell-through", out)

    def test_sunos_be_prune_keeps_newest_two_and_marked(self):
        """Only the newest two are kept, never one marked N or R (an old one marked R: next boot);
        a name with N or R in it is a name, not a flag."""
        listing = ("NR-old;u1;;;1;static;100\n"
                   "R-boot;u2;R;;1;static;200\n"
                   "mid;u3;;;1;static;300\n"
                   "prev;u4;;;1;static;400\n"
                   "cur;u5;N;/;1;static;500\n")
        rc, out, calls = self.run_be_prune(listing)
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["list -H", "destroy -Ffs mid", "destroy -Ffs NR-old"], out)

    def test_sunos_be_prune_two_or_fewer_does_nothing(self):
        rc, out, calls = self.run_be_prune("a;u1;;;1;static;100\nb;u2;NR;/;1;static;200\n")
        self.assertEqual((rc, calls), (0, ["list -H"]), out)

    def test_sunos_be_prune_destroy_failure_stops(self):
        rc, out, calls = self.run_be_prune("a;u1;;;1;static;100\nfails;u2;;;1;static;150\nb;u3;;;1;static;200\nc;u4;NR;/;1;static;300\n")
        self.assertEqual((rc, calls), (1, ["list -H", "destroy -Ffs fails"]), out)
        self.assertNotIn("fell-through", out)

    def test_sunos_be_prune_never_destroys_an_empty_name(self):
        rc, out, calls = self.run_be_prune("\n\n\nb;u3;;;1;static;200\nc;u4;NR;/;1;static;300\n")
        self.assertEqual((rc, calls), (0, ["list -H"]), out)

    # oi2610 after its update of 2026-12-14, the oldest boot environment pruned: the one before is a
    # clone of the running one's snapshots, /var's too.
    BE = "rpool/ROOT/openindiana-2026:12:14"
    KEPT = "rpool/ROOT/openindiana-2026:12:02"
    BE_ORIGINS = ["-", "-", "-", "-", f"{BE}@2026-12-14-09:47:21", f"{BE}/var@2026-12-14-09:47:21", "-"]
    BE_SNAPS = [(f"{ds}@{snap}", "0") for ds in (BE, BE + "/var")
                for snap in ("install", "2026-12-14-09:44:47", "2026-12-14-09:47:21")]

    def run_snap_prune(self, origins, snaps, root=BE, fails=()):
        """The SunOS section's snapshot removal (from the line that asks which dataset / is up to
        pkg's first command) over a stand-in zfs: ORIGINS, one per file system or volume of the
        pool, SNAPS [(name, userrefs)] under the boot environments' parent.  FAILS: "root",
        "origins", "snaps" (each fails after its output) or a snapshot's name.  Returns (exit
        status, output, zfs's destroy calls, each its arguments)."""
        lines = self.sections()["SunOS"].splitlines()
        start = next(i for i, x in enumerate(lines) if "zfs list -H -o name /" in x)
        end = next(i for i in range(start, len(lines)) if lines[i].strip().startswith("pkg "))
        pool, parent = root.split("/")[0], root.rpartition("/")[0]
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            (d / "origins").write_text("".join(x + "\n" for x in origins))
            (d / "snaps").write_text("".join(f"{n}\t{u}\n" for n, u in snaps))
            (d / "fails").write_text("".join(x + "\n" for x in fails))
            (d / "zfs").write_text(textwrap.dedent(f"""\
                #!/bin/sh
                rc() {{ ! grep -Fqx -- "$1" {d}/fails; }}
                case "$*" in
                "list -H -o name /") echo '{root}'; rc root ;;
                "list -H -o origin -t filesystem,volume -r {pool}") cat {d}/origins; rc origins ;;
                "list -H -o name,userrefs -t snapshot -r {parent}")
                    cat {d}/snaps; [ -s {d}/snaps ] || echo "no datasets available" >&2; rc snaps ;;
                destroy*) printf '%s|' "$@" >>{d}/calls; echo >>{d}/calls
                    rc "$2" || {{ echo "cannot destroy '$2': dataset is busy" >&2; exit 1; }} ;;
                *) echo "zfs stand-in: $*" >&2; exit 2 ;;
                esac
                """))
            (d / "zfs").chmod(0o755)
            script = ('say() { echo "in-guest: $*"; }\nstep() { echo "in-guest: step: $*"; }\n'
                      + "\n".join(lines[start:end]) + "\necho fell-through\n")
            p = subprocess.run(["/bin/sh", "-c", script], capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{d}:{os.environ['PATH']}"})
            calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        out = p.stdout + p.stderr
        self.assertEqual(p.returncode == 0, "fell-through" in out, out)
        return p.returncode, out, calls

    def test_sunos_snapshots_no_origin_go(self):
        """Every snapshot of the boot environments that nothing is a clone of goes, the installer's
        too; the origins of the one kept stay.  One line says how many, known for the ips guests,
        and no step: it alone doesn't make an update worth merging."""
        rc, out, calls = self.run_snap_prune(self.BE_ORIGINS, self.BE_SNAPS)
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, [f"destroy|{ds}@{snap}|" for ds in (self.BE, self.BE + "/var")
                                 for snap in ("install", "2026-12-14-09:44:47")], out)
        self.assertEqual(out.splitlines(), ["in-guest: removing the boot environments' old snapshots: 4", "fell-through"])
        self.assertEqual(self.unknown_lines("ips", out.splitlines()[:1]), [])
        self.assertEqual(len(self.unknown_lines("apt", out.splitlines()[:1])), 1)

    def test_sunos_snapshots_another_pool_and_origins_outside(self):
        """The pool's name is read, not assumed, no /var needed; a clone anywhere in the pool counts,
        and names compare whole: @a isn't kept for @ab's sake."""
        root = "tank/BE/omnios-r151060"
        rc, out, calls = self.run_snap_prune(["-", f"{root}@ab", "-"], [(f"{root}@a", "0"), (f"{root}@ab", "0"), (f"{root}@b c", "0")], root)
        self.assertEqual((rc, calls), (0, [f"destroy|{root}@a|", f"destroy|{root}@b c|"]), out)

    def test_sunos_snapshots_held_stay(self):
        """A held one stays; so does one whose holds zfs doesn't tell (-)."""
        snaps = [(f"{self.BE}@a", "1"), (f"{self.BE}@b", "0"), (f"{self.BE}@c", "-"), (f"{self.BE}@d", "10")]
        rc, out, calls = self.run_snap_prune(["-"], snaps)
        self.assertEqual((rc, calls), (0, [f"destroy|{self.BE}@b|"]), out)

    def test_sunos_snapshots_nothing_to_remove_says_nothing(self):
        for snaps in ([], self.BE_SNAPS[2::3], [(f"{self.BE}@a", "2")]):
            with self.subTest(snaps=snaps):
                rc, out, calls = self.run_snap_prune(self.BE_ORIGINS, snaps)
                self.assertEqual((rc, out, calls), (0, "fell-through\n", []))

    def test_sunos_snapshots_a_failed_list_destroys_nothing(self):
        """No whole answer about /, the origins (some of them, or none at all with exit 0) or the
        snapshots: the update fails, nothing is destroyed."""
        for origins, fails, said in ((self.BE_ORIGINS, ["origins"], "can't list the origins in the pool rpool"),
                                     (self.BE_ORIGINS[:5], ["origins"], "can't list the origins in the pool rpool"),
                                     ([], ["origins"], "can't list the origins in the pool rpool"),
                                     ([], [], "can't list the origins in the pool rpool"),
                                     (self.BE_ORIGINS, ["snaps"], "can't list the snapshots in rpool/ROOT: "),
                                     (self.BE_ORIGINS, ["root"], "can't tell which dataset / is")):
            with self.subTest(origins=origins, fails=fails):
                rc, out, calls = self.run_snap_prune(origins, self.BE_SNAPS, fails=fails)
                self.assertEqual((rc, calls), (1, []), out)
                self.assertIn(f"in-guest: {said}", out)

    def test_sunos_snapshots_root_not_a_boot_environment(self):
        """A root right under the pool, or the pool's own: its parent would be the whole pool."""
        for root in ("rpool", "rpool/root"):
            with self.subTest(root=root):
                rc, out, calls = self.run_snap_prune(["-"], [(f"{root}@a", "0")], root)
                self.assertEqual((rc, calls), (1, []), out)
                self.assertIn(f"in-guest: / is no boot environment's dataset: {root}\n", out)

    def test_sunos_snapshots_destroy_failure_stops(self):
        bad = f"{self.BE}@2026-12-14-09:44:47"
        rc, out, calls = self.run_snap_prune(self.BE_ORIGINS, self.BE_SNAPS, fails=[bad])
        self.assertEqual((rc, calls), (1, [f"destroy|{self.BE}@install|", f"destroy|{bad}|"]), out)
        self.assertIn(f"in-guest: can't destroy the snapshot {bad}\n", out)

    def test_sunos_snapshots_never_a_file_system(self):
        """A name with no @, or with nothing before or after it, never reaches zfs destroy, whatever
        zfs listed; and no zfs destroy in the section has an option."""
        for name in (self.KEPT, "rpool", "@a", f"{self.BE}@"):
            with self.subTest(name=name):
                rc, out, calls = self.run_snap_prune(["-"], [(name, "0")])
                self.assertEqual((rc, calls), (1, []), out)
                self.assertIn(f"in-guest: not a snapshot: {name}\n", out)
        code = [x for x in self.sections()["SunOS"].splitlines() if not x.lstrip().startswith("#")]
        self.assertEqual(re.findall(r"zfs destroy (\S+)", "\n".join(code)), ['"$snap"'])


# --- pkgset.sh under stub commands --------------------------------------------------------------

class TestPkgset(TempDir):
    def run_script(self, system, stubs, files=(), nixos=False):
        """pkgset.sh with its PATH line gone, absolute paths under the temp root, and STUBS
        {command: shell body} first on PATH."""
        bindir = self.tmp / "bin"
        bindir.mkdir(exist_ok=True)
        root = self.tmp / "root"
        all_stubs = dict(stubs, uname=f"echo {system}")
        for name, body in all_stubs.items():
            p = bindir / name
            p.write_text("#!/bin/sh\n" + body + "\n")
            p.chmod(0o755)
        for path, text in files:
            f = root / path.lstrip("/")
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text(text)
        if nixos:
            (root / "etc").mkdir(parents=True, exist_ok=True)
            (root / "etc/NIXOS").write_text("")
        script = (TESTVM / "update" / "pkgset.sh").read_text()
        script = re.sub(r"^PATH=.*$", "", script, count=1, flags=re.M)
        for p in ("/etc/NIXOS", "/etc/gentoo-release", "/etc/slackware-version", "/var/db/", "/var/lib/pkgtools/",
                  "/boot/system/packages", "/usr/share/abroot/", "/var/lib/dpkg/", "/var/lib/eopkg/", "/abimage.abr",
                  "/var/lib/snapd/", "/etc/os-release"):
            script = script.replace(p, str(root) + p)
        tools = self.tmp / "tools"                      # only these: a host's own apt-get would be found first
        tools.mkdir(exist_ok=True)
        for t in ("sed", "awk", "sort", "tr", "ls", "wc", "cat", "tail", "readlink"):
            if not (tools / t).exists():
                (tools / t).symlink_to(shutil.which(t))
        env = dict(os.environ, PATH=f"{bindir}:{tools}")
        r = subprocess.run([shutil.which("sh"), "-s"], input=script, capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout

    def check(self, out, want):
        for line in want:
            self.assertIn(line, out.splitlines(), out)
        self.assertIsNotNone(VU.listing_lines(out), out)

    def test_dpkg(self):
        out = self.run_script("Linux", {
            "apt-get": "true", "dpkg": "true",
            "dpkg-query": "echo 'ii  e2fsprogs 1.47.0-2 amd64'; echo 'rc  gone 1.0 amd64'"})
        self.check(out, ["base pm dpkg", "pkg e2fsprogs 1.47.0-2 amd64"])
        self.assertNotIn("gone", out)

    def test_rpm_via_zypper(self):
        out = self.run_script("Linux", {"zypper": "true", "rpm": "echo 'e2fsprogs 0:1.47-1.x86_64'"})
        self.check(out, ["base pm rpm", "pkg e2fsprogs 0:1.47-1.x86_64"])

    def test_pacman(self):
        self.check(self.run_script("Linux", {"pacman": "echo 'linux 7.2.arch1-1'"}), ["base pm pacman", "pkg linux 7.2.arch1-1"])

    def test_pacman_with_a_dpkg_but_no_dpkg_query(self):
        """BigLinux since December 2026: apt-get and dnf only exec pamac, and there is a dpkg
        without dpkg-query.  in-guest.sh asks the same question (TestInGuest)."""
        out = self.run_script("Linux", {
            "apt-get": "exec pamac", "dnf": "exec pamac", "dpkg": "true", "rpm": "true",
            "grep": f'exec {shutil.which("grep")} "$@"', "pacman": "echo 'linux 7.2.arch1-1'"})
        self.check(out, ["base pm pacman", "pkg linux 7.2.arch1-1"])

    def test_xbps(self):
        out = self.run_script("Linux", {"xbps-install": "true", "xbps-query": "echo 'ii xbps-triggers-0.128_1 Triggers'"})
        self.check(out, ["base pm xbps", "pkg xbps-triggers 0.128_1"])

    # uc24's snap list --all after its build (refresh.log, 2026-11-14), LC_ALL=C's publisher marks.
    SNAPS = textwrap.dedent("""\
        Name          Version                          Rev    Tracking       Publisher    Notes
        core24        20240528                         423    latest/stable  canonical**  base,disabled
        core24        20261022                         2307   latest/stable  canonical**  base
        pc            24-0.1                           178    24/stable      canonical**  gadget,disabled
        pc            24-0.1                           196    24/stable      canonical**  gadget
        pc-kernel     6.8.0-149.149                    3908   24/stable      canonical**  kernel,components[7]
        snapd         2.78                             28332  latest/stable  canonical**  snapd
        """)
    MODEENV = ("mode=run\nrecovery_system=20240603\ncurrent_recovery_systems=20240603,bko-20261114\n"
               "base=core24_2307.snap\ngadget=pc_196.snap\ncurrent_kernels=pc-kernel_3908.snap\nmodel=canonical/ubuntu-core-24-amd64\n")

    def snapcore(self, snaps=None, modeenv=None, apt=False):
        real = {t: shutil.which(t) for t in ("grep", "head")}
        stubs = {"snap": f"cat <<'EOF'\n{self.SNAPS if snaps is None else snaps}EOF",
                 **{t: f'exec {p} "$@"' for t, p in real.items()}}
        if apt:
            stubs.update({"apt-get": "true", "dpkg": "true", "dpkg-query": "echo 'ii  wrong 1 amd64'"})
        return self.run_script("Linux", stubs, files=[("/var/lib/snapd/modeenv", self.MODEENV if modeenv is None else modeenv),
                                                      ("/etc/os-release", 'NAME="Ubuntu Core"\nID=ubuntu-core\n')])

    def test_snapcore(self):
        """Ubuntu Core (ubuntu-core.md U4): every revision kept, as VERSION+rREV with its
        tracking and notes (pc is 24-0.1 at both), then modeenv's picks; before dpkg."""
        out = self.snapcore(apt=True)
        self.check(out, ["base pm snapcore", "pkg core24 20240528+r423 latest/stable base,disabled",
                         "pkg pc 24-0.1+r178 24/stable gadget,disabled", "pkg pc 24-0.1+r196 24/stable gadget",
                         "pkg pc-kernel 6.8.0-149.149+r3908 24/stable kernel,components[7]",
                         "base snapcore-base core24_2307.snap", "base snapcore-gadget pc_196.snap",
                         "base snapcore-current_kernels pc-kernel_3908.snap",
                         "base snapcore-current_recovery_systems 20240603,bko-20261114"])
        self.assertNotIn("wrong", out)
        ls = FP.parse_pkgset(out)
        self.assertEqual((ls.kind, ls.unknown, ls.version(["pc"])), ("snapcore", None, "24-0.1+r178,24-0.1+r196"))

    def test_snapcore_not_whole(self):
        self.assertEqual(self.snapcore(snaps="error: cannot list snaps\n").strip().splitlines()[-1],
                         "unknown snap list --all printed: error: cannot list snaps")
        self.assertEqual(self.snapcore(modeenv="mode=run\nbase=core24_2307.snap\n").strip(),
                         "unknown no gadget in " + str(self.tmp / "root") + "/var/lib/snapd/modeenv")
        self.assertEqual(self.snapcore(snaps=self.SNAPS.splitlines()[0] + "\n").strip(),
                         "unknown snap list --all listed nothing")

    def portage(self, *pkgs, gentoo=True):
        """A Gentoo root: /var/db/pkg/CATEGORY/PF with a CHOST file each, and /etc/gentoo-release."""
        files = [(f"/var/db/pkg/{p}/CHOST", "x86_64-pc-linux-gnu\n") for p in pkgs]
        if gentoo:
            files.append(("/etc/gentoo-release", "Gentoo Base System release 2.18\n"))
        return files

    def test_portage(self):
        out = self.run_script("Linux", {"emerge": "true", "dpkg-query": "exit 2", "apt-get": "true", "dpkg": "true"},
                              files=self.portage("sys-boot/grub-2.16-r1", "sys-kernel/gentoo-kernel-bin-6.18.63",
                                                 "media-fonts/font-adobe-100dpi-1.0.4", "net-dns/avahi-0.9_rc3",
                                                 "sys-firmware/intel-microcode-20260925_p20260925", "sys-fs/lvm2-2.03.39"))
        self.check(out, ["base pm portage", "pkg grub 2.16-r1 x86_64-pc-linux-gnu",
                         "pkg gentoo-kernel-bin 6.18.63 x86_64-pc-linux-gnu",
                         "pkg font-adobe-100dpi 1.0.4 x86_64-pc-linux-gnu", "pkg avahi 0.9_rc3 x86_64-pc-linux-gnu",
                         "pkg intel-microcode 20260925_p20260925 x86_64-pc-linux-gnu",
                         "pkg lvm2 2.03.39 x86_64-pc-linux-gnu"])
        self.assertEqual(len(out.splitlines()), 7, out)
        ls = FP.parse_pkgset(out)
        self.assertEqual((ls.kind, ls.unknown, ls.version(["lvm2"])), ("portage", None, "2.03.39"))

    def test_portage_merge_under_way_is_unknown_alone(self):
        out = self.run_script("Linux", {"emerge": "true"},
                              files=self.portage("sys-boot/grub-2.16-r1", "sys-boot/-MERGING-grub-2.16-r2"))
        self.assertEqual(out, "unknown a merge under way: sys-boot/-MERGING-grub-2.16-r2\n")

    def test_portage_needs_gentoo_release(self):
        out = self.run_script("Linux", {"apt-get": "true", "dpkg": "true", "dpkg-query": "echo 'ii  e2fsprogs 1.47.0-2 amd64'"},
                              files=self.portage("sys-boot/grub-2.16-r1", gentoo=False))
        self.check(out, ["base pm dpkg"])

    def test_abroot(self):
        """Vanilla OS: the root's dpkg status read as a file (no dpkg-query on the root), only
        what is installed, and the image's digest; before dpkg (an image with apt-get)."""
        st = ("Package: e2fsprogs\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.47.2-3\n\n"
              "Package: gone\nStatus: deinstall ok config-files\nArchitecture: amd64\nVersion: 1.0\n\n"
              "Package: linux-image-amd64\nStatus: install ok installed\nVersion: 7.3.3-1\nArchitecture: amd64\n")
        files = [("/usr/share/abroot/abroot.json", "{}\n"), ("/var/lib/dpkg/status", st),
                 ("/abimage.abr", '{"digest":"sha256:f1be","timestamp":"2026-11-14T06:13:52Z","image":"x"}')]
        out = self.run_script("Linux", {"apt-get": "true", "dpkg": "true", "dpkg-query": "echo 'ii  wrong 1 amd64'"},
                              files=files)
        self.check(out, ["base pm abroot", "pkg e2fsprogs 1.47.2-3 amd64", "pkg linux-image-amd64 7.3.3-1 amd64",
                         "base abimage sha256:f1be"])
        self.assertNotIn("gone", out)
        self.assertNotIn("wrong", out)

    def test_pkgtools(self):
        """Slackware: NAME-VERSION-ARCH-BUILD, split at the last three dashes,
        before rpm (a full Slackware has it)."""
        pk = [("/etc/slackware-version", "Slackware 15.0\n")] + [
            (f"/var/lib/pkgtools/packages/{n}", "PACKAGE NAME:  " + n + "\n")
            for n in ("aaa_base-15.0-x86_64-3", "kernel-huge-5.15.161-x86_64-1", "glibc-zoneinfo-2025b-noarch-1_slack15.0")]
        out = self.run_script("Linux", {"rpm": "echo 'e2fsprogs 0:1.47-1.x86_64'", "zypper": "true"}, files=pk)
        self.check(out, ["base pm pkgtools", "pkg aaa_base 15.0-3 x86_64", "pkg kernel-huge 5.15.161-1 x86_64",
                         "pkg glibc-zoneinfo 2025b-1_slack15.0 noarch"])
        self.assertNotIn("rpm", out)

    def test_apk(self):
        out = self.run_script("Linux", {"apk": "echo linux-lts-6.18.60-r0; echo musl-1.2.5-r9"})
        self.check(out, ["base pm apk", "pkg linux-lts 6.18.60-r0", "pkg musl 1.2.5-r9"])

    # moss's own lines, as aerynos printed them over ssh on 2026-11-10 (moss v0.26.10, 64070b2).
    MOSS = ("acl                                     2.4.0-6 - Access control list utilities\n"
            "bash                                  5.3.20-34 - GNU Bourne-Again Shell\n"
            "dbus-broker                               37-13 - Linux D-Bus Message Broker\n"
            "dracut                                   112-15 - dracut is an event driven initramfs infrastructure.\n"
            "systemd-boot                          261.4-107 - \n")

    def moss(self, listing):
        """A moss that knows its October 2026 words: `pkg list --installed` prints LISTING, and the
        old `list installed` fails as it does there."""
        return {"moss": "if [ \"$*\" = 'pkg list --installed' ]; then\ncat <<'EOF'\n" + listing + "EOF\nexit 0\nfi\n"
                        "echo \"error: unrecognized subcommand '$1'\" >&2\nexit 2"}

    def test_moss(self):
        out = self.run_script("Linux", self.moss(self.MOSS))
        self.check(out, ["base pm moss", "pkg acl 2.4.0-6", "pkg bash 5.3.20-34", "pkg dbus-broker 37-13",
                         "pkg dracut 112-15", "pkg systemd-boot 261.4-107"])
        self.assertEqual(len(out.splitlines()), 6, out)

    def test_moss_that_fails_is_unknown_alone(self):
        out = self.run_script("Linux", {"moss": "echo \"error: unrecognized subcommand 'list'\" >&2; exit 2"})
        self.assertEqual(out, "unknown moss pkg list --installed failed (exit status 2)\n")

    def test_moss_another_line_is_unknown_alone(self):
        # A header, the shape the old parser took for moss's, and a sync line.
        for extra in ("Installed packages:\n", "bash 5.3-2\n", "acl   2.4.0-6 => 2.4.1-7 - Access control list utilities\n"):
            out = self.run_script("Linux", self.moss(self.MOSS + extra))
            self.assertEqual(out, f"unknown moss pkg list --installed printed: {extra.strip()[:60]}\n")
            self.assertIsNone(VU.listing_lines(out))

    # eopkg's database directories, as the Solus 4.9 ISO has them (NAME-VERSION-RELEASE).
    def eopkg_dirs(self, *names):
        return [(f"/var/lib/eopkg/package/{n}/metadata.xml", "<PISI/>") for n in names]

    def test_eopkg(self):
        out = self.run_script("Linux", {"eopkg": "true"}, self.eopkg_dirs(
            "clr-boot-manager-3.6.0-39", "linux-current-6.18.21-333", "openssh-10.3_p1-64", "usysconf-epoch-1.0.0-26"))
        self.check(out, ["base pm eopkg", "pkg clr-boot-manager 3.6.0-39", "pkg linux-current 6.18.21-333",
                         "pkg openssh 10.3_p1-64", "pkg usysconf-epoch 1.0.0-26"])
        self.assertEqual(len(out.splitlines()), 5, out)

    def test_eopkg_another_name_is_unknown_alone(self):
        out = self.run_script("Linux", {"eopkg": "true"}, self.eopkg_dirs("linux-current-6.18.21-333", "stray"))
        self.assertEqual(out, "unknown eopkg package directory: stray\n")

    def test_moss_listing_nothing_is_unknown(self):
        self.assertEqual(self.run_script("Linux", self.moss("")), "unknown moss pkg list --installed listed nothing\n")

    def test_nixos(self):
        sysp = "/nix/store/aaaa-nixos-system-26.05"
        out = self.run_script("Linux", {
            "readlink": f"echo {sysp}",
            "nix-store": "echo /nix/store/bbbb-e2fsprogs-1.47.3-bin; echo /nix/store/cccc-e2fsprogs-1.47.3;"
                         " echo /nix/store/dddd-util-linux-2.41-lib; echo /nix/store/eeee-source"}, nixos=True)
        self.check(out, ["base pm nixos", f"nix-system {sysp}", "nix-pkg e2fsprogs 1.47.3", "nix-pkg util-linux 2.41"])
        self.assertEqual(out.count("nix-pkg e2fsprogs"), 1)
        self.assertNotIn("source", out)

    def freebsd(self, **extra):
        return dict({"sha256": 'echo "abc$2"', "freebsd-version": 'echo "15.1-RELEASE-$1"',
                     "zfs": "echo zfs-2.3.4-FreeBSD_g12; echo zfs-kmod-2.3.4", "pkg": 'case $1 in -N) exit 0;; query) echo "FreeBSD-runtime 15.1";; esac'},
                    **extra)

    def test_freebsd(self):
        out = self.run_script("FreeBSD", self.freebsd())
        self.check(out, ["base pm freebsd", "base kernel abc/boot/kernel/kernel", "base libc abc/lib/libc.so.7",
                         "base freebsd-version-k 15.1-RELEASE--k", "base zfs 2.3.4-FreeBSD_g12", "pkg FreeBSD-runtime 15.1"])

    def test_hardenedbsd_no_pkg_runs_no_pkg(self):
        out = self.run_script("FreeBSD", self.freebsd(**{
            "hbsd-update": "true", "pkg": 'case $1 in -N) exit 1;; *) echo should-not-run; exit 1;; esac'}))
        self.check(out, ["base pm hardenedbsd"])
        self.assertNotIn("should-not-run", out)

    def test_a_failed_base_read_is_unknown_alone(self):
        out = self.run_script("FreeBSD", self.freebsd(sha256="exit 1"))
        self.assertEqual(out.strip(), "unknown no sha256 of the kernel")

    def test_dragonfly(self):
        out = self.run_script("DragonFly", {"pkg": 'case $1 in -N) exit 0;; query) echo "bash 5.3";; esac'},
                              files=[("/var/db/bko-base", "cafe\n")])
        self.check(out, ["base pm dragonfly", "base bko-base cafe", "pkg bash 5.3"])

    def test_dragonfly_before_its_first_rebuild_has_no_base_line(self):
        out = self.run_script("DragonFly", {"pkg": 'case $1 in -N) exit 0;; query) echo "bash 5.3";; esac'})
        self.assertNotIn("bko-base", out)

    def test_openbsd(self):
        out = self.run_script("OpenBSD", {"syspatch": "echo 001_nfs; echo 002_x", "pkg_info": "echo quirks-7.14; echo python-3.12.9p0"})
        self.check(out, ["base pm openbsd", "syspatch 001_nfs", "base syspatch-count 2", "pkg quirks 7.14", "pkg python 3.12.9p0"])

    def test_openbsd_no_patches_yet(self):
        out = self.run_script("OpenBSD", {"syspatch": "true", "pkg_info": "true"})
        self.check(out, ["base syspatch-count 0"])

    def test_netbsd(self):
        out = self.run_script("NetBSD", {"cksum": "echo 'SHA512 (x) = feed'", "pkg_info": "echo pkgin-25.10.0"},
                              files=[("/var/db/bko-netbsd-daily.sha512", "x")])
        self.check(out, ["base pm netbsd", "base netbsd-daily feed", "pkg pkgin 25.10.0"])

    def test_alpinebsd(self):
        self.check(self.run_script("NetBSD", {"apk": "echo netbsd-base-11.1-r0"}), ["base pm alpinebsd", "pkg netbsd-base 11.1-r0"])

    # pkg list -Hv on omnios60 (2026-12-06) and an oi2610-style FMRI.
    PKG_HV = textwrap.dedent("""\
        pkg://omnios/consolidation/osnet/osnet-incorporation@0.5.11-151060.0:20261120T145318Z i--
        pkg://omnios/system/kernel@0.5.11-151060.0:20261022T131301Z                  i--
        pkg://omnios/release/name@0.5.11-151060.4:20261120T142635Z                   i--
        pkg://openindiana.org/system/file-system/zfs@0.5.11,5.11-2026.0.0.23456:20261030T101112Z i--
        """)

    def illumos(self, listing):
        return self.run_script("SunOS", {"pkg": f"[ \"$*\" = 'list -Hv' ] || exit 9\ncat <<'EOF'\n{listing}EOF"})

    def test_illumos(self):
        """The version with its timestamp: OmniOS republishes a fix at the same version."""
        out = self.illumos(self.PKG_HV)
        self.check(out, ["base pm illumos", "pkg consolidation/osnet/osnet-incorporation 0.5.11-151060.0:20261120T145318Z",
                         "pkg system/kernel 0.5.11-151060.0:20261022T131301Z", "pkg release/name 0.5.11-151060.4:20261120T142635Z",
                         "pkg system/file-system/zfs 0.5.11,5.11-2026.0.0.23456:20261030T101112Z"])
        self.assertEqual(len(out.splitlines()), 5, out)
        ls = FP.parse_pkgset(out)
        self.assertEqual((ls.kind, ls.unknown, ls.version(["system/kernel"])), ("illumos", None, "0.5.11-151060.0:20261022T131301Z"))
        new = self.illumos(self.PKG_HV.replace("20261022T131301Z", "20261130T231402Z"))
        self.assertTrue(VU.merge_decision(out, new, [])["pkg_changed"])

    def test_illumos_another_line_is_unknown_alone(self):
        for extra in ("system/kernel  0.5.11-151060.0 i--\n", "garbage\n"):
            out = self.illumos(self.PKG_HV + extra)
            self.assertEqual(out, f"unknown pkg list -Hv printed: {extra.strip()[:60]}\n")
            self.assertIsNone(VU.listing_lines(out))

    def test_illumos_listing_nothing_is_unknown(self):
        self.assertEqual(self.illumos(""), "unknown pkg list -Hv listed nothing\n")

    def test_haiku(self):
        out = self.run_script("Haiku", {}, files=[("/boot/system/packages/haiku-r1~beta6_hrev1-1-x86_64.hpkg", ""),
                                                  ("/boot/system/packages/bash-5.2-1-x86_64.hpkg", "")])
        self.check(out, ["base pm haiku", "pkg haiku r1~beta6_hrev1-1-x86_64", "pkg bash 5.2-1-x86_64"])

    def test_nothing_known_is_unknown(self):
        self.assertTrue(self.run_script("Plan9", {}).startswith("unknown"))
        self.assertTrue(self.run_script("Linux", {"apt-get": "true", "dpkg": "true", "dpkg-query": "exit 2"}).startswith("unknown dpkg-query failed"))


# --- fingerprint.py ----------------------------------------------------------------------------

class TestFingerprint(unittest.TestCase):
    def test_every_os_kind_builds(self):
        for g, kind in GUESTS.items():
            r = build(g)
            self.assertEqual(r["facts"]["os_kind"], kind, g)
            for d in (r["holt"]["digest"], r["stic"]["digest"], r["stic"]["fine"], r["facts"]["layout"]):
                self.assertRegex(d, r"^[0-9a-f]{64}$")
            self.assertTrue(r["facts"]["kernel"], g)
            self.assertTrue(r["facts"]["kernel_line"], g)
            self.assertTrue(r["facts"]["boot"] or r["facts"]["storage"], g)

    def test_kernel_lines(self):
        want = {"debian12": "6.1", "freebsd15": "15.1", "netbsd11": "11.1", "openbsd8": "8.0", "dragonfly6": "6.4",
                "omnios58": "r151058", "haiku6": "R1~beta6", "nixos2605": "6.18"}
        for g, line in want.items():
            self.assertEqual(build(g)["facts"]["kernel_line"], line, g)

    def test_the_kernels_each_kind_reads(self):
        d = dump_of("hardenedbsd15")
        r = build("hardenedbsd15", d)
        self.assertEqual(r["facts"]["kernel"], "3" * 64)     # its version string doesn't move
        self.assertEqual(build("freebsd15")["facts"]["kernel"], dump_of("freebsd15")["os"]["kernel_version"])
        self.assertEqual(build("debian12")["facts"]["kernel"], dump_of("debian12")["os"]["kernel_release"])

    def test_user_at_host_is_left_out(self):
        for g in ("netbsd11", "dragonfly6"):
            d1, d2 = dump_of(g), dump_of(g)
            base = re.sub(r"\S+:/\S+$", "", d1["os"]["kernel_version"]).rstrip()
            at = chr(64)                                # no address-shaped text in the repository
            d1["os"]["kernel_version"] = f"{base}  builder{at}one:/usr/obj/GENERIC"
            d2["os"]["kernel_version"] = f"{base}  other{at}two:/usr/src/sys"
            a, b = build(g, d1), build(g, d2)
            self.assertEqual(a["facts"]["kernel"], base.rstrip(), g)
            self.assertEqual(a["holt"]["digest"], b["holt"]["digest"], g)

    def test_stable_under_the_volatile_fields(self):
        for g in GUESTS:
            d = dump_of(g)
            a = build(g, d)
            e = copy.deepcopy(d)
            e["generated"] = "2030-01-01T00:00:00Z"
            e["tool"]["version"] = "9.9.9"
            e["host"]["hostname"] = "elsewhere"
            e["warnings"] = ["a warning"]
            b = build(g, e)
            self.assertEqual(a["holt"]["digest"], b["holt"]["digest"], g)
            self.assertEqual(a["stic"], b["stic"], g)

    def test_stable_under_usage_and_boot_order(self):
        d = dump_of("tumbleweed")
        ps = "base pm rpm\npkg e2fsprogs 0:1.47-1\npkg grub2-common 1:2.16-4\n"
        a = FP.layout(d, JUDGE)
        e = copy.deepcopy(d)
        moved = 0
        def walk(v):
            nonlocal moved
            if isinstance(v, dict):
                for k, x in v.items():
                    if k in ("mounted_at", "mounted_subvolumes") and isinstance(x, list) and len(x) > 1:
                        x.reverse()
                        moved += 1
                    elif k in ("used_bytes", "available_bytes", "free_blocks") and isinstance(x, int):
                        v[k] = x + 4096
                        moved += 1
                    else:
                        walk(x)
            elif isinstance(v, list):
                for x in v:
                    walk(x)
        walk(e)
        e["storage"]["mounts"].reverse()
        self.assertGreater(moved, 0)
        self.assertEqual(a, FP.layout(e, JUDGE))
        self.assertEqual(build("tumbleweed", d, ps)["facts"]["layout"], a)

    def test_stable_under_versions_in_the_dump(self):
        d = dump_of("debian12")
        a = FP.layout(d, JUDGE)
        e = copy.deepcopy(d)
        e["os"]["kernel_release"] = "9.9.9"
        e["boot"]["packages"]["grub-pc"] = "9"
        e["boot"]["kernels"]["installed"] = []
        self.assertEqual(a, FP.layout(e, JUDGE))

    def test_derived_storage_fields_leave_the_layout(self):
        # B2 of docs/design/bazzite.md: backup_sources, physical_root and a
        # mount's alias_of are worked out from the mounts and fstab.
        d = dump_of("tumbleweed")
        a = FP.layout(d, JUDGE)
        e = copy.deepcopy(d)
        ms = e["storage"]["mounts"]
        e["storage"]["physical_root"] = "/"
        e["storage"]["backup_sources"] = [{"path": m["target"], "from": m["target"], "device": m.get("device"),
                                           "fstype": m.get("fstype"), "source": m.get("source"), "subvol": None} for m in ms]
        ms[-1]["alias_of"] = ms[0]["target"]
        self.assertEqual(a, FP.layout(e, JUDGE))
        # The mounts themselves still count.
        ms[-1]["root"] = "/elsewhere"
        self.assertNotEqual(a, FP.layout(e, JUDGE))

    def test_two_boot_only_rules(self):
        d = dump_of("fedora44-raid") if (CORPUS / "fedora44-raid" / "src.json").exists() else None
        if d is None or not d["storage"].get("md_arrays"):
            self.skipTest("no md guest in the corpus")
        a = FP.layout(d, JUDGE)
        e = copy.deepcopy(d)
        for arr in e["storage"]["md_arrays"]:
            arr["md"]["array_state"] = "active" if arr["md"].get("array_state") != "active" else "clean"
        self.assertEqual(a, FP.layout(e, JUDGE))

    def test_layout_moves_on_a_structural_edit(self):
        d = dump_of("debian12")
        a = build("debian12", d)
        e = copy.deepcopy(d)
        p = e["storage"]["disks"][0]["partitions"][0]
        p["size_bytes"] = (p.get("size_bytes") or 0) + 1048576
        b = build("debian12", e)
        self.assertNotEqual(a["facts"]["layout"], b["facts"]["layout"])
        self.assertNotEqual(a["holt"]["digest"], b["holt"]["digest"])
        self.assertEqual(a["stic"], b["stic"])

    def test_stic_moves_only_by_a_minor(self):
        ps = pkgset_of("debian12")
        a = build("debian12", pkgset=ps)
        patch = build("debian12", pkgset=ps.replace("e2fsprogs 1.47.0-2", "e2fsprogs 1.47.1-1"))
        self.assertEqual(a["stic"]["digest"], patch["stic"]["digest"])
        self.assertNotEqual(a["stic"]["fine"], patch["stic"]["fine"])
        self.assertNotEqual(a["holt"]["digest"], patch["holt"]["digest"])
        minor = build("debian12", pkgset=ps.replace("e2fsprogs 1.47.0-2", "e2fsprogs 1.48.0-1"))
        self.assertNotEqual(a["stic"]["digest"], minor["stic"]["digest"])

    def test_stic_moves_by_the_kernel_line_zfs_and_lsm(self):
        ps = pkgset_of("debian13-zfs")
        d = dump_of("debian13-zfs")
        a = build("debian13-zfs", d, ps)
        self.assertEqual(a["facts"]["zfs"], "2.3.2-2")
        self.assertEqual(build("debian13-zfs", d, ps.replace("zfsutils-linux 2.3.2-2", "zfsutils-linux 2.3.9-1"))["stic"]["digest"], a["stic"]["digest"])
        self.assertNotEqual(build("debian13-zfs", d, ps.replace("zfsutils-linux 2.3.2-2", "zfsutils-linux 2.4.0-1"))["stic"]["digest"], a["stic"]["digest"])
        e = copy.deepcopy(d)
        e["os"]["kernel_release"] = "6.12.99-amd64"
        kpatch = build("debian13-zfs", e, ps)
        e["os"]["kernel_release"] = "6.13.1-amd64"
        kminor = build("debian13-zfs", e, ps)
        if a["facts"]["kernel_line"] == "6.12":
            self.assertEqual(kpatch["stic"]["digest"], a["stic"]["digest"])
            self.assertNotEqual(kpatch["stic"]["fine"], a["stic"]["fine"])
        self.assertNotEqual(kminor["stic"]["digest"], a["stic"]["digest"])
        ps2 = pkgset_of("debian12")
        b = build("debian12", pkgset=ps2)
        self.assertEqual(b["facts"]["lsm"], {"apparmor": "3.0.8-3"})
        self.assertEqual(build("debian12", pkgset=ps2.replace("apparmor 3.0.8-3", "apparmor 3.0.13-1"))["stic"]["digest"], b["stic"]["digest"])
        self.assertNotEqual(build("debian12", pkgset=ps2.replace("apparmor 3.0.8-3", "apparmor 4.1.0-1"))["stic"]["digest"], b["stic"]["digest"])

    def test_a_package_in_no_digest_moves_none(self):
        ps = pkgset_of("debian12")
        a = build("debian12", pkgset=ps)
        b = build("debian12", pkgset=ps.replace("hello 2.10-3", "hello 2.12-1"))
        self.assertEqual(a["holt"], b["holt"])
        self.assertEqual(a["stic"], b["stic"])

    def moved(self, g, a, b, *names):
        got = {n for n, x, y in (("holt", a["holt"]["digest"], b["holt"]["digest"]),
                                 ("stic", a["stic"]["digest"], b["stic"]["digest"]),
                                 ("fine", a["stic"]["fine"], b["stic"]["fine"])) if x != y}
        self.assertEqual(got, set(names), g)

    def test_a_changed_package_moves_the_right_digest(self):
        # Per OS kind: (guest, old text, new text, which digests move).
        cases = [
            ("debian12", "grub-pc 2.06-13+deb12u2", "grub-pc 2.06-13+deb12u3", ("holt",)),
            ("fedora44", "dracut 0:108-8.fc44.x86_64", "dracut 0:109-1.fc44.x86_64", ("holt",)),
            ("fedora44", "xfsprogs 0:6.17.0-1", "xfsprogs 0:6.18.0-1", ("holt", "stic", "fine")),
            ("arch", "mkinitcpio 42.2-1", "mkinitcpio 42.3-1", ("holt",)),
            ("alpine324", "mkinitfs 3.14.1-r0", "mkinitfs 3.14.2-r0", ("holt",)),
            ("void-musl", "dracut 112_1", "dracut 113_1", ("holt",)),
            ("void-musl", "attr-progs 2.5.2_1", "attr-progs 2.6.0_1", ("stic", "fine")),
            ("aerynos", "systemd-boot 261.4-107", "systemd-boot 261.5-108", ("holt",)),
            ("aerynos", "f2fs-tools 1.17.0-6", "f2fs-tools 1.18.0-1", ("holt", "stic", "fine")),
            ("nixos2605", "nix-pkg grub 2.12", "nix-pkg grub 2.14", ("holt",)),
            ("nixos2605", "bcachefs-tools 1.25.3", "bcachefs-tools 1.26.0", ("holt", "stic", "fine")),
            ("nixos2605", "bcachefs-tools 1.25.3", "bcachefs-tools 1.25.4", ("holt", "fine")),
            ("freebsd15", "base libc 22", "base libc 99", ("holt", "fine")),
            ("freebsd15", "FreeBSD-runtime 15.1p6", "FreeBSD-runtime 15.1p7", ("holt", "fine")),
            ("freebsd15", "base zfs 2.3.4", "base zfs 2.4.0", ("stic", "fine")),
            ("hardenedbsd15", "base libc 44", "base libc 99", ("holt", "fine")),
            ("ghostbsd26", "GhostBSD-runtime 26.2", "GhostBSD-runtime 26.3", ("holt", "fine")),
            ("netbsd11", "base netbsd-daily aaaa", "base netbsd-daily bbbb", ("holt", "fine")),
            ("alpinebsd", "netbsd-base 11.1-r0", "netbsd-base 11.1-r1", ("holt", "fine")),
            ("openbsd8", "syspatch 002_tmux", "syspatch 003_ssh", ("holt", "fine")),
            ("dragonfly6", "bko-base 832c", "bko-base 999c", ("holt", "fine")),
            ("omnios58", "system/kernel 0.5.11-151058.0", "system/kernel 0.5.11-151058.1", ("holt", "fine")),
            ("haiku6", "haiku r1~beta6_hrev59866_92", "haiku r1~beta6_hrev59999_1", ("holt", "fine")),
        ]
        for g, old, new, want in cases:
            ps = pkgset_of(g)
            self.assertIn(old, ps, g)
            self.moved((g, old), build(g, pkgset=ps), build(g, pkgset=ps.replace(old, new)), *want)

    def test_a_changed_kernel_string_moves_the_right_digest(self):
        for g, field in (("debian12", "kernel_release"), ("fedora44", "kernel_release"), ("arch", "kernel_release"),
                         ("alpine324", "kernel_release"), ("void-musl", "kernel_release"), ("aerynos", "kernel_release"),
                         ("nixos2605", "kernel_release"), ("freebsd15", "kernel_version"), ("ghostbsd26", "kernel_version"),
                         ("netbsd11", "kernel_version"), ("alpinebsd", "kernel_version"), ("openbsd8", "kernel_version"),
                         ("dragonfly6", "kernel_version"), ("omnios58", "kernel_version"), ("haiku6", "kernel_version")):
            d = dump_of(g)
            a = build(g, d)
            e = copy.deepcopy(d)
            if field == "kernel_release":              # the same line, another patch
                m = re.match(r"(\d+\.\d+)(.*)", d["os"][field])
                e["os"][field] = m[1] + ".999" + m[2]
            else:
                e["os"][field] = "X" + d["os"][field]
            self.moved(g, a, build(g, e), "holt", "fine")
        d = dump_of("hardenedbsd15")                   # only its kernel's sha256 is its kernel
        ps = pkgset_of("hardenedbsd15")
        self.moved("hbsd", build("hardenedbsd15", d, ps), build("hardenedbsd15", d, ps.replace("base kernel 33", "base kernel 77")), "holt", "fine")
        e = copy.deepcopy(d)
        e["os"]["kernel_version"] = "X"
        self.moved("hbsd", build("hardenedbsd15", d, ps), build("hardenedbsd15", e, ps))

    def test_a_new_release_moves_stic(self):
        for g, field, old, new in (("freebsd15", "kernel_release", "15.1", "15.2"), ("netbsd11", "kernel_release", "11.1", "11.2"),
                                   ("openbsd8", "kernel_release", "8.0", "8.1"), ("dragonfly6", "kernel_release", "6.4", "6.6"),
                                   ("omnios58", "version_id", "r151058", "r151060"), ("haiku6", "kernel_release", "beta6", "beta7")):
            d = dump_of(g)
            e = copy.deepcopy(d)
            self.assertIn(old, d["os"][field], g)
            e["os"][field] = d["os"][field].replace(old, new)
            self.assertNotEqual(build(g, d)["stic"]["digest"], build(g, e)["stic"]["digest"], g)

    def test_illumos_point_release_is_no_new_line(self):
        d = dump_of("omnios58")
        e = copy.deepcopy(d)
        e["os"]["version_id"] = "r151058z"
        self.assertEqual(build("omnios58", d)["stic"]["digest"], build("omnios58", e)["stic"]["digest"])

    def test_unknown_writes_none(self):
        for g in GUESTS:
            for ps in ("unknown\n", "unknown no listing for X\n", pkgset_of(g) + "unknown late\n", "", pkgset_of(g) + "garbage line here\n"):
                with self.assertRaises(FP.NoFingerprint, msg=(g, ps[:20])):
                    build(g, pkgset=ps)

    def test_a_field_with_no_line_behind_it_writes_none(self):
        for g, drop in (("debian12", r"^pkg .*\n"), ("freebsd15", r"^base kernel .*\n"), ("freebsd15", r"^base libc .*\n"),
                        ("hardenedbsd15", r"^base kernel .*\n"), ("netbsd11", r"^base netbsd-daily .*\n"),
                        ("alpinebsd", r"^pkg netbsd-.*\n"), ("openbsd8", r"^base syspatch-count .*\n"),
                        ("dragonfly6", r"^base bko-base .*\n"), ("omnios58", r"^pkg (entire|system/).*\n"),
                        ("haiku6", r"^pkg haiku.*\n"), ("nixos2605", r"^nix-pkg .*\n")):
            ps = re.sub(drop, "", pkgset_of(g), flags=re.M)
            with self.assertRaises(FP.NoFingerprint, msg=(g, drop)):
                build(g, pkgset=ps)
        for g, field in (("debian12", "kernel_release"), ("freebsd15", "kernel_version"), ("freebsd15", "kernel_release")):
            d = dump_of(g)
            d["os"][field] = None
            with self.assertRaises(FP.NoFingerprint, msg=(g, field)):
                build(g, d)

    def test_zfs_pool_without_a_version_writes_none(self):
        with self.assertRaises(FP.NoFingerprint):
            build("debian13-zfs", pkgset="base pm dpkg\npkg e2fsprogs 1.47.2-3\npkg grub-pc 2.12-9\n")
        ps = re.sub(r"^base zfs .*\n", "", pkgset_of("freebsd15"), flags=re.M)
        if FP.uses_zfs(dump_of("freebsd15")):
            with self.assertRaises(FP.NoFingerprint):
                build("freebsd15", pkgset=ps)

    def test_tool_is_no_digest_input(self):
        r = build("debian12")
        self.assertEqual(r["tool"], dump_of("debian12")["tool"]["version"])

    def test_several_versions_of_one_package(self):
        self.assertIn(",", build("fedora44")["facts"]["boot"]["kernel-core"])

    def test_aliases(self):
        f = build("void-musl")["facts"]["fixture"]
        self.assertEqual(f["attr"], "2.5.2_1")
        self.assertEqual(f["acl"], "2.3.2_1")
        self.assertEqual(build("arch")["facts"]["fixture"]["nilfs-tools"], "2.2.11-1")

    def test_minor_and_major(self):
        self.assertEqual(FP.minor("1:1.47.2-3+b1"), "1.47")
        self.assertEqual(FP.minor("v2.3.4"), "2.3")
        self.assertEqual(FP.minor("6.1.0-1,6.2.0-1"), "6.1,6.2")
        self.assertEqual(FP.minor("20261030-1.1"), "20261030")
        self.assertIsNone(FP.minor(None))
        self.assertEqual(FP.major("42.1-1.fc44"), "42")
        self.assertEqual(FP.major("1:4.1.0"), "4")

    def test_packages_are_boot_rs(self):
        # boot/packages.rs since 4720fec (RustAudit1 H4-09), pub(crate) there
        text = (REPO / "holt" / "src" / "boot" / "packages.rs").read_text()
        m = re.search(r"pub(?:\(crate\))? const PACKAGES: &\[&str\] = &\[(.*?)\];", text, re.S)
        self.assertIsNotNone(m, "holt/src/boot/packages.rs: no PACKAGES list")
        body = m[1]
        body = re.sub(r"//[^\n]*", "", body)     # its comments quote names too (Chimera's)
        self.assertEqual(sorted(re.findall(r'"([^"]+)"', body)), sorted(FP.PACKAGES))
        self.assertEqual(len(FP.PACKAGES), len(set(FP.PACKAGES)))
        self.assertLessEqual(FP.STORAGE, set(FP.PACKAGES))

    def test_rules(self):
        a, b = FP.file_sha(TESTVM / "update" / "fingerprint.py"), FP.file_sha(TESTVM / "holttest1d" / "judge.py")
        self.assertEqual(FP.rules_hash(), hashlib.sha256((a + b).encode()).hexdigest())

    def test_judge_is_only_read(self):
        before = FP.file_sha(TESTVM / "holttest1d" / "judge.py")
        build("debian12")
        self.assertEqual(before, FP.file_sha(TESTVM / "holttest1d" / "judge.py"))

    def test_cli(self):
        with tempfile.TemporaryDirectory() as t:
            d, p = os.path.join(t, "d.json"), os.path.join(t, "p")
            shutil.copy(CORPUS / "debian12" / "src.json", d)
            shutil.copy(FIX / "pkgset" / "debian12.txt", p)
            r = subprocess.run([sys.executable, "-B", str(TESTVM / "update" / "fingerprint.py"), d, p], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(json.loads(r.stdout)["holt"], build("debian12")["holt"])
            Path(p).write_text("unknown\n")
            r = subprocess.run([sys.executable, "-B", str(TESTVM / "update" / "fingerprint.py"), d, p], capture_output=True, text=True)
            self.assertEqual(r.returncode, 3)
            self.assertIn("no fingerprint", r.stderr)


class TestSnapcoreFacts(unittest.TestCase):
    """Ubuntu Core (ubuntu-core.md U4): fingerprint.py's snapcore kind, from pkgset.sh's snap and
    modeenv lines: no package of PACKAGES' at all."""

    LISTING = textwrap.dedent("""\
        base pm snapcore
        pkg console-conf 24.04.1+r79 24/stable -
        pkg core24 20240528+r423 latest/stable base,disabled
        pkg core24 20261022+r2307 latest/stable base
        pkg core20 20240911+r2434 latest/stable base
        pkg pc 24-0.1+r178 24/stable gadget,disabled
        pkg pc 24-0.1+r196 24/stable gadget
        pkg pc-kernel 6.8.0-149.149+r3908 24/stable kernel,components[7]
        pkg snapd 2.78+r28332 latest/stable snapd
        base snapcore-base core24_2307.snap
        base snapcore-gadget pc_196.snap
        base snapcore-current_kernels pc-kernel_3908.snap
        base snapcore-current_recovery_systems 20240603,bko-20261114
        """)
    DUMP = {"os": {"kernel_release": "6.8.0-149-generic", "kernel_version": "#149-Ubuntu SMP"}}

    def facts(self, text):
        return FP.read_facts(self.DUMP, FP.parse_pkgset(text))

    def test_boot_and_fixture(self):
        self.assertIn("snapcore", FP.LINUX_KINDS)
        f = self.facts(self.LISTING)
        self.assertEqual((f["kernel"], f["kernel_line"]), ("6.8.0-149-generic", "6.8"))
        self.assertEqual(f["boot"], {"modeenv:base": "core24_2307.snap", "modeenv:gadget": "pc_196.snap",
                                     "modeenv:current_kernels": "pc-kernel_3908.snap",
                                     "modeenv:current_recovery_systems": "20240603,bko-20261114",
                                     "core24": "20240528+r423,20261022+r2307", "pc": "24-0.1+r178,24-0.1+r196",
                                     "pc-kernel": "6.8.0-149.149+r3908", "snapd": "2.78+r28332"})
        # the base snap modeenv names, not hello's core20
        self.assertEqual(f["fixture"], {"base": "20240528+r423,20261022+r2307"})
        self.assertEqual(FP.stic_view(f)["fixture"], {"base": "20240528,20261022"})
        # a refreshed gadget at the same version moves the holt facts, not stic's
        g = self.facts(self.LISTING.replace("+r196", "+r201").replace("pc_196", "pc_201"))
        self.assertNotEqual(g["boot"], f["boot"])
        self.assertEqual(FP.stic_view(g), FP.stic_view(f))

    def test_a_missing_line_gives_none(self):
        for gone in ("base snapcore-gadget pc_196.snap\n", "pkg snapd 2.78+r28332 latest/stable snapd\n",
                     "base snapcore-current_recovery_systems 20240603,bko-20261114\n"):
            with self.assertRaises(FP.NoFingerprint, msg=gone):
                self.facts(self.LISTING.replace(gone, ""))
        self.assertEqual((FP.snap_name("pc-kernel_3908.snap"), FP.snap_name("x")), ("pc-kernel", None))


class TestSysupdateFacts(unittest.TestCase):
    """A systemd-sysupdate system (kde-linux.md K4): fingerprint.py's sysupdate kind, from pkgset.sh's
    three lines, which the listing's own code makes of stub tools (an unfinished version left out)."""

    LISTING = ("base pm sysupdate\nbase sysupdate-image kde-linux\nbase sysupdate-booted 202611270255\n"
               "base sysupdate-versions 202611270255,202611240254\n")
    DUMP = {"os": {"kernel_release": "7.2.11-arch1-1", "kernel_version": "#1 SMP"}}

    def facts(self, text):
        return FP.read_facts(self.DUMP, FP.parse_pkgset(text))

    def test_boot_and_fixture(self):
        self.assertIn("sysupdate", FP.LINUX_KINDS)
        f = self.facts(self.LISTING)
        self.assertEqual((f["os_kind"], f["kernel_line"]), ("sysupdate", "7.2"))
        self.assertEqual(f["boot"], {"sysupdate:image": "kde-linux", "sysupdate:booted": "202611270255",
                                     "sysupdate:versions": "202611270255,202611240254"})
        self.assertEqual(f["fixture"], {"image": "202611270255"})
        for line in self.LISTING.splitlines(True)[1:]:
            with self.assertRaises(FP.NoFingerprint, msg=line):
                self.facts(self.LISTING.replace(line, ""))

    def test_pkgset_lists_finished_versions(self):
        d = Path(tempfile.mkdtemp(prefix="t2-sysupdate-"))
        self.addCleanup(shutil.rmtree, d, True)
        sysupdate_stub(d / "sysupdate", {"3": "partial", "2": "", "1": "incomplete"})
        (d / "os-release").write_text('IMAGE_ID="kde-linux"\nIMAGE_VERSION="2"\n')
        text = (TESTVM / "update" / "pkgset.sh").read_text()
        fn = re.search(r"^pkg_sysupdate\(\) \{\n.*?^\}\n", text, re.M | re.S)[0]
        fn = fn.replace("/usr/lib/systemd/systemd-sysupdate", str(d / "sysupdate")).replace("/etc/os-release", str(d / "os-release"))
        lines = re.search(r"^lines\(\).*$", text, re.M)[0]
        r = subprocess.run(["sh", "-c", f"{lines}\nfail() {{ echo \"FAIL $*\"; exit 1; }}\n{fn}pkg_sysupdate\n"],
                           capture_output=True, text=True)
        self.assertEqual(r.stdout.splitlines(), ["base sysupdate-image kde-linux", "base sysupdate-booted 2",
                                                 "base sysupdate-versions 2,1"], r.stderr)


class TestOpenSuseNames(unittest.TestCase):
    def test_btrfsprogs_is_the_fixture_tool(self):
        self.assertEqual(build("tumbleweed")["facts"]["fixture"]["btrfs-progs"], "0:6.17-1.1.x86_64")

    def test_its_minor_moves_stic_and_its_patch_only_fine(self):
        base = pkgset_of("tumbleweed")
        a = build("tumbleweed")
        minor = build("tumbleweed", pkgset=base.replace("btrfsprogs 0:6.17-1.1", "btrfsprogs 0:6.18-1.1"))
        self.assertNotEqual(a["stic"]["digest"], minor["stic"]["digest"])
        patch = build("tumbleweed", pkgset=base.replace("btrfsprogs 0:6.17-1.1", "btrfsprogs 0:6.17-2.1"))
        self.assertEqual(a["stic"]["digest"], patch["stic"]["digest"])
        self.assertNotEqual(a["stic"]["fine"], patch["stic"]["fine"])


class TestWasAndRules(unittest.TestCase):
    def rec(self, ps=None):
        return build("debian12", pkgset=ps)

    def test_sidecar_shape(self):
        s = FP.sidecar(self.rec(), "g" * 64, "update", "2026-11-10T00:00:00Z")
        self.assertEqual(s["v"], 1)
        self.assertEqual(s["generation"], "g" * 64)
        self.assertEqual(s["source"], "update")
        self.assertEqual(s["holt"]["was"], [])
        self.assertEqual(s["stic"]["was"], [])
        self.assertEqual(sorted(s["stic"]), ["digest", "fine", "was"])
        self.assertEqual(s["rules"], FP.rules_hash())

    def test_was_carries_over_at_an_equal_digest(self):
        s = FP.sidecar(self.rec(), "g", "update", "t")
        s["holt"]["was"] = ["old1"]
        s["stic"]["was"] = ["old2"]
        n = FP.sidecar(self.rec(), "h", "update", "t2", s)
        self.assertEqual(n["holt"]["was"], ["old1"])
        self.assertEqual(n["stic"]["was"], ["old2"])

    def test_was_is_emptied_by_a_new_digest(self):
        s = FP.sidecar(self.rec(), "g", "update", "t")
        s["holt"]["was"] = ["old1"]
        s["stic"]["was"] = ["old2"]
        ps = pkgset_of("debian12").replace("grub-pc 2.06-13+deb12u2", "grub-pc 2.06-14")
        n = FP.sidecar(self.rec(ps), "h", "update", "t2", s)
        self.assertEqual(n["holt"]["was"], [])
        self.assertEqual(n["stic"]["was"], ["old2"])      # no minor moved: its digest is the same

    def test_reproject_unchanged(self):
        d, ps = dump_of("debian12"), pkgset_of("debian12")
        s = FP.sidecar(build("debian12"), "g", "probe", "t")
        s["holt"]["was"] = ["x"]
        n = FP.reproject(s, d, ps, JUDGE)
        self.assertEqual(n["holt"], s["holt"])
        self.assertEqual(n["generation"], "g")
        self.assertEqual(n["source"], "probe")

    def test_reproject_a_moved_digest_goes_in_was(self):
        d, ps = dump_of("debian12"), pkgset_of("debian12")
        s = FP.sidecar(build("debian12"), "g", "probe", "t")
        s["rules"] = "old-rules"
        s["holt"] = {"digest": "e" * 64, "was": ["d" * 64]}
        s["stic"] = {"digest": "f" * 64, "fine": "a" * 64, "was": []}
        n = FP.reproject(s, d, ps, JUDGE)
        self.assertEqual(n["holt"]["was"], ["d" * 64, "e" * 64])
        self.assertEqual(n["stic"]["was"], ["f" * 64])
        self.assertEqual(n["holt"]["digest"], build("debian12")["holt"]["digest"])
        self.assertEqual(n["rules"], FP.rules_hash())


class FakeGuest:
    def __init__(self, name="g1", images=("g1.qcow2",), d=None):
        self.name, self.images, self.dir = name, list(images), Path(d or "/nonexistent")
        self.notes, self.log = [], io.StringIO()
        self.log.name = "update.log"
        self.serial_path = self.dir / "serial.log"
        self.journal_path = self.dir / "journal.log"

    def note(self, m):
        self.notes.append(m)

    def path(self, img):
        return f"/orig/{img}"

    def ssh_cmd(self, port, *remote, connect_timeout=None):
        return ["true"]


class World(TempDir):
    """VU's globals pointed at a temp tree, on an imaginary first host."""

    def setUp(self):
        super().setUp()
        self.work = self.tmp / "work"
        self.vms = self.work / "vms"
        self.vms.mkdir(parents=True)
        self.root = self.tmp / "state"
        # CACHES fresh and empty: a main() run by another test on the real tree may have filled it
        for name, value in (("WORK", self.work), ("VMS", self.vms), ("RAM_BASE", self.tmp / "ram"), ("say", lambda *a: None),
                            ("CACHES", []), ("caches_down", set())):
            p = mock.patch.object(VU, name, value)
            p.start()
            self.addCleanup(p.stop)
        (self.tmp / "ram").mkdir()
        env = mock.patch.dict(os.environ, {"T2_HOST_ROOT": str(self.root)})
        env.start()
        self.addCleanup(env.stop)
        for var in ("VM_UPDATE_RAM", "VM_UPDATE_ROUND", "VM_UPDATE_FREE_KIB", "VM_UPDATE_LIMIT_KIB", "T2_WORK", "T2_CELLS", "WEAR_TAG", "T2_RUN"):
            os.environ.pop(var, None)

    def guest_dir(self, name="g1", image="g1.qcow2"):
        d = self.vms / name
        d.mkdir(parents=True, exist_ok=True)
        (d / image).write_text("image")
        return d


class TestSidecarsAndReproject(World):
    def test_a_sidecar_of_another_generation_counts_for_nothing(self):
        self.assertFalse(VU.sidecar_current({"generation": "a"}, "b"))
        self.assertFalse(VU.sidecar_current(None, "b"))
        self.assertFalse(VU.sidecar_current({"generation": "a"}, None))
        self.assertTrue(VU.sidecar_current({"generation": "b"}, "b"))

    def test_reproject_rewrites_on_all_hosts(self):
        g = FakeGuest(d=self.guest_dir())
        d, ps = dump_of("debian12"), pkgset_of("debian12")
        old = FP.sidecar(build("debian12"), "gen1", "update", "t")
        old["holt"]["digest"], old["rules"] = "e" * 64, "old"
        VU.write_json(None, "g1", VU.FP_FILE, old)
        VU.save_dump(g, "gen1", json.dumps(d).encode(), ps)
        msg = VU.reproject(g, [None])
        self.assertIn("holt", msg)
        new = json.loads((self.vms / "g1" / VU.FP_FILE).read_text())
        self.assertEqual(new["holt"]["was"], ["e" * 64])
        self.assertEqual(new["rules"], FP.rules_hash())

    def test_reproject_needs_the_dump(self):
        g = FakeGuest(d=self.guest_dir())
        VU.write_json(None, "g1", VU.FP_FILE, FP.sidecar(build("debian12"), "gen1", "update", "t"))
        with self.assertRaisesRegex(VU.Failed, "no stored dump"):
            VU.reproject(g, [None])

    def test_reproject_without_a_sidecar(self):
        self.assertIn("no fingerprint", VU.reproject(FakeGuest(d=self.guest_dir()), [None]))

    def test_reproject_with_no_fingerprint_by_todays_rules_removes_it(self):
        g = FakeGuest(d=self.guest_dir())
        VU.write_json(None, "g1", VU.FP_FILE, FP.sidecar(build("debian12"), "gen1", "update", "t"))
        VU.save_dump(g, "gen1", json.dumps(dump_of("debian12")).encode(), "unknown\n")
        self.assertIn("generation stands in", VU.reproject(g, [None]))
        self.assertFalse((self.vms / "g1" / VU.FP_FILE).exists())

    def test_dumps_are_private(self):
        g = FakeGuest(d=self.guest_dir())
        VU.save_dump(g, "gen1", b"{}", "base pm dpkg\n")
        d = self.root / "guest-dumps" / "g1"
        self.assertEqual(stat.S_IMODE(d.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE(d.parent.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE((d / "gen1.json").stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE((d / "gen1.pkgset").stat().st_mode), 0o600)


class TestCaches(World):
    """The sidecar on the vm-store caches (2026-12-01: vm-store never carries image-fingerprint.json,
    so Chopin keyed t2's cells by its digest and every cache by the generation).  Each cache is a
    home of its own, its vms/g1 a link into a live dir, as vm-store link makes it."""

    def setUp(self):
        super().setUp()
        self.d = self.guest_dir()
        (self.d / VU.STATE_FILE).write_text(json.dumps({"generation": "gen1"}))
        self.homes, self.ssh = {}, []
        for host, gen in (("cache1", "gen1"), ("cache2", "gen2"), ("cache3", None)):
            home = self.tmp / host
            (home / "backotter-work" / "vms").mkdir(parents=True)
            if gen:
                live = home / "bko-cache" / "live" / "g1" / "v1" / "g1"
                live.mkdir(parents=True)
                (live / VU.STATE_FILE).write_text(json.dumps({"generation": gen}))
                (home / "backotter-work" / "vms" / "g1").symlink_to(live)
            self.homes[host] = home
        real = VU.on_host

        def on_host(host, script, *args, input=None):
            if host is None:
                return real(None, script, *args, input=input)
            self.ssh.append(host)
            if host not in self.homes:
                e = VU.Failed(f"on {host}: ssh: connect to host {host}: No route to host")
                e.status = 255
                raise e
            r = subprocess.run(["bash", "-c", script, "bash", *args], input=input, capture_output=True, text=True,
                               cwd=self.homes[host])
            if r.returncode:
                raise VU.Failed(r.stderr)
            return r.stdout
        for name, value in (("on_host", on_host), ("REMOTE_VMS", "backotter-work/vms"),
                            ("CACHES", ["cache1", "cache2", "cache3", "down4"]), ("caches_down", set())):
            x = mock.patch.object(VU, name, value)
            x.start()
            self.addCleanup(x.stop)
        self.g = FakeGuest(d=self.d)

    def side_on(self, host):
        p = self.homes[host] / "bko-cache" / "live" / "g1" / "v1" / "g1" / VU.FP_FILE
        return json.loads(p.read_text()) if p.exists() else None

    def test_a_probes_sidecar_reaches_the_cache_at_its_generation_alone(self):
        VU.write_sidecars(self.g, [None], build("debian12"), "gen1", "probe")
        here = json.loads((self.d / VU.FP_FILE).read_text())
        self.assertEqual(self.side_on("cache1"), here)
        self.assertIsNone(self.side_on("cache2"))
        self.assertFalse((self.homes["cache3"] / "backotter-work" / "vms" / "g1").exists())
        note = self.g.notes[-1]
        self.assertIn("written on cache(s) cache1", note)
        for why in ("cache2 (at gen2)", "cache3 (no copy)", "down4 (", "No route to host"):
            self.assertIn(why, note)

    def test_a_cache_down_is_asked_once_a_run(self):
        VU.write_sidecars(self.g, [None], build("debian12"), "gen1", "probe")
        VU.write_sidecars(self.g, [None], build("debian12"), "gen1", "probe")
        self.assertEqual(self.ssh.count("down4"), 1)
        self.assertEqual(self.ssh.count("cache2"), 2)

    def test_no_caches_no_ssh(self):
        with mock.patch.object(VU, "CACHES", []):
            VU.write_sidecars(self.g, [None], build("debian12"), "gen1", "probe")
        self.assertEqual(self.ssh, [])
        self.assertEqual(self.g.notes, [])

    def stored(self, listing):
        VU.write_json(None, "g1", VU.FP_FILE, FP.sidecar(build("debian12"), "gen1", "update", "t"))
        VU.save_dump(self.g, "gen1", json.dumps(dump_of("debian12")).encode(), listing)
        for host, gen in (("cache1", "gen1"), ("cache2", "gen2")):
            VU.write_json(host, "g1", VU.FP_FILE, {"generation": gen})

    def test_reproject_reaches_the_caches(self):
        self.stored(pkgset_of("debian12"))
        VU.reproject(self.g, [None])
        self.assertEqual(self.side_on("cache1"), json.loads((self.d / VU.FP_FILE).read_text()))
        self.assertEqual(self.side_on("cache2"), {"generation": "gen2"})

    def test_reprojects_removal_reaches_the_caches(self):
        self.stored("unknown\n")
        self.assertIn("generation stands in", VU.reproject(self.g, [None]))
        self.assertIsNone(self.side_on("cache1"))
        self.assertEqual(self.side_on("cache2"), {"generation": "gen2"}, "another generation's is left alone")
        self.assertIn("removed on cache(s) cache1", self.g.notes[-1])

    def test_sync(self):
        side = FP.sidecar(build("debian12"), "gen1", "probe", "t")
        VU.write_json(None, "g1", VU.FP_FILE, side)
        self.assertIn("written on cache(s) cache1", VU.sync_fingerprints(self.g))
        self.assertEqual(self.side_on("cache1"), side)
        self.assertEqual(VU.current_sidecars(), ["g1"])

    def test_sync_of_a_sidecar_of_another_generation_copies_nothing(self):
        VU.write_json(None, "g1", VU.FP_FILE, FP.sidecar(build("debian12"), "gen0", "probe", "t"))
        self.assertIn("nothing to sync", VU.sync_fingerprints(self.g))
        self.assertEqual(self.ssh, [])
        self.assertEqual(VU.current_sidecars(), [])

    def test_finish_carries_its_pendings_fingerprint(self):
        side = {"generation": "gen1", "holt": {"digest": "d"}}
        VU.write_json(None, "g1", VU.PENDING_FILE, {"overlays": {}, "fingerprint": side})
        state = {None: {"updates": 2, "generation": "gen1"}}
        with mock.patch.object(VU, "busy", lambda *a: []), mock.patch.object(VU, "merge_on", lambda g, h, p: None), \
                mock.patch.object(VU, "check_hosts", lambda g, h, start: state):
            VU.finish(self.g, [None])
        self.assertEqual(self.side_on("cache1"), side)

    def test_a_merge_carries_its_fingerprint(self):
        # ship_and_commit's success: the same sidecar its pending carried, at the new generation
        got = []
        overlay = self.d / "o"
        overlay.write_text("overlay")
        self.g.path = lambda img: "/orig"
        states = {None: {"generation": "a" * 64, "updates": 1, "sha256": {"g1.qcow2": "s"}}}
        with mock.patch.object(VU, "to_caches", lambda g, side, gen: got.append((side, gen))), \
                mock.patch.object(VU, "sha256_on", lambda h, p: "sum"), \
                mock.patch.object(VU, "check_hosts", lambda g, h, start, exclude=None, ref=None: states), \
                mock.patch.object(VU, "merge_on", lambda g, h, p: None), \
                mock.patch.object(VU, "fingerprint_mod", lambda: FP):
            gen = VU.ship_and_commit(self.g, [None], {"/orig": str(overlay)}, states, build("debian12"), None, None)
        self.assertEqual(len(got), 1)
        self.assertEqual((got[0][0]["generation"], got[0][1]), (gen, gen))


class TestCacheHosts(TempDir):
    TABLE = types.SimpleNamespace(with_role=lambda role: {"cache": ("cinqcent", "cage", "czerny")}.get(role, ()),
                                  addr=lambda h: f"{h}.local")

    def caches(self, named, others=(), me="cage"):
        with mock.patch.object(VU, "HOSTS_TABLE", self.TABLE), mock.patch.object(VU, "real_tree", lambda w: True), \
                mock.patch.object(VU.socket, "gethostname", lambda: me):
            return VU.cache_hosts(named, list(others))

    def test_the_enabled_caches_but_this_host_and_the_others(self):
        self.assertEqual(self.caches(False, me="chopin"), ["cinqcent.local", "cage.local", "czerny.local"])
        self.assertEqual(self.caches(False, ["czerny.local"], me="cage.local"), ["cinqcent.local"])

    def test_none_with_hosts_named(self):
        self.assertEqual(self.caches(True), [])

    def test_none_in_a_world(self):
        with mock.patch.object(VU, "HOSTS_TABLE", self.TABLE), mock.patch.object(VU, "WORK", self.tmp):
            self.assertEqual(VU.cache_hosts(False, []), [])

    def main(self, *argv, real=True, first=True):
        seen = []

        def update(name, args, hosts):
            seen.append((name, list(VU.CACHES)))
            return "ok"
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["vm-update", *argv]), mock.patch.object(VU, "update", update), \
                mock.patch.object(VU, "HOSTS_TABLE", self.TABLE), mock.patch.object(VU, "real_tree", lambda w: real), \
                mock.patch.object(VU, "on_first_host", lambda: first), mock.patch.object(VU, "CACHES", []), \
                mock.patch.object(VU.socket, "gethostname", lambda: "chopin"), \
                mock.patch.object(VU, "VMS", self.tmp / "vms"), mock.patch.dict(os.environ, {"VM_UPDATE_REMOTE_VMS": "w/vms"}), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            for v in ("T2_HOST_ROOT", "T2_WORK"):
                os.environ.pop(v, None)
            try:
                rc = VU.main()
            except SystemExit as e:
                rc = e.code
        return rc, seen, out.getvalue()

    def test_main_adds_the_caches_on_the_real_tree_alone(self):
        rc, seen, _ = self.main("--reproject", "g1")
        self.assertEqual((rc, seen), (0, [("g1", ["cinqcent.local", "cage.local", "czerny.local"])]))
        rc, seen, _ = self.main("--hosts", "", "--reproject", "g1")
        self.assertEqual((rc, seen), (0, [("g1", [])]))
        rc, seen, _ = self.main("--reproject", "g1", real=False)
        self.assertEqual((rc, seen), (0, [("g1", [])]))

    def test_sync_defaults_to_the_current_sidecars(self):
        for name, gen in (("a", "x"), ("b", "y"), ("c", None)):
            (self.tmp / "vms" / name).mkdir(parents=True)
            (self.tmp / "vms" / name / VU.STATE_FILE).write_text(json.dumps({"generation": "x"}))
            if gen:
                (self.tmp / "vms" / name / VU.FP_FILE).write_text(json.dumps({"generation": gen}))
        rc, seen, _ = self.main("--sync-fingerprints")
        self.assertEqual((rc, [n for n, _ in seen]), (0, ["a"]))
        rc, seen, _ = self.main("--sync-fingerprints", "b", "c")
        self.assertEqual([n for n, _ in seen], ["b", "c"])

    def test_sync_is_refused_off_the_real_tree_and_elsewhere_and_with_hosts(self):
        for kw in ({"real": False}, {"first": False}):
            rc, seen, out = self.main("--sync-fingerprints", "g1", **kw)
            self.assertEqual((rc, seen), (1, []), kw)
            self.assertIn("only on the real tree", out)
        rc, seen, out = self.main("--hosts", "", "--sync-fingerprints", "g1")
        self.assertEqual((rc, seen), (2, []))
        rc, seen, out = self.main("--reproject", "--sync-fingerprints", "g1")
        self.assertEqual(rc, 2)


# --- the fleet lock ----------------------------------------------------------------------------

DRIVER = """
import importlib.machinery, importlib.util, os, sys, json
from pathlib import Path
loader = importlib.machinery.SourceFileLoader("vmu", {path!r})
spec = importlib.util.spec_from_loader(loader.name, loader)
VU = importlib.util.module_from_spec(spec)
loader.exec_module(VU)
VU.VMS = Path({vms!r})
VU.on_first_host = lambda: True
VU.HEARTBEAT_TIMEOUT = float(os.environ.get("HEARTBEAT", "30"))
what = sys.argv[1]
if what == "hold":
    sys.exit(VU.hold_fleet_lock(sys.argv[2]))
run = None if what == "ex" else sys.argv[2]
try:
    keep = VU.take_fleet_lock(run)
except VU.Failed as e:
    print("refused:", e, flush=True)
    sys.exit(e.rc)
print("got", flush=True)
sys.stdin.read()
"""


class TestFleetLock(World):
    def setUp(self):
        super().setUp()
        self.procs = []
        self.script = self.tmp / "driver.py"
        self.script.write_text(DRIVER.format(path=str(TESTVM / "vm-update"), vms=str(self.vms)))

    def tearDown(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
            p.wait()
            for s in (p.stdin, p.stdout):
                if s:
                    s.close()

    def start(self, *argv, env=None):
        p = subprocess.Popen([sys.executable, "-B", str(self.script), *argv], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True, env=dict(os.environ, **(env or {})))
        self.procs.append(p)
        return p

    def hold(self, run="t2v-1", env=None):
        p = self.start("hold", run, env=env)
        self.assertEqual(p.stdout.readline().strip(), "held")
        return p

    def job(self, run="t2v-1"):
        p = self.start("sh", run)
        self.assertEqual(p.stdout.readline().strip(), "got")
        return p

    def end(self, p):
        p.stdin.close()
        p.stdin = None
        p.wait(10)

    def refused(self, *argv):
        p = self.start(*argv)
        line = p.stdout.readline()
        self.assertTrue(line.startswith("refused:"), line)
        p.wait(10)
        return line

    def test_by_hand_alone(self):
        self.end(self._ok("ex"))

    def _ok(self, *argv):
        p = self.start(*argv)
        self.assertEqual(p.stdout.readline().strip(), "got")
        return p

    def test_by_hand_refused_under_a_held_shared_lock(self):
        h = self.hold()
        line = self.refused("ex")
        self.assertIn("t2v-1", line)
        self.assertIn("held", line)
        self.end(h)

    def test_the_round_file_names_the_run(self):
        h = self.hold("t2v-77")
        self.assertEqual((self.vms / VU.FLEET_ROUND).read_text().strip(), "t2v-77")
        self.end(h)

    def test_second_round_refused(self):
        h = self.hold()
        p = self.start("hold", "t2v-2")
        self.assertEqual(p.wait(10), 75)
        self.assertEqual((self.vms / VU.FLEET_ROUND).read_text().strip(), "t2v-1")
        self.end(h)

    def test_a_by_hand_driver_keeps_a_round_out(self):
        d = self._ok("ex")
        p = self.start("hold", "t2v-1")
        self.assertEqual(p.wait(10), 75)
        self.end(d)

    def test_two_jobs_share_it(self):
        h = self.hold()
        a, b = self.job(), self.job()
        self.end(a)
        self.end(b)
        self.end(h)

    def test_a_job_with_the_wrong_round_refused(self):
        h = self.hold("t2v-1")
        self.assertIn("t2v-1", self.refused("sh", "t2v-other"))
        self.end(h)

    def test_a_job_with_no_round_refused(self):
        self.assertIn("none", self.refused("sh", "t2v-1"))

    def test_the_holders_death_leaves_the_jobs_lock(self):
        h = self.hold()
        j = self.job()
        h.kill()
        h.wait()
        self.refused("ex")
        p = self.start("hold", "t2v-2")
        self.assertEqual(p.wait(10), 75)
        self.end(j)
        n = self.hold("t2v-2")
        self.end(n)

    def test_heartbeat_keeps_it_and_silence_lets_go(self):
        h = self.hold(env={"HEARTBEAT": "1.5"})
        for _ in range(3):
            time.sleep(0.8)
            h.stdin.write("beat\n")
            h.stdin.flush()
        self.assertIsNone(h.poll())
        self.assertEqual(h.wait(6), 75)
        n = self.hold("t2v-2")
        self.end(n)

    def test_end_of_input_lets_go(self):
        h = self.hold()
        h.stdin.close()
        h.stdin = None
        self.assertEqual(h.wait(10), 0)

    def assert_round_gone(self, run="t2v-1"):
        self.assertFalse((self.vms / VU.FLEET_ROUND).exists(), "the round's name outlived its holder")
        self.assertIn("none", self.refused("sh", run))   # a later job of the round fails its check

    def test_the_round_file_goes_at_end_of_input(self):
        h = self.hold()
        self.end(h)
        self.assertEqual(h.returncode, 0)
        self.assert_round_gone()

    def test_the_round_file_goes_on_silence(self):
        h = self.hold(env={"HEARTBEAT": "0.5"})
        self.assertEqual(h.wait(6), 75)
        self.assert_round_gone()

    def test_the_round_file_goes_on_term_and_hup(self):
        for sig in (signal.SIGTERM, signal.SIGHUP):
            h = self.hold()
            h.send_signal(sig)
            self.assertEqual(h.wait(10), 75)
            self.assert_round_gone()

    def test_a_running_job_keeps_its_lock_when_the_round_file_goes(self):
        h = self.hold()
        j = self.job()
        self.end(h)
        self.assertFalse((self.vms / VU.FLEET_ROUND).exists())
        self.refused("ex")                          # the job still holds it shared
        self.end(j)
        self.end(self._ok("ex"))

    def test_another_rounds_file_is_left_alone(self):
        VU.clear_round(self.vms / VU.FLEET_ROUND, "t2v-1")   # no file: nothing to do
        (self.vms / VU.FLEET_ROUND).write_text("t2v-2\n")
        VU.clear_round(self.vms / VU.FLEET_ROUND, "t2v-1")
        self.assertEqual((self.vms / VU.FLEET_ROUND).read_text().strip(), "t2v-2")

    def test_a_bad_run_id(self):
        self.assertEqual(VU.hold_fleet_lock("a b"), 2)


# --- RAM -----------------------------------------------------------------------------------------

class TestRam(World):
    def reserve(self, *rows):
        (VU.RAM_BASE / ".reserve").write_text("".join(f"{p} {d} 3 - reserve x\n" for p, d in rows))

    def ismounted(self, yes=True):
        p = mock.patch.object(VU.os.path, "ismount", lambda path: yes)
        p.start()
        self.addCleanup(p.stop)

    def test_unset_is_beside_the_image(self):
        g = FakeGuest(d=self.guest_dir())
        self.assertEqual(VU.overlay_dir(g), g.dir)
        self.assertIsNone(VU.ram_gib())

    def test_bad_values(self):
        for v in ("x", "0", "-1"):
            with mock.patch.dict(os.environ, {"VM_UPDATE_RAM": v}):
                with self.assertRaises(VU.Failed):
                    VU.ram_gib()

    def test_requires_an_ancestors_reservation(self):
        self.ismounted()
        with self.assertRaisesRegex(VU.Failed, "RAM requires an ancestor's reservation"):
            VU.require_reservation(1)
        self.reserve((1, 8))                            # init: an ancestor, never counted
        with self.assertRaisesRegex(VU.Failed, "RAM requires an ancestor's reservation"):
            VU.require_reservation(1)

    def test_a_row_of_someone_elses_is_no_reservation(self):
        self.ismounted()
        other = subprocess.Popen(["sleep", "30"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        self.reserve((other.pid, 8))
        with self.assertRaisesRegex(VU.Failed, "RAM requires an ancestor's reservation"):
            VU.require_reservation(1)

    def test_a_parents_row_will_do(self):
        self.ismounted()
        self.reserve((os.getppid(), 4))
        self.assertEqual(VU.require_reservation(3), os.getppid())

    def test_ones_own_row_will_do(self):
        self.ismounted()
        self.reserve((os.getpid(), 4))
        self.assertEqual(VU.require_reservation(4), os.getpid())

    def test_a_dead_rows_no_reservation(self):
        self.ismounted()
        with mock.patch.object(VU, "pid_alive", lambda p: False):
            self.reserve((os.getpid(), 4))
            with self.assertRaises(VU.Failed):
                VU.require_reservation(1)

    def test_more_than_reserved(self):
        self.ismounted()
        self.reserve((os.getpid(), 2))
        with self.assertRaisesRegex(VU.Failed, "more than"):
            VU.require_reservation(3)

    def test_not_mounted(self):
        self.ismounted(False)
        self.reserve((os.getpid(), 4))
        with self.assertRaisesRegex(VU.Failed, "mounted"):
            VU.require_reservation(1)

    def test_non_default_ram_dir(self):
        tag = hashlib.sha256(os.path.realpath(self.vms).encode()).hexdigest()[:8]
        self.assertEqual(VU.ram_dir_of("g1"), VU.RAM_BASE / f"vm-update.{tag}.g1")

    def test_default_ram_dir(self):
        with mock.patch.dict(os.environ, {"HOME": str(self.tmp)}):
            (self.tmp / "backotter-work").mkdir()
            with mock.patch.object(VU, "VMS", self.tmp / "backotter-work" / "vms"):
                self.assertEqual(VU.ram_dir_of("g1"), VU.RAM_BASE / "vm-update.g1")

    def test_run_folder_goes_in_the_ram_dir(self):
        with mock.patch.dict(os.environ, {"VM_UPDATE_RAM": "2"}):
            d = VU.overlay_dir(FakeGuest(d=self.guest_dir()))
        self.assertEqual(d, VU.ram_dir_of("g1"))
        self.assertTrue(d.is_dir())

    def test_busy_script_looks_in_both_ram_dirs(self):
        self.assertIn('/mnt/bko-ram/vm-update."$guest"/*.qcow2', VU.BUSY_SCRIPT)
        self.assertIn('/mnt/bko-ram/vm-update.????????."$guest"/*.qcow2', VU.BUSY_SCRIPT)


class TestOverrun(unittest.TestCase):
    GIB = 1048576

    def test_within_it(self):
        self.assertIsNone(VU.overrun_why(2 * self.GIB, 2, 20 * self.GIB, 0))

    def test_past_the_margin_of_one_gib(self):
        self.assertIsNone(VU.overrun_why(3 * self.GIB, 2, 20 * self.GIB, 0))
        self.assertIn("past the limit", VU.overrun_why(3 * self.GIB + 1, 2, 20 * self.GIB, 0))

    def test_past_the_margin_of_ten_percent(self):
        self.assertIsNone(VU.overrun_why(int(22 * self.GIB), 20, 20 * self.GIB, 0))
        self.assertIn("past the limit", VU.overrun_why(int(22 * self.GIB) + 1, 20, 20 * self.GIB, 0))

    def test_over_it_with_little_free(self):
        self.assertIn("under 1 GiB free", VU.overrun_why(2 * self.GIB + 1, 2, 1024, 0))

    def test_within_it_with_little_free_goes_on(self):
        self.assertIsNone(VU.overrun_why(2 * self.GIB, 2, 1024, 0))

    def test_no_live_row_twice(self):
        self.assertIsNone(VU.overrun_why(10, 2, 20 * self.GIB, 1))
        self.assertIn("reservation ended", VU.overrun_why(10, 2, 20 * self.GIB, 2))

    def test_a_test_limit(self):
        self.assertIn("past the limit", VU.overrun_why(11, 2, 20 * self.GIB, 0, limit_kib=10))

    def test_tenths_of_a_gib(self):
        self.assertIsNotNone(VU.overrun_why(int(0.06 * self.GIB), 0.05, 1024, 0))


class TestWatcher(World):
    def setUp(self):
        super().setUp()
        p = mock.patch.object(VU, "WATCH_INTERVAL", 0.02)
        p.start()
        self.addCleanup(p.stop)

    def vm(self, reserved=1):
        v = VU.VM.__new__(VU.VM)
        v.g = FakeGuest()
        v.reserved, v.reserve_pid = reserved, os.getpid()
        v.ram_dir = str(self.tmp / "run")
        os.makedirs(v.ram_dir, exist_ok=True)
        v.peak_kib, v.overrun = 0, None
        v.watch_end = threading.Event()
        v.signalled = []
        v.signal = lambda: v.signalled.append(1)
        return v

    def watch(self, v):
        t = threading.Thread(target=v._watch, daemon=True)
        t.start()
        return t

    def stop(self, v, t):
        v.watch_end.set()
        t.join(5)

    def fill(self, v, kib):
        with open(os.path.join(v.ram_dir, "o.qcow2"), "wb") as f:
            f.write(b"x" * (kib * 1024))

    def live(self):
        (VU.RAM_BASE / ".reserve").write_text(f"{os.getpid()} 1 3 - reserve\n")

    def test_keeps_the_peak_and_leaves_a_run_in_bounds(self):
        v = self.vm()
        self.live()
        self.fill(v, 64)
        with mock.patch.object(VU, "free_kib", lambda: 20 << 20):
            t = self.watch(v)
            time.sleep(0.2)
            self.stop(v, t)
        self.assertGreaterEqual(v.peak_kib, 64)
        self.assertIsNone(v.overrun)
        self.assertEqual(v.signalled, [])

    def test_the_limit_stops_it(self):
        v = self.vm()
        self.live()
        self.fill(v, 64)
        with mock.patch.dict(os.environ, {"VM_UPDATE_LIMIT_KIB": "10"}), mock.patch.object(VU, "free_kib", lambda: 20 << 20):
            t = self.watch(v)
            t.join(5)
        self.assertIn("past the limit", v.overrun)
        self.assertEqual(v.signalled, [1])

    def test_low_free_stops_a_run_over_its_reservation(self):
        v = self.vm(reserved=0.00001)
        self.live()
        self.fill(v, 64)
        with mock.patch.dict(os.environ, {"VM_UPDATE_FREE_KIB": "1024"}):
            t = self.watch(v)
            t.join(5)
        self.assertIn("under 1 GiB free", v.overrun)

    def test_the_end_of_the_reservation_stops_it(self):
        v = self.vm()
        (VU.RAM_BASE / ".reserve").write_text("")
        with mock.patch.object(VU, "free_kib", lambda: 20 << 20):
            t = self.watch(v)
            t.join(5)
        self.assertIn("reservation ended", v.overrun)

    def test_no_reservation_only_measures(self):
        v = self.vm(reserved=None)
        self.fill(v, 64)
        t = self.watch(v)
        time.sleep(0.15)
        self.stop(v, t)
        self.assertGreaterEqual(v.peak_kib, 64)
        self.assertEqual(v.signalled, [])


# --- COMMIT_SCRIPT under a stub qemu-img ---------------------------------------------------------

class TestCommitScript(TempDir):
    def setUp(self):
        super().setUp()
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        self.calls = self.tmp / "calls"
        self.d = self.tmp / "guest"
        self.d.mkdir()
        self.img = self.d / "g.qcow2"
        self.img.write_text("image")
        self.ovl = self.d / ".vm-update.g.qcow2"
        self.ovl.write_text("overlay")
        self.snaps = self.tmp / "snaps"
        self.snaps.write_text("7\n")
        self.mark = self.d / ".vm-update.g.qcow2.merging"
        self.committed = Path(str(self.mark) + ".committed")
        self.stub("qemu-img", f'''
echo "$*" >>{self.calls}
case $1 in
snapshot)
    case $2 in
    -l) echo "Snapshot list:"; echo "ID TAG"; while read -r i; do echo "$i fresh-install 0 B"; done <{self.snaps} ;;
    -c) echo 8 >>{self.snaps} ;;
    -d) sed -i.bak 1d {self.snaps} ;;
    esac ;;
info) echo '{{"format": "qcow2"}}' ;;
esac
''')
        self.stub("sha256sum", '''
f=$2; [ "$1" = -- ] || f=$1
python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest() + "  " + sys.argv[1])' "$f"
''')
        self.stub("sync", f'echo "sync $*" >>{self.calls}')

    def stub(self, name, body):
        p = self.bin / name
        p.write_text("#!/bin/bash\n" + body)
        p.chmod(0o755)

    def sum(self, p):
        return hashlib.sha256(Path(p).read_bytes()).hexdigest()

    def run_script(self, want=None, osum=None):
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}", BKO_WORK=str(self.tmp / "none"))
        return subprocess.run(["bash", "-c", VU.COMMIT_SCRIPT, "bash", str(self.ovl), str(self.img), "fresh-install",
                               want or self.sum(self.img), self.sum(self.ovl) if osum is None and self.ovl.exists() else (osum or "")],
                              capture_output=True, text=True, env=env)

    def calls_made(self):
        return self.calls.read_text() if self.calls.exists() else ""

    def test_a_whole_merge(self):
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        c = self.calls_made()
        self.assertIn("commit -q -d", c)
        self.assertIn("snapshot -c fresh-install", c)
        self.assertIn("snapshot -d fresh-install", c)
        self.assertFalse(self.ovl.exists())
        self.assertTrue(self.mark.exists())               # for merge_on to remove
        self.assertTrue(self.committed.exists())
        self.assertEqual(r.stdout.strip(), self.sum(self.img))

    def test_mark_and_committed_marker_without_the_overlay_does_the_snapshots(self):
        self.mark.write_text("7\nnot-looked-at -\n")
        self.committed.write_text("")
        self.ovl.unlink()
        r = self.run_script(want="not-looked-at")
        self.assertEqual(r.returncode, 0, r.stderr)
        c = self.calls_made()
        self.assertIn("snapshot -c fresh-install", c)
        self.assertNotIn("commit", c)

    def test_mark_without_overlay_or_marker_is_overlay_lost(self):
        self.mark.write_text("7\n")
        self.ovl.unlink()
        r = self.run_script(want="not-looked-at")
        self.assertEqual(r.returncode, 4, r.stderr)
        self.assertIn("OVERLAY-LOST", r.stderr)
        self.assertEqual(self.calls_made(), "")           # no snapshot command, nothing at all
        self.assertTrue(self.mark.exists())
        self.assertEqual(self.snaps.read_text(), "7\n")

    def test_a_wrong_overlay_sum_stops_before_the_mark(self):
        r = self.run_script(osum="0" * 64)
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't the overlay", r.stderr)
        self.assertFalse(self.mark.exists())
        self.assertNotIn("commit", self.calls_made())

    def test_a_changed_image_stops_before_the_mark(self):
        r = self.run_script(want="0" * 64)
        self.assertEqual(r.returncode, 1)
        self.assertIn("changed since", r.stderr)
        self.assertFalse(self.mark.exists())

    def test_no_mark_no_overlay(self):
        self.ovl.unlink()
        r = self.run_script()
        self.assertEqual(r.returncode, 1)
        self.assertIn("is missing", r.stderr)

    def test_a_cut_short_commit_repeats(self):
        self.mark.write_text("7\n")
        r = self.run_script(want="not-looked-at")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("commit -q -d", self.calls_made())

    def test_after_commit_it_is_not_committed_twice(self):
        self.mark.write_text(f"7\nnot-looked-at {self.sum(self.ovl)}\n")
        self.committed.write_text("")
        r = self.run_script(want="not-looked-at")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("commit -q", self.calls_made())
        self.assertFalse(self.ovl.exists())

    def test_the_mark_names_its_merge_and_is_on_disk_before_the_commit(self):
        want, osum = self.sum(self.img), self.sum(self.ovl)
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.mark.read_text().splitlines(), ["7", f"{want} {osum}"])
        c = self.calls_made().splitlines()
        synced = [i for i, l in enumerate(c) if l.startswith("sync") and l.endswith(f"{self.mark} {self.d}")]
        self.assertTrue(synced, c)
        self.assertLess(synced[0], [i for i, l in enumerate(c) if l.startswith("commit")][0])

    def test_marks_left_by_another_merge_are_refused(self):
        self.mark.write_text("7\nolder-image older-overlay\n")
        self.committed.write_text("")
        r = self.run_script()
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't this merge's", r.stderr)
        self.assertEqual(self.calls_made(), "")           # no commit, no snapshot
        self.assertTrue(self.ovl.exists())

    def test_a_mark_of_another_merge_is_refused_with_no_marker_too(self):
        self.mark.write_text("7\nolder-image older-overlay\n")
        r = self.run_script()
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("commit", self.calls_made())

    def test_a_mark_naming_no_merge_beside_a_marker_is_refused(self):
        self.mark.write_text("7\n")
        self.committed.write_text("")
        r = self.run_script()
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't this merge's", r.stderr)
        self.assertTrue(self.ovl.exists())

    def test_a_marker_with_no_mark_is_no_merges(self):
        self.committed.write_text("")
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("commit -q -d", self.calls_made())
        self.assertFalse(self.ovl.exists())

    def test_the_same_merge_resumes_by_its_stamp(self):
        self.mark.write_text(f"7\n{self.sum(self.img)} {self.sum(self.ovl)}\n")
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("commit -q -d", self.calls_made())

    def test_no_mark_no_overlay_says_what_to_do(self):
        self.ovl.unlink()
        r = self.run_script()
        self.assertIn(".vm-update.pending", r.stderr)
        self.assertIn("image-state", r.stderr)

    def test_an_image_without_a_snapshot(self):
        self.snaps.write_text("")
        r = self.run_script()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("snapshot -c", self.calls_made())


# --- hooks, ssh, the gate ------------------------------------------------------------------------

class TestHooks(TempDir):
    def test_status(self):
        self.assertEqual(VU.hook_status(0, "=== file x\nhello\n=== end\n"), {"rc": 0, "sentinel": True})

    def test_empty_output(self):
        self.assertEqual(VU.hook_status(0, ""), {"rc": 0, "sentinel": False})

    def test_cut_off_output(self):
        self.assertFalse(VU.hook_status(0, "=== file x\nhello\n")["sentinel"])
        self.assertFalse(VU.hook_status(0, "=== end\nthen more\n")["sentinel"])

    def test_problems(self):
        self.assertEqual(VU.hook_problems({"a": {"rc": 0, "sentinel": True}}), [])
        self.assertEqual(VU.hook_problems({"a": {"rc": 1, "sentinel": True}, "b": {"rc": 0, "sentinel": False}}), ["a", "b"])

    def test_names(self):
        a = types.SimpleNamespace(hook=["before=/x/before", "before=/x/new", "after=/x/after", "after=/y/new"])
        h = VU.hooks_of(a)
        self.assertEqual([n for n, _ in h["before"]], ["before", "new"])
        self.assertEqual([n for n, _ in h["after"]], ["after", "new-2"])

    def test_job_shs_hooks_are_named_as_the_row_reads_them(self):
        sys.path.insert(0, str(T2))
        self.addCleanup(sys.path.remove, str(T2))
        from t2lib import rows_guest
        specs = re.findall(r'--hook "((?:before|after)=\$H/\w+)"', (T2 / "guest" / "job.sh").read_text())
        h = VU.hooks_of(types.SimpleNamespace(hook=specs))
        names = {n for phase in h.values() for n, _ in phase}
        self.assertEqual(names, set(rows_guest.HOOK_FILE.values()))

    def test_run_hooks_records(self):
        f = self.tmp / "h"
        f.write_text("echo hi")
        vm = types.SimpleNamespace(g=FakeGuest(), ssh_checked=lambda s, t: subprocess.CompletedProcess([], 0, "hi\n", ""))
        res = VU.new_result("g1", "try")
        VU.run_hooks(vm, "before", [("before", f)], res, self.tmp)
        self.assertEqual((self.tmp / "hook-before.out").read_text(), "hi\n")
        self.assertEqual(res["hooks"]["before"], {"rc": 0, "sentinel": False})


class TestSshChecked(unittest.TestCase):
    def vm(self, *rcs):
        v = VU.VM.__new__(VU.VM)
        v.g = FakeGuest()
        seq = list(rcs)
        v.calls = []

        def ssh(script, timeout, log=True):
            v.calls.append(script)
            return subprocess.CompletedProcess([], seq.pop(0), "out\n", "")
        v.ssh = ssh
        return v

    def setUp(self):
        p = mock.patch.object(VU.stopping, "wait", lambda t: False)
        p.start()
        self.addCleanup(p.stop)

    def test_255_is_retried_once(self):
        v = self.vm(255, 0)
        self.assertEqual(v.ssh_checked("x", 5).returncode, 0)
        self.assertEqual(len(v.calls), 2)

    def test_255_twice_fails_the_run(self):
        with self.assertRaisesRegex(VU.Failed, "failed twice"):
            self.vm(255, 255).ssh_checked("x", 5)

    def test_another_status_is_the_callers(self):
        v = self.vm(3)
        self.assertEqual(v.ssh_checked("x", 5).returncode, 3)
        self.assertEqual(len(v.calls), 1)

    def test_a_listing_that_ssh_lost_is_never_unknown(self):
        with self.assertRaises(VU.Failed):
            self.vm(255, 255).listing()

    def test_a_listing_that_failed_is_unknown(self):
        self.assertTrue(self.vm(1).listing().startswith("unknown"))

    def test_an_empty_listing_is_unknown(self):
        v = self.vm(0)
        v.ssh_checked = lambda s, t: subprocess.CompletedProcess([], 0, "", "")
        self.assertTrue(v.listing().startswith("unknown"))

    def test_a_listings_error_output_and_why_it_is_unknown_are_logged(self):
        # T2.1: aerynos's listing was unknown, and nothing kept moss's own words.
        v = self.vm(0)
        said = "unknown moss pkg list --installed failed (exit status 2)\n"
        v.ssh_checked = lambda s, t: subprocess.CompletedProcess([], 0, said, "error: unrecognized subcommand 'list'\n")
        self.assertEqual(v.listing(), said)
        self.assertEqual(v.g.log.getvalue(), "pkgset.sh's error output:\nerror: unrecognized subcommand 'list'\n")
        self.assertEqual(v.g.notes, ["package listing: " + said.strip()])

    def test_a_listing_that_failed_says_why_in_the_log(self):
        v = self.vm(1)
        self.assertEqual(v.listing(), "unknown pkgset.sh: exit status 1\n")
        self.assertEqual(v.g.notes, ["package listing: unknown pkgset.sh: exit status 1"])

    def test_a_whole_listing_logs_nothing(self):
        v = self.vm(0)
        v.ssh_checked = lambda s, t: subprocess.CompletedProcess([], 0, A, "")
        self.assertEqual(v.listing(), A)
        self.assertEqual((v.g.log.getvalue(), v.g.notes), ("", []))

    def test_stop_during_the_wait(self):
        with mock.patch.object(VU.stopping, "wait", lambda t: True):
            with self.assertRaisesRegex(VU.Failed, "stopped"):
                self.vm(255, 0).ssh_checked("x", 5)


class TestSshConnectTimeout(unittest.TestCase):
    """ssh waits VM_SSH_CONNECT_TIMEOUT (default 30) for a guest sshd's banner, as vm-lib.sh's
    vm_ssh since 873b2b9: a FreeBSD sshd's PTR lookup of 10.0.2.2 that loses one DNS answer
    costs 5 s, which ConnectTimeout=5 made a failed ssh.  Only wait_ssh's first minute tries
    5 s at a time."""

    def setUp(self):
        env = mock.patch.dict(os.environ)
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("VM_SSH_CONNECT_TIMEOUT", None)

    def guest(self):
        g = VU.Guest.__new__(VU.Guest)
        g.dir, g.user = Path("/g"), "root"
        return g

    def ct(self, cmd):
        return [cmd[i + 1] for i, x in enumerate(cmd) if x == "-o" and cmd[i + 1].startswith("ConnectTimeout=")]

    def test_the_default_is_30_s(self):
        self.assertEqual(self.ct(self.guest().ssh_cmd(2222, "true")), ["ConnectTimeout=30"])

    def test_the_environment_sets_it(self):
        with mock.patch.dict(os.environ, {"VM_SSH_CONNECT_TIMEOUT": "45"}):
            self.assertEqual(self.ct(self.guest().ssh_cmd(2222, "true")), ["ConnectTimeout=45"])
        self.assertEqual(self.ct(self.guest().ssh_cmd(2222, "true", connect_timeout=5)), ["ConnectTimeout=5"])

    def test_a_bad_value_fails(self):
        for v in ("0", "-3", "5s"):
            with mock.patch.dict(os.environ, {"VM_SSH_CONNECT_TIMEOUT": v}):
                with self.assertRaisesRegex(VU.Failed, "VM_SSH_CONNECT_TIMEOUT"):
                    self.guest().ssh_cmd(2222, "true")

    def vm(self):
        v = VU.VM.__new__(VU.VM)
        v.g, v.port = self.guest(), 2222
        v.g.log, v.g.note = io.StringIO(), lambda m: None
        return v

    def test_the_banner_wait_comes_on_top_of_the_commands_timeout(self):
        seen = []

        def fake_run(cmd, **kw):
            seen.append((self.ct(cmd), kw["timeout"]))
            return subprocess.CompletedProcess(cmd, 0, "", "")
        with mock.patch.object(VU, "run", fake_run):
            self.vm().ssh("uname -sr", 30, log=False)
            self.vm().ssh("echo up", 15, log=False, connect_timeout=5)
        self.assertEqual(seen, [(["ConnectTimeout=30"], 60), (["ConnectTimeout=5"], 20)])
        with mock.patch.object(VU.subprocess, "run", lambda cmd, **kw: seen.append((self.ct(cmd), kw["timeout"]))
                               or subprocess.CompletedProcess(cmd, 0, b"", b"")):
            self.vm().ssh_bytes(["true"], None, 60)
        self.assertEqual(seen[-1], (["ConnectTimeout=30"], 90))

    def test_a_timeout_says_the_whole_wait(self):
        def slow(cmd, **kw):
            raise subprocess.TimeoutExpired(cmd, kw["timeout"])
        with mock.patch.object(VU, "run", slow):
            r = self.vm().ssh("x", 30, log=False)
        self.assertEqual((r.returncode, r.stderr), (124, "timed out after 60 s"))

    def test_wait_ssh_tries_5_s_for_a_minute_then_the_full_wait(self):
        clock = [0.0]
        cts = []
        v = self.vm()
        v.proc = types.SimpleNamespace(poll=lambda: None)
        v.stop_typing = lambda: None

        def ssh(script, timeout, log=True, connect_timeout=None):
            cts.append((round(clock[0]), connect_timeout, timeout))
            clock[0] += timeout + connect_timeout       # each try waits out its whole time
            up = clock[0] > 150
            return subprocess.CompletedProcess([], 0 if up else 255, "up\n" if up else "", "")
        v.ssh = ssh
        fake = types.SimpleNamespace(monotonic=lambda: clock[0], sleep=lambda s: clock.__setitem__(0, clock[0] + s))
        with mock.patch.object(VU, "time", fake):
            v.wait_ssh()
        short = [c for c in cts if c[0] < 60]
        self.assertTrue(short and all(c[1:] == (5, 15) for c in short), cts)
        late = [c for c in cts if c[0] >= 60]
        self.assertTrue(late and all(c[1:] == (30, 15) for c in late), cts)

    def test_wait_ssh_short_tries_never_wait_longer_than_the_setting(self):
        clock = [0.0]
        cts = []
        v = self.vm()
        v.proc = types.SimpleNamespace(poll=lambda: None)
        v.stop_typing = lambda: None

        def ssh(script, timeout, log=True, connect_timeout=None):
            cts.append(connect_timeout)
            clock[0] += 1
            return subprocess.CompletedProcess([], 0, "up\n", "")
        v.ssh = ssh
        os.environ["VM_SSH_CONNECT_TIMEOUT"] = "3"
        with mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: clock[0], sleep=lambda s: None)):
            v.wait_ssh()
        self.assertEqual(cts, [3, 3])


class TestDebugger(unittest.TestCase):
    """A guest whose kernel waits at its debugger's prompt never answers again: wait_ssh says so
    at once, with the panic, where it waited 900 s for SSH (hardenedbsd15, GuestTest2
    t2v-20261123T1729-550e: the 15.1-STABLE-HBSD kernel panicked in the last unmount of the reboot
    after hbsd-update and sat in ddb)."""

    # that run's serial.log from the reboot on, the backtrace's middle left out
    HBSD = b"\r\n".join([
        b"FreeBSD/amd64 (hbsd15) (ttyu0)", b"", b"login: Nov 23 19:21:33 hbsd15 reboot[14878]: rebooted by root",
        b"Nov 23 19:21:33 hbsd15 syslogd: exiting on signal 15\r",
        b"Waiting (max 60 seconds) for system process `vnlru' to stop... done",
        b"Waiting (max 60 seconds) for system process `syncer' to stop... ",
        b"Syncing disks, vnodes remaining... 16 0 done", b"All buffers synced.",
        b"panic: softdep_waitidle: work added after flush", b"cpuid = 0", b"time = 1795461709",
        b"__HardenedBSD_version = 1500001 __FreeBSD_version = 1501503",
        b"version = FreeBSD 15.1-STABLE-HBSD  HARDENEDBSD", b"KDB: stack backtrace:",
        b"db_trace_self_wrapper() at db_trace_self_wrapper+0x36/frame 0xfffffe005437f9c0",
        b"vpanic() at vpanic+0x14e/frame 0xfffffe005437faf0", b"panic() at panic+0x43/frame 0xfffffe005437fb50",
        b"softdep_flushfiles() at softdep_flushfiles+0x495/frame 0xfffffe005437fc00",
        b"ffs_unmount() at ffs_unmount+0x66/frame 0xfffffe005437fc60",
        b"kern_reboot() at kern_reboot+0x723/frame 0xfffffe005437fda0",
        b"--- syscall (55, FreeBSD ELF64, reboot), rip = 0x2d49b4a146a, rsp = 0x6aa432b503f8, rbp = 0x6aa432b504a0 ---",
        b"KDB: enter: panic", b"[ thread pid 14878 tid 100217 ]",
        b"Stopped at      kdb_enter+0x33: movq    $0,0x11adbb2(%rip)", b"db> "])
    WHY = "the guest's kernel panicked and waits in its debugger (panic: softdep_waitidle: work added after flush)"

    def test_the_prompt_as_the_consoles_last_output(self):
        self.assertEqual(VU.debugger_why(self.HBSD), self.WHY)
        # the other BSDs' ddb prompts, and a panic the console's tail no longer holds
        for prompt in (b"db> ", b"db{0}> ", b"ddb> ", b"ddb{1}> "):
            with self.subTest(prompt=prompt):
                self.assertEqual(VU.debugger_why(b"Stopped at  x\r\n" + prompt, b"\npanic: kernel diagnostic assertion\r\nmore\r\n"),
                                 "the guest's kernel panicked and waits in its debugger (panic: kernel diagnostic assertion)")
        # a panic with the system up comes after getty's prompt (the stage test of this rule on
        # hardenedbsd15: sysctl debug.kdb.panic=1), NetBSD's after the kernel's time stamp
        for line in (b"FreeBSD/amd64 (hbsd15) (ttyu0)\r\r\n\r\r\nlogin: panic: kdb_sysctl_panic\r\ncpuid = 0\r\n",
                     b"[  12.3456789] panic: kdb_sysctl_panic\r\n"):
            self.assertEqual(VU.debugger_why(line + b"KDB: enter: panic\r\ndb> "),
                             "the guest's kernel panicked and waits in its debugger (panic: kdb_sysctl_panic)")
        # a function's name that ends so is no panic's line
        self.assertEqual(VU.debugger_why(b"db_panic: x\r\nvm.panic: 1\r\ndb> "), "the guest's kernel stopped in its debugger and waits there")
        # the last panic counts, the tail's before the log's; none: only that it stopped there
        self.assertIn("(panic: second)", VU.debugger_why(b"panic: first\r\npanic: second\r\ndb> ", b"\npanic: old\n"))
        self.assertEqual(VU.debugger_why(b"KDB: enter: Break to debugger\r\ndb> "),
                         "the guest's kernel stopped in its debugger and waits there")

    def test_what_is_no_prompt(self):
        for tail in (b"", b"login: ", self.HBSD + b"reset\r\n", self.HBSD[:-4], b"panic: x\r\nRebooting...\r\n",
                     b"\r\nmariadb> ", b"\r\ndb>", b"psql (17)\r\nmydb> ", b"Kernel panic - not syncing: x\r\n"):
            with self.subTest(tail=tail[-30:]):
                self.assertIsNone(VU.debugger_why(tail))

    def vm(self, console, serial=None):
        v = VU.VM.__new__(VU.VM)
        v.g = VU.Guest.__new__(VU.Guest)
        v.g.dir, v.g.user, v.g.serial_path = Path("/g"), "root", Path(serial or "/nonexistent/serial.log")
        v.notes = []
        v.g.log, v.g.note = io.StringIO(), v.notes.append
        v.port, v.console = 2222, console
        v.proc = types.SimpleNamespace(poll=lambda: None)
        v.stop_typing = lambda: None
        return v

    def test_only_a_prompt_that_has_stood(self):
        clock = [100.0]
        with mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: clock[0])):
            self.assertIsNone(self.vm((self.HBSD, 95.0)).debugger())           # 5 s: may be passing by
            self.assertEqual(self.vm((self.HBSD, 90.0)).debugger(), self.WHY)
            self.assertIsNone(self.vm((b"login: ", 0.0)).debugger())
            self.assertIsNone(VU.VM.__new__(VU.VM).debugger())                 # no console output yet

    def test_the_panic_from_serial_log_when_the_tail_lost_it(self):
        with tempfile.TemporaryDirectory() as d:
            serial = Path(d) / "serial.log"
            serial.write_bytes(self.HBSD[:-4] + b"\x1b[0mframe\r\n" * 400 + b"db> ")
            tail = serial.read_bytes()[-4096:]
            self.assertNotIn(b"panic: softdep", tail)
            with mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: 100.0)):
                self.assertEqual(self.vm((tail, 0.0), serial).debugger(), self.WHY)
                self.assertEqual(self.vm((tail, 0.0)).debugger(),               # no serial.log to read
                                 "the guest's kernel stopped in its debugger and waits there")

    def wait(self, v, console_at, rebooting=True, up_after=None):
        """wait_ssh under a clock of its own: the console's last output came at CONSOLE_AT (a
        function of the clock), SSH answers from UP_AFTER on; (how long it took, the tries)."""
        clock, tries = [0.0], []

        def ssh(script, timeout, log=True, connect_timeout=None):
            tries.append(clock[0])
            clock[0] += 1
            if not tries[1:]:                                   # the reboot's first try: still up
                return subprocess.CompletedProcess([], 0, "up\n", "")
            v.console = console_at(clock[0])
            up = up_after is not None and clock[0] >= up_after
            return subprocess.CompletedProcess([], 0 if up else 255, "up\n" if up else "", "")
        v.ssh = ssh
        fake = types.SimpleNamespace(monotonic=lambda: clock[0], sleep=lambda s: clock.__setitem__(0, clock[0] + s))
        with mock.patch.object(VU, "time", fake):
            v.wait_ssh(rebooting=rebooting)
        return clock[0], tries

    def test_wait_ssh_fails_at_once_and_names_the_panic(self):
        v = self.vm((b"", None))
        with self.assertRaises(VU.Failed) as c:
            self.wait(v, lambda now: (self.HBSD, 3.0))          # the panic 3 s into the reboot
        self.assertEqual(str(c.exception), self.WHY + "; see /nonexistent/serial.log")
        self.assertEqual(v.notes, ["console: " + self.WHY])
        # and flakes.json knows this panic, and only this one
        flakes = json.loads((T2 / "guest" / "flakes.json").read_text())
        if str(T2) not in sys.path:
            sys.path.insert(0, str(T2))
            self.addCleanup(sys.path.remove, str(T2))
        from t2lib import guest_judge as J
        f = J.match_flake("hardenedbsd15", [str(c.exception)], flakes)
        self.assertIsNotNone(f)
        self.assertIn("softdep_waitidle", f["pattern"])
        for other in ("the guest's kernel panicked and waits in its debugger (panic: page fault); see /x/serial.log",
                      "the guest's kernel stopped in its debugger and waits there; see /x/serial.log",
                      "no SSH as root within 900 s; see /x/serial.log",
                      "panic: softdep_waitidle: work added after flush"):
            self.assertIsNone(J.match_flake("hardenedbsd15", [other], flakes), other)

    def test_wait_ssh_takes_seconds_not_the_whole_timeout(self):
        clock = [0.0]
        v = self.vm((b"", None))

        def ssh(script, timeout, log=True, connect_timeout=None):
            clock[0] += 1
            if clock[0] < 2:
                return subprocess.CompletedProcess([], 0, "up\n", "")
            v.console = (self.HBSD, 3.0)
            return subprocess.CompletedProcess([], 255, "", "")
        v.ssh = ssh
        fake = types.SimpleNamespace(monotonic=lambda: clock[0], sleep=lambda s: clock.__setitem__(0, clock[0] + s))
        with mock.patch.object(VU, "time", fake), self.assertRaisesRegex(VU.Failed, "waits in its debugger"):
            v.wait_ssh(rebooting=True)
        self.assertLess(clock[0], 60)
        self.assertLess(clock[0], VU.SSH_UP_TIMEOUT / 10)

    def test_wait_ssh_waits_on_while_the_console_moves(self):
        """A prompt-like tail that more output follows within DEBUGGER_S (never seen, but then it
        is no kernel waiting), and a guest that simply boots: waited for as before."""
        v = self.vm((b"", None))
        took, tries = self.wait(v, lambda now: (b"booting\r\ndb> ", now - 2), up_after=120)
        self.assertGreaterEqual(took, 120)
        v = self.vm((b"", None))
        took, tries = self.wait(v, lambda now: (b"Starting sshd.\r\n", 5.0), up_after=40)
        self.assertGreaterEqual(took, 40)

    def test_the_console_thread_keeps_its_tail(self):
        v = VU.VM.__new__(VU.VM)
        v.passphrase, v.serial = None, io.BytesIO()
        chunks = [b"\x1b[1mKDB: enter: panic\x1b[0m\r\n", b"db> ", b""]
        v.proc = types.SimpleNamespace(stdout=types.SimpleNamespace(read1=lambda n: chunks.pop(0)))
        with mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: 7.0)):
            v._console()
        self.assertEqual(v.console, (b"KDB: enter: panic\r\ndb> ", 7.0))
        self.assertEqual(v.serial.getvalue(), b"\x1b[1mKDB: enter: panic\x1b[0m\r\ndb> ")

    def test_poweroff_names_it_too(self):
        v = self.vm((self.HBSD, 0.0))
        v.save_journal = lambda: None
        v.ssh = lambda script, timeout, **kw: subprocess.CompletedProcess([], 255, "", "")

        def wait(timeout=None):
            raise subprocess.TimeoutExpired("vm-run", timeout)
        v.proc = types.SimpleNamespace(wait=wait, poll=lambda: None)
        with mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: 50.0)):
            with self.assertRaisesRegex(VU.Failed, r"panic: softdep_waitidle: work added after flush\); see "):
                v.poweroff()


class TestBootStall(unittest.TestCase):
    """A first boot that stalls: no console output and no write to the run's overlays for
    BOOT_STALL_S while SSH never answered (openbsd8, GuestTest2 t2v-20261204T0725-2db8 on
    cinqcent: the console stopped 24 s into the boot, mid rc's relink line, the overlay took its
    last write 0.2 s later, and vm-update waited out its 900 s for SSH).  wait_ssh(stall_s=...)
    says so at once, and vm-update boots the guest once more (TestFlow)."""

    # that run's serial.log, its last bytes (no newline after them, nothing for 15 min)
    OBSD = (b"starting network\r\nreordering: ld.so libc libcryptofd0 at fdc0 drive 1: density unknown\n"
            b"\r ssh-agent smtpd-ca smtpd-control smtpd-dispatcher smtpd-lka smtpd-queue smtpd-scheduler sshd-auth sshd-session")

    def vm(self, console, disk_at, booted_at=0.0):
        v = VU.VM.__new__(VU.VM)
        v.g = VU.Guest.__new__(VU.Guest)
        v.g.dir, v.g.user, v.g.serial_path = Path("/g"), "root", Path("/x/serial.log")
        v.notes = []
        v.g.log, v.g.note = io.StringIO(), v.notes.append
        v.port, v.console = 2222, console
        v.booted_at, v.disk_at = booted_at, disk_at
        v.proc = types.SimpleNamespace(poll=lambda: None)
        v.stop_typing = lambda: None
        return v

    def at(self, t):
        return mock.patch.object(VU, "time", types.SimpleNamespace(monotonic=lambda: t))

    def test_quiet_console_and_disk_is_a_stall(self):
        with self.at(400.0):
            why = self.vm((self.OBSD, 24.0), 24.2).stalled(300)
            self.assertEqual(why, "the guest stalled while booting: no console output and no disk write for 375 s"
                                  " (the console's last line: ' ssh-agent smtpd-ca smtpd-control smtpd-dispatcher"
                                  " smtpd-lka smtpd-queue smtpd-scheduler sshd-auth sshd-session')")
            self.assertIsNone(self.vm((self.OBSD, 24.0), 200.0).stalled(300))     # the disk took a write
            self.assertIsNone(self.vm((self.OBSD, 200.0), 24.2).stalled(300))     # the console said something
            # no console output at all: from QEMU's start; no write seen yet: likewise
            self.assertEqual(self.vm((b"", None), None, booted_at=50.0).stalled(300),
                             "the guest stalled while booting: no console output and no disk write for 350 s")
            self.assertIsNone(self.vm((b"", None), None, booted_at=150.0).stalled(300))
        self.assertIsNone(VU.VM.__new__(VU.VM).stalled(300))                    # not started: nothing known

    def wait(self, v, up_after=None, disk=None, **kw):
        """wait_ssh under a clock of its own: SSH answers from UP_AFTER on, DISK(now) sets the
        disk's last write; (how long it took)."""
        clock = [0.0]

        def ssh(script, timeout, log=True, connect_timeout=None):
            clock[0] += 1
            if disk:
                v.disk_at = disk(clock[0])
            up = up_after is not None and clock[0] >= up_after
            return subprocess.CompletedProcess([], 0 if up else 255, "up\n" if up else "", "")
        v.ssh = ssh
        fake = types.SimpleNamespace(monotonic=lambda: clock[0], sleep=lambda s: clock.__setitem__(0, clock[0] + s))
        try:
            with mock.patch.object(VU, "time", fake):
                v.wait_ssh(**kw)
        finally:
            self.took = clock[0]
        return clock[0]

    def test_wait_ssh_fails_at_the_stall_not_at_the_timeout(self):
        v = self.vm((self.OBSD, 24.0), 24.2)
        with self.assertRaises(VU.Stalled) as c:
            self.wait(v, stall_s=300)
        self.assertIsInstance(c.exception, VU.Failed)
        self.assertEqual(str(c.exception), f"{c.exception.why}; see /x/serial.log")
        self.assertTrue(str(c.exception).startswith("the guest stalled while booting: no console output and no disk write for 3"))
        self.assertTrue(str(c.exception).endswith("; see /x/serial.log"), str(c.exception))
        self.assertLess(self.took, 340)
        self.assertEqual(len(v.notes), 1)
        self.assertTrue(v.notes[0].startswith("boot: the guest stalled while booting: "), v.notes)
        # without stall_s (every wait but the first boot's): the whole timeout, as before
        v = self.vm((self.OBSD, 24.0), 24.2)
        with self.assertRaises(VU.Failed) as c:
            self.wait(v)
        self.assertNotIsInstance(c.exception, VU.Stalled)
        self.assertEqual(str(c.exception), f"no SSH as root within {VU.SSH_UP_TIMEOUT} s; see /x/serial.log")
        self.assertGreaterEqual(self.took, VU.SSH_UP_TIMEOUT)

    def full(self, free, full_at=30.0, disk_at=29.0):
        """mageia10-luks's VM (GuestTest2 t2v-20261226T1836-1e1f, chopin): quiet since the RAM
        disk was seen full at FULL_AT, FREE KiB free there by now."""
        v = self.vm((b"         Starting File System Check on /dev/x...\n", 29.0), disk_at)
        v.reserved, v.peak_kib, v.full_at = 1.0, 840, full_at
        return v, mock.patch.object(VU, "free_kib", lambda: free)

    def test_a_full_ram_disk_is_named_and_not_booted_on_again(self):
        for kw in ({"stall_s": 300}, {}, {"rebooting": True}):     # a first boot, the one after a stall, a reboot
            v, free = self.full(0)
            with free, self.assertRaises(VU.Failed) as c:
                self.wait(v, **kw)
            self.assertNotIsInstance(c.exception, VU.Stalled)
            self.assertIn(f"{VU.RAM_BASE} was full, and QEMU pauses a VM it has no room to write for"
                          " (this run held 0.8 MiB of the 1 GiB it reserved); see /x/serial.log", str(c.exception))
            self.assertLess(self.took, 29 + VU.FULL_STALL_S + 10)
        # room again: a first boot is worth another
        v, free = self.full(20 << 20)
        with free, self.assertRaises(VU.Stalled) as c:
            self.wait(v, stall_s=300)
        self.assertIn("was full", c.exception.why)
        self.assertLess(self.took, 29 + VU.FULL_STALL_S + 10)

    def test_a_full_ram_disk_the_guest_still_writes_on_is_no_pause(self):
        v, free = self.full(0, full_at=30.0, disk_at=31.0)         # it wrote after the disk was seen full
        with free:
            self.assertEqual(self.wait(v, up_after=200), self.took)
        v, free = self.full(0, full_at=None)
        with self.at(400.0):
            self.assertIsNone(v.paused())

    def test_the_watch_notes_a_full_ram_disk(self):
        for free, full in ((0, True), (VU.FULL_KIB - 1, True), (VU.FULL_KIB, False), (None, False)):
            v = self.vm((b"", None), None)
            v.ram_dir, v.reserved, v.reserve_pid = "/nonexistent", 1.0, os.getpid()
            waits = iter((False, True))
            v.watch_end = types.SimpleNamespace(wait=lambda s: next(waits))
            with mock.patch.object(VU, "free_kib", lambda: free), mock.patch.object(VU, "reserve_rows", lambda: {os.getpid(): 1.0}):
                v._watch()
            self.assertEqual(v.full_at is not None, full, free)

    def test_a_boot_that_writes_or_answers_is_waited_for(self):
        # console quiet, the disk busy (a long fsck that writes, a guest whose console is its screen)
        v = self.vm((self.OBSD, 24.0), 24.2)
        self.assertGreaterEqual(self.wait(v, up_after=700, disk=lambda now: now - 3, stall_s=300), 700)
        # an SSH that answers before the stall's time, console and disk quiet as they may be
        v = self.vm((b"", None), None)
        self.assertLess(self.wait(v, up_after=200, stall_s=300), 300)
        self.assertEqual(v.notes, [])

    def test_the_watcher_takes_the_overlays_last_write(self):
        with tempfile.TemporaryDirectory() as d:
            v = VU.VM.__new__(VU.VM)
            v.ram_dir, v.disk_at, v.disk_mtime = d, None, None
            with self.at(10.0):
                v.note_disk()
            self.assertIsNone(v.disk_at)                                       # an empty folder: no write yet
            o = Path(d) / "vm-run.g1.x.qcow2"
            o.write_bytes(b"q")
            with self.at(20.0):
                v.note_disk()
            self.assertEqual(v.disk_at, 20.0)
            with self.at(30.0):
                v.note_disk()                                                  # no write since
            self.assertEqual(v.disk_at, 20.0)
            st = o.stat()
            os.utime(o, ns=(st.st_atime_ns, st.st_mtime_ns + 10**9))
            with self.at(40.0):
                v.note_disk()
            self.assertEqual(v.disk_at, 40.0)
            v.ram_dir = str(Path(d) / "gone")
            with self.at(50.0):
                v.note_disk()                                                  # a folder removed under it
            self.assertEqual(v.disk_at, 40.0)


class TestJournal(TempDir):
    """GuestTest2's log sweep reads a systemd guest's journal.log in place of its serial.log: where
    it begins (JOURNAL_SINCE), how it is read (journal_script) and kept (save_journal)."""

    def vm(self, *answers, alive=True):
        """A VM whose ssh gives ANSWERS (rc, stdout, stderr) in turn."""
        v = VU.VM.__new__(VU.VM)
        v.g = FakeGuest(d=self.tmp)
        v.journal_since, v.journal_pre, v.journal_saved = None, None, False
        v.proc = types.SimpleNamespace(poll=lambda: None if alive else 0)
        seq, v.calls = list(answers), []

        def ssh(script, timeout, log=True):
            v.calls.append(script)
            rc, out, err = seq.pop(0)
            return subprocess.CompletedProcess([], rc, out, err)
        v.ssh = ssh
        return v

    def sh(self, script, path_dir):
        return subprocess.run(["sh", "-c", script], capture_output=True, text=True,
                              env=dict(os.environ, PATH=f"{path_dir}:{os.environ['PATH']}"))

    def fake_proc(self, comm):
        proc = self.tmp / "proc"
        (proc / "1").mkdir(parents=True)
        (proc / "1" / "comm").write_text(comm + "\n")
        (proc / "stat").write_text("cpu  1 2 3\nbtime 1763450000\nprocesses 99\n")
        return VU.JOURNAL_SINCE.replace("/proc/", f"{proc}/")

    def stub(self, name, body):
        bin_ = self.tmp / "bin"
        bin_.mkdir(exist_ok=True)
        f = bin_ / name
        f.write_text("#!/bin/sh\n" + body)
        f.chmod(0o755)
        return bin_

    def test_since_is_the_boot_of_a_systemd_guest(self):
        script = self.fake_proc("systemd")
        r = self.sh(script, self.stub("journalctl", "exit 0\n"))
        self.assertEqual((r.returncode, r.stdout), (0, "1763450000\n"))

    def test_no_since_without_systemd_as_pid_1(self):
        for comm in ("init", "runit", "openrc-init", "dinit", "shepherd"):
            with self.subTest(comm=comm):
                shutil.rmtree(self.tmp / "proc", ignore_errors=True)
                script = self.fake_proc(comm)
                r = self.sh(script, self.stub("journalctl", "exit 0\n"))
                self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_no_since_without_journalctl(self):
        script = self.fake_proc("systemd")
        r = subprocess.run(["sh", "-c", script.replace("command -v journalctl", "command -v journalctl-not-here")],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_no_proc_at_all_says_nothing(self):
        # a BSD, illumos, Haiku: no /proc/1/comm
        r = self.sh(VU.JOURNAL_SINCE.replace("/proc/", f"{self.tmp}/no-proc/"), self.stub("journalctl", "exit 0\n"))
        self.assertEqual((r.returncode, r.stdout), (0, ""))

    def test_the_journal_command(self):
        s = VU.journal_script(1763450000)
        for want in ("journalctl --no-pager --quiet --no-hostname --output=short-iso --priority=warning --since=@1763450000",
                     "TZ=UTC", f"| tail -n {VU.JOURNAL_LINES}"):
            self.assertIn(want, s)

    def journal(self, bin_):
        """journal_script(5) run with BIN_'s stub journalctl.  The script sets PATH itself (SBIN: the
        system directories first, as a guest wants), so the stub goes in after that, or a Linux
        host's own /usr/bin/journalctl would answer in its place."""
        script = VU.journal_script(5)
        self.assertTrue(script.startswith(VU.SBIN))
        stub_first = f"PATH={shlex.quote(str(bin_))}:$PATH; export PATH\n"
        return self.sh(VU.SBIN + stub_first + script[len(VU.SBIN):], bin_)

    def test_the_journal_command_runs(self):
        bin_ = self.stub("journalctl", 'echo "2026-11-18T10:00:00+00:00 kernel: args $*"\necho "x: two"\nexit 0\n')
        r = self.journal(bin_)
        self.assertEqual(r.stdout.splitlines()[0],
                         "2026-11-18T10:00:00+00:00 kernel: args --no-pager --quiet --no-hostname --output=short-iso"
                         " --priority=warning --since=@5")
        self.assertEqual(VU.JOURNAL_RC.findall(r.stderr), ["0"])

    def test_journalctls_failure_is_on_stderr(self):
        bin_ = self.stub("journalctl", 'echo "journalctl: unrecognized option" >&2\nexit 1\n')
        r = self.journal(bin_)
        self.assertEqual(r.returncode, 0)                  # tail's
        self.assertEqual(VU.JOURNAL_RC.findall(r.stderr), ["1"])

    def test_journal_start(self):
        v = self.vm((0, "1763450000\n", ""))
        v.journal_start()
        self.assertEqual(v.journal_since, 1763450000)
        self.assertEqual(v.calls, [VU.JOURNAL_SINCE])

    def test_journal_start_without_systemd(self):
        v = self.vm((0, "", ""))
        v.journal_start()
        self.assertIsNone(v.journal_since)
        self.assertEqual(v.g.notes, [])

    def test_journal_start_that_ssh_lost_twice_fails_the_run(self):
        v = self.vm((255, "", ""), (255, "", ""))
        with mock.patch.object(VU.stopping, "wait", lambda t: False), self.assertRaisesRegex(VU.Failed, "failed twice"):
            v.journal_start()

    def test_save(self):
        v = self.vm((0, "2026-11-18T10:00:00+00:00 kernel: a\n", "journalctl-rc=0\n"))
        v.journal_since = 7
        v.save_journal()
        self.assertEqual((self.tmp / "journal.log").read_text(), "2026-11-18T10:00:00+00:00 kernel: a\n")
        self.assertIn("--since=@7", v.calls[0])
        v.save_journal()                                   # once
        self.assertEqual(len(v.calls), 1)

    def test_an_empty_journal_is_still_written(self):
        v = self.vm((0, "", "journalctl-rc=0\n"))
        v.journal_since = 7
        v.save_journal()
        self.assertEqual((self.tmp / "journal.log").read_text(), "")

    def test_no_save_without_systemd(self):
        v = self.vm()
        v.save_journal()
        self.assertEqual(v.calls, [])
        self.assertFalse((self.tmp / "journal.log").exists())

    def test_no_save_once_the_vm_stopped(self):
        v = self.vm(alive=False)
        v.journal_since = 7
        v.save_journal()
        self.assertEqual(v.calls, [])
        self.assertFalse((self.tmp / "journal.log").exists())

    def test_no_file_when_journalctl_or_ssh_failed(self):
        for ans in ((0, "", "journalctl-rc=1\nNo journal files were found.\n"), (255, "", ""), (124, "", "timed out"), (0, "x\n", "")):
            with self.subTest(ans=ans):
                v = self.vm(ans)
                v.journal_since = 7
                v.save_journal()
                self.assertFalse((self.tmp / "journal.log").exists())
                self.assertTrue(v.g.notes[-1].startswith("journal: not read"), v.g.notes)

    def test_a_write_that_fails_is_only_noted(self):
        v = self.vm((0, "a\n", "journalctl-rc=0\n"))
        v.journal_since = 7
        v.g.journal_path = self.tmp / "no-such-dir" / "journal.log"
        v.save_journal()
        self.assertTrue(v.g.notes[-1].startswith("journal: not written"), v.g.notes)

    def test_volatile_journal_keeps_the_part_before_the_reboot(self):
        v = self.vm((0, "T kernel: first boot\n", "journalctl-rc=0\n"), (0, "T kernel: second boot\n", "journalctl-rc=0\n"))
        v.journal_since = 7
        v.journal_before_reboot()
        v.save_journal()
        self.assertEqual((self.tmp / "journal.log").read_text(), "T kernel: first boot\nT kernel: second boot\n")

    def test_volatile_journal_across_a_reboot_first(self):
        # in-guest.sh's "reboot first", then the update's reboot: each boot's part is kept
        v = self.vm((0, "T kernel: first boot\n", "journalctl-rc=0\n"), (0, "T kernel: second boot\n", "journalctl-rc=0\n"),
                    (255, "", ""), (0, "T kernel: third boot\n", "journalctl-rc=0\n"))
        v.journal_since = 7
        v.journal_before_reboot()
        v.journal_before_reboot()
        v.journal_before_reboot()                  # not read: what it had stays
        v.save_journal()
        self.assertEqual((self.tmp / "journal.log").read_text(),
                         "T kernel: first boot\nT kernel: second boot\nT kernel: third boot\n")

    def test_before_reboot_does_nothing_without_systemd(self):
        v = self.vm()
        v.journal_before_reboot()
        self.assertEqual((v.calls, v.journal_pre), ([], None))

    def test_merge(self):
        self.assertEqual(VU.merge_journal(None, "b\n"), "b\n")
        self.assertEqual(VU.merge_journal("", "b\n"), "b\n")
        self.assertEqual(VU.merge_journal("a\n", "a\nb\n"), "a\nb\n")        # persistent: it's all there
        self.assertEqual(VU.merge_journal("a\n", "b\n"), "a\nb\n")           # volatile: the reboot emptied it
        self.assertEqual(VU.merge_journal("a", ""), "a\n")

    def test_poweroff_saves_it_first(self):
        v = self.vm()
        order = []
        v.save_journal = lambda: order.append("journal")

        def ssh(script, timeout, log=True):
            order.append("poweroff")
            raise RuntimeError("enough")
        v.ssh = ssh
        with self.assertRaises(RuntimeError):
            v.poweroff()
        self.assertEqual(order, ["journal", "poweroff"])


def sysupdate_stub(path, versions):
    """A systemd-sysupdate at PATH that lists VERSIONS, {V: "", "partial", "pending" or "incomplete"},
    newest first, as `list` and `list V` with --json=short do (262.1's output on kdelinux)."""
    one = "".join(f"""{v}) echo '{{"version":"{v}","installed":true,"partial":{str(st == "partial").lower()},"""
                  f""""pending":{str(st in ("partial", "pending")).lower()},"incomplete":{str(st == "incomplete").lower()}}}' ;;\n"""
                  for v, st in versions.items())
    every = ",".join(f'"{v}"' for v in versions)
    path.write_text("#!/bin/sh\necho 'Determining installed update sets' >&2\n[ \"$1 $2 $3\" = '--offline --json=short list' ] || exit 9\n"
                    f"case $4 in\n'') echo '{{\"current\":\"2\",\"all\":[{every}],\"appstreamUrls\":[]}}' ;;\n{one}esac\n")
    path.chmod(0o755)


class TestSysupdateCheck(unittest.TestCase):
    """systemd-sysupdate (kde-linux.md K4): after in-guest.sh's "newest V" and the reboot, V must be
    booted and its UKI's boot counter gone."""

    def check(self, answers, version="3", timeout=None):
        calls = []

        class VM:
            def ssh(self, script, timeout, log=True):
                calls.append(script)
                if script.startswith(VU.SBIN + "echo \"booted="):
                    a = answers.pop(0) if len(answers) > 1 else answers[0]
                    return subprocess.CompletedProcess([], 255 if a is None else 0, a or "", "")
                return subprocess.CompletedProcess([], 0, "", "")
        g = types.SimpleNamespace(note=lambda m: None, log=types.SimpleNamespace(name="update.log"))
        res = {}
        with mock.patch.object(VU, "stopping", TestSnapcoreSettle.Stop()), \
                mock.patch.object(VU, "SU_BLESS_TIMEOUT", VU.SU_BLESS_TIMEOUT if timeout is None else timeout):
            VU.sysupdate_check(VM(), g, version, res)
        return res, calls

    def test_blessed_at_once_or_later(self):
        res, _ = self.check(["booted=3\nuki=kde-linux_3.efi\n"])
        self.assertEqual(res["sysupdate"], {"expected": "3", "booted": "3", "ukis": ["kde-linux_3.efi"]})
        res, calls = self.check(["booted=3\nuki=kde-linux_3+1-1.efi\n", None, "booted=3\nuki=kde-linux_3.efi\n"])
        self.assertEqual((len(calls), res["sysupdate"]["ukis"]), (3, ["kde-linux_3.efi"]))

    def test_failures(self):
        for answer, why in (("booted=2\nuki=kde-linux_3+0-2.efi\n", "booted version 2, not the newest installed, 3"),
                            ("booted=3\nuki=kde-linux_3+1-1.efi\n", "still has a boot counter: kde-linux_3+1-1.efi"),
                            ("booted=3\n", "no UKI of it is on the ESP")):
            with self.assertRaises(VU.Failed) as e:
                self.check([answer], timeout=0)
            self.assertIn(why, str(e.exception))

    def test_the_state_script(self):
        s = VU.SU_STATE.replace("@V@", "202612030254")
        self.assertNotIn("@V@", s)
        self.assertEqual(subprocess.run(["sh", "-n"], input=s, capture_output=True, text=True).returncode, 0)
        self.assertEqual(VU.SU_NEWEST.search("x\nin-guest: sysupdate: newest 202612030254\n")[1], "202612030254")

    def test_the_state_script_runs(self):
        d = Path(tempfile.mkdtemp(prefix="t2-sysupdate-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "os-release").write_text('IMAGE_ID=kde-linux\nIMAGE_VERSION="3"\n')
        (d / "su").write_text("""#!/bin/sh
echo "$4" >>%s/asked
echo '{"version":"3","contents":[{"type":"regular-file","path":"/system/kde-linux_3.erofs"},{"type":"regular-file","path":"/boot/EFI/Linux/kde-linux_3+1-1.efi"}]}'
""" % d)
        (d / "su").chmod(0o755)
        s = VU.SU_STATE.replace("@V@", "3").replace("/etc/os-release", f"{d}/os-release").replace("/usr/lib/systemd/systemd-sysupdate", f"{d}/su")
        r = subprocess.run(["sh", "-c", s], capture_output=True, text=True)
        self.assertEqual(r.stdout, "booted=3\nuki=kde-linux_3+1-1.efi\n", r.stderr)
        self.assertEqual((d / "asked").read_text(), "3\n")


class TestSnapcoreSettle(unittest.TestCase):
    """Ubuntu Core (ubuntu-core.md U4): after in-guest.sh's "restart pending", vm-update's reboot
    completes snapd's change; snapcore_settle reboots while one waits for a restart, waits out
    snapd's own, and wants the change Done and the auto-refreshes held again."""

    class Stop:
        def is_set(self):
            return False

        def wait(self, _=None):
            return False

    class VM:
        def __init__(self, answers):
            self.answers, self.calls, self.boots = list(answers), [], []

        def ssh(self, script, timeout, log=True):
            if "snap changes" in script:
                self.calls.append("state")
                a = self.answers.pop(0) if len(self.answers) > 1 else self.answers[0]
                return subprocess.CompletedProcess([], 255 if a is None else 0, a or "", "")
            self.calls.append("reboot" if script == VU.REBOOT else script.split("\n")[-1])
            return subprocess.CompletedProcess([], 0, "", "")

        def type_passphrase(self):
            pass

        def wait_ssh(self, rebooting=False):
            self.boots.append(rebooting)

    def settle(self, answers):
        vm = self.VM(answers)
        g = types.SimpleNamespace(note=lambda m: None, log=types.SimpleNamespace(name="update.log"))
        res = {}
        with mock.patch.object(VU, "stopping", self.Stop()):
            VU.snapcore_settle(vm, g, "7", res)
        return vm, res

    def test_the_state_script(self):
        s = VU.SNAP_STATE.replace("CHANGE", "7")
        self.assertIn('$1 == "7"', s)
        self.assertNotIn("CHANGE", s)
        r = subprocess.run(["sh", "-n"], input=s, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(VU.SNAP_PENDING.search("x\nin-guest: snapcore: restart pending 7\n")[1], "7")

    def test_reboot_guest(self):
        class VM(self.VM):
            def ssh(self, script, timeout, log=True):
                self.calls.append("reboot")
                return subprocess.CompletedProcess([], 255 if len(self.calls) < 3 else 0, "", "")
        g = types.SimpleNamespace(note=lambda m: None, log=types.SimpleNamespace(name="update.log"))
        vm = VM([])
        with mock.patch.object(VU, "stopping", self.Stop()):
            VU.reboot_guest(vm, g)
        self.assertEqual((vm.calls, vm.boots), (["reboot"] * 3, [True]))
        vm.ssh = lambda script, timeout, log=True: subprocess.CompletedProcess([], 255, "", "")
        with mock.patch.object(VU, "stopping", self.Stop()), self.assertRaises(VU.Failed) as e:
            VU.reboot_guest(vm, g)
        self.assertIn("reboot command failed", str(e.exception))

    def test_reboot_first_is_what_in_guest_says(self):
        src = (TESTVM / "update" / "in-guest.sh").read_text()
        said = re.findall(r'say "(reboot first: [^"]*)"\n\s*exit 4', src)
        self.assertTrue(said)
        for s in said:
            self.assertEqual(VU.REBOOT_FIRST.search(f"x\nin-guest: {s}\n")[1], s[len("reboot first: "):])

    def test_a_restart_more_then_settled(self):
        vm, res = self.settle(["busy 7:Doing\nchange Doing", "restart 7:Wait\nchange Wait",
                               None, "busy 7:Doing\nchange Doing", "settled\nchange Done", "settled\nchange Done"])
        self.assertEqual(res["snapcore"], {"change": "7", "status": "Done", "reboots_more": 1})
        self.assertEqual(vm.calls.count("reboot"), 1)
        self.assertEqual(vm.boots, [True, False])        # its reboot, then one of snapd's own
        self.assertEqual(vm.calls[-1], "snap refresh --hold")

    def test_settled_needs_two_and_done(self):
        vm, res = self.settle(["settled\nchange Done", "busy 9:Doing\nchange Done", "settled\nchange Done",
                               "settled\nchange Done"])
        self.assertEqual(vm.calls.count("state"), 4)
        with self.assertRaises(VU.Failed) as e:
            self.settle(["settled\nchange Error"])
        self.assertIn("ended Error", str(e.exception))
        with self.assertRaises(VU.Failed) as e:
            self.settle(["restart 7:Wait\nchange Wait"])
        self.assertIn("reboots more", str(e.exception))


class TestRebootScript(unittest.TestCase):
    """REBOOT under stub commands: on Linux with /boot on XFS it freezes and thaws /boot's file
    system after the sync, so that GRUB, which never replays XFS's log, reads what the update
    wrote (alpine324-lvm, GuestTest2 t2v-20261204T0725-2db8: the old kernel booted without its
    modules, no AF_PACKET for udhcpc, no SSH)."""

    TAIL = " >/dev/null 2>&1 </dev/null &"

    def run_reboot(self, system="Linux", fstype="xfs", tools=("fsfreeze",), freeze_rc=0):
        """(exit status, the stubs' calls in order).  TOOLS, the freeze tools there are; each
        fails its freeze with FREEZE_RC."""
        self.assertTrue(VU.REBOOT.startswith(VU.SBIN) and VU.REBOOT.endswith(self.TAIL))
        body = VU.REBOOT[len(VU.SBIN):-len(self.TAIL)]     # in the foreground, on the stubs' PATH
        d = Path(tempfile.mkdtemp(prefix="t2-reboot-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "bin").mkdir()
        log = f'echo "${{0##*/}} $*" >>{d}/calls'
        stubs = {"uname": f"echo {system}", "sleep": log, "sync": log, "reboot": log, "shutdown": log,
                 "stat": f'{log}; [ "$*" = "-f -c %T /boot" ] && echo {fstype}'}
        for tool in tools:
            stubs[tool] = f'{log}; [ "$1" = -f ] && exit {freeze_rc}; exit 0'
        for name, text in stubs.items():
            (d / "bin" / name).write_text("#!/bin/sh\n" + text + "\n")
            (d / "bin" / name).chmod(0o755)
        r = subprocess.run(["/bin/sh", "-c", body], capture_output=True, text=True,
                           env={"PATH": str(d / "bin")}, timeout=30)
        calls = (d / "calls").read_text().splitlines() if (d / "calls").exists() else []
        return r.returncode, calls

    def freezes(self, calls):
        return [c for c in calls if c.split()[0] in ("fsfreeze", "xfs_io", "xfs_freeze")]

    def test_xfs_boot_frozen_and_thawed_before_the_reboot(self):
        rc, calls = self.run_reboot()
        self.assertEqual(rc, 0)
        self.assertEqual([c for c in calls if c != "stat -f -c %T /boot"],
                         ["sleep 1", "sync ", "fsfreeze -f /boot", "fsfreeze -u /boot", "reboot "])

    def test_xfs_io_freezes_and_thaws_in_one_process(self):
        """Alpine's xfsprogs-extra (alpine324-lvm): no fsfreeze, so xfs_io, read-only (/boot is a
        directory) and in expert mode, freezing and thawing with no gap between."""
        for tools in (("xfs_io",), ("xfs_io", "xfs_freeze")):
            with self.subTest(tools=tools):
                rc, calls = self.run_reboot(tools=tools)
                self.assertEqual(rc, 0)
                self.assertEqual(self.freezes(calls), ["xfs_io -x -r -c freeze -c thaw /boot"])
                self.assertEqual(calls[-1], "reboot ")

    def test_xfs_freeze_last(self):
        rc, calls = self.run_reboot(tools=("xfs_freeze",))
        self.assertEqual(self.freezes(calls), ["xfs_freeze -f /boot", "xfs_freeze -u /boot"])
        self.assertEqual(calls[-1], "reboot ")

    def test_fsfreeze_first(self):
        rc, calls = self.run_reboot(tools=("fsfreeze", "xfs_io", "xfs_freeze"))
        self.assertEqual(self.freezes(calls), ["fsfreeze -f /boot", "fsfreeze -u /boot"])

    def test_thawed_and_rebooted_when_the_freeze_fails(self):
        for tools, last3 in ((("fsfreeze",), ["fsfreeze -f /boot", "fsfreeze -u /boot", "reboot "]),
                             (("xfs_freeze",), ["xfs_freeze -f /boot", "xfs_freeze -u /boot", "reboot "])):
            with self.subTest(tools=tools):
                rc, calls = self.run_reboot(tools=tools, freeze_rc=1)
                self.assertEqual(calls[-3:], last3)

    def test_no_freeze_elsewhere(self):
        all3 = ("fsfreeze", "xfs_io", "xfs_freeze")
        for kw, last in (({"fstype": "ext2/ext3", "tools": all3}, "reboot "),
                         ({"fstype": "btrfs", "tools": all3}, "reboot "),
                         ({"tools": ()}, "reboot "), ({"system": "FreeBSD", "tools": all3}, "reboot "),
                         ({"system": "Haiku", "tools": all3}, "shutdown -r -q")):
            with self.subTest(**kw):
                rc, calls = self.run_reboot(**kw)
                self.assertEqual(rc, 0)
                self.assertFalse(self.freezes(calls), calls)
                self.assertEqual(calls[-1], last)

    def test_parses_as_sh(self):
        r = subprocess.run(["sh", "-n"], input=VU.REBOOT, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)


class TestGate(unittest.TestCase):
    def gate(self, cmd):
        m = VU.merge_decision(A, A + "pkg new 1 amd64\n", [])
        return m

    def test_0_merges(self):
        m = self.gate("")
        VU.run_gate("exit 0", m, FakeGuest())
        self.assertTrue(m["decided"])
        self.assertEqual(m["gate"], 0)

    def test_10_blocks(self):
        m = self.gate("")
        with self.assertRaises(VU.Blocked) as c:
            VU.run_gate("echo 'after:boot-state new: failed.service'; exit 10", m, FakeGuest())
        self.assertEqual(c.exception.rc, 10)
        self.assertFalse(m["decided"])
        self.assertEqual(m["gate"], 10)
        self.assertIn("failed.service", m["why"])

    def test_anything_else_fails_without_a_merge(self):
        m = self.gate("")
        with self.assertRaises(VU.Failed) as c:
            VU.run_gate("exit 3", m, FakeGuest())
        self.assertNotIsInstance(c.exception, VU.Blocked)
        self.assertFalse(m["decided"])
        self.assertEqual(m["gate"], 3)


    def test_a_stop_is_no_gate_verdict(self):
        m = self.gate("")
        VU.stopping.set()
        self.addCleanup(VU.stopping.clear)
        with self.assertRaisesRegex(VU.Failed, "^stopped$"):
            VU.run_gate("exit 3", m, FakeGuest())
        self.assertIsNone(m["gate"])


# --- who may merge -------------------------------------------------------------------------------

class TestRefusals(TempDir):
    def setUp(self):
        super().setUp()
        self.home = self.tmp / "home"
        self.real = self.home / "backotter-work"
        (self.real / "testvm").mkdir(parents=True)
        (self.real / "vms").mkdir()
        self.env = mock.patch.dict(os.environ, {"HOME": str(self.home)})
        self.env.start()
        self.addCleanup(self.env.stop)
        for v in ("T2_HOST_ROOT", "T2_WORK"):
            os.environ.pop(v, None)

    def at(self, work, testvm):
        return mock.patch.multiple(VU, WORK=work, VMS=work / "vms", TESTVM=testvm)

    def test_the_real_tree_as_it_is(self):
        with self.at(self.real, self.real / "testvm"):
            VU.refuse_real_update()

    def test_the_default_root_named_is_no_refusal(self):
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_HOST_ROOT": "/bkoscratch/test2"}):
            VU.refuse_real_update()

    def test_a_non_default_root_with_the_real_tree(self):
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_HOST_ROOT": str(self.tmp / "s")}):
            with self.assertRaisesRegex(VU.Failed, "T2_HOST_ROOT"):
                VU.refuse_real_update()
            with self.assertRaisesRegex(VU.Failed, "T2_HOST_ROOT"):
                VU.refuse_on_real_tree()               # --finish's check

    def test_a_non_default_work_with_the_real_tree(self):
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_WORK": str(self.tmp / "w")}):
            with self.assertRaisesRegex(VU.Failed, "T2_WORK"):
                VU.refuse_real_update()

    def test_t2_work_naming_the_real_tree_is_no_refusal(self):
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_WORK": str(self.real)}):
            VU.refuse_real_update()

    def test_a_world_may(self):
        w = self.tmp / "world"
        (w / "testvm").mkdir(parents=True)
        (w / "vms").mkdir()
        with self.at(w, w / "testvm"), mock.patch.dict(os.environ, {"T2_HOST_ROOT": str(self.tmp / "s"), "T2_WORK": str(w)}):
            VU.refuse_real_update()

    def test_a_private_copy_is_refused(self):
        copy_ = self.tmp / "copy"
        (copy_ / "testvm").mkdir(parents=True)
        with self.at(self.real, copy_ / "testvm"):
            with self.assertRaisesRegex(VU.Failed, "synced tree"):
                VU.refuse_real_update()

    def test_a_copy_with_no_vms_is_refused(self):
        w = self.tmp / "copy"
        (w / "testvm").mkdir(parents=True)
        with self.at(w, w / "testvm"):
            with self.assertRaisesRegex(VU.Failed, "no .*vms"):
                VU.refuse_real_update()

    def world(self):
        w = self.tmp / "world"
        (w / "testvm").mkdir(parents=True)
        (w / "vms" / "g1").mkdir(parents=True)
        return w

    def test_a_world_that_doesnt_say_where_it_is_elsewhere(self):
        w = self.world()
        os.environ.pop("VM_UPDATE_REMOTE_VMS", None)
        with self.at(w, w / "testvm"):
            with self.assertRaisesRegex(VU.Failed, "VM_UPDATE_REMOTE_VMS"):
                VU.refuse_unaimed_world(["cinqcent.local"], False)
            with self.assertRaisesRegex(VU.Failed, "VM_UPDATE_REMOTE_VMS"):
                VU.refuse_unaimed_world([], True)              # the fleet lock is over there
            VU.refuse_unaimed_world([], False)                 # --hosts '' on the first host
            with mock.patch.dict(os.environ, {"VM_UPDATE_REMOTE_VMS": "backotter-work/t/world/vms"}):
                VU.refuse_unaimed_world(["cinqcent.local"], True)

    def test_the_real_tree_needs_no_remote_path(self):
        os.environ.pop("VM_UPDATE_REMOTE_VMS", None)
        with self.at(self.real, self.real / "testvm"):
            VU.refuse_unaimed_world(["cinqcent.local"], True)

    def main(self, *argv):
        err = io.StringIO()
        with mock.patch.object(sys, "argv", ["vm-update", *argv]), contextlib.redirect_stderr(err):
            return VU.main(), err.getvalue()

    def test_sidecar_writers_are_refused_in_an_unaimed_world(self):
        w = self.world()
        os.environ.pop("VM_UPDATE_REMOTE_VMS", None)
        with self.at(w, w / "testvm"):
            for argv in (["--reproject", "g1"], ["--probe", "--write-fingerprint", "g1"], ["--status", "g1"], ["--finish", "g1"], ["g1"]):
                rc, err = self.main("--hosts", "elsewhere.local", *argv)
                self.assertEqual(rc, 1, argv)
                self.assertIn("VM_UPDATE_REMOTE_VMS", err, argv)

    def test_sidecar_writers_are_refused_on_the_real_tree_in_a_test(self):
        (self.real / "vms" / "g1").mkdir()
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_HOST_ROOT": str(self.tmp / "s")}):
            for argv in (["--reproject", "g1"], ["--probe", "--write-fingerprint", "g1"]):
                rc, err = self.main("--hosts", "", *argv)
                self.assertEqual(rc, 1, argv)
                self.assertIn("T2_HOST_ROOT", err, argv)

    def test_a_refused_probe_still_writes_its_result(self):
        (self.real / "vms" / "g1").mkdir()
        out = self.tmp / "out"
        with self.at(self.real, self.real / "testvm"), mock.patch.dict(os.environ, {"T2_HOST_ROOT": str(self.tmp / "s")}):
            rc, err = self.main("--hosts", "", "--probe", "--write-fingerprint", "--out", str(out), "g1")
        res = json.loads((out / "result.json").read_text())
        self.assertEqual((res["mode"], res["rc"]), ("probe", 1))

    def test_finish_with_no_vms_is_a_refusal(self):
        w = self.tmp / "copy"
        (w / "testvm").mkdir(parents=True)
        os.environ.pop("VM_UPDATE_REMOTE_VMS", None)
        with self.at(w, w / "testvm"):
            rc, err = self.main("--hosts", "", "--finish", "g1") if VU.on_first_host() else (1, "no vms")
        self.assertEqual(rc, 1)
        self.assertIn("vms", err)
        with self.at(w, w / "testvm"), self.assertRaisesRegex(VU.Failed, "no .*vms"):
            VU.refuse_no_vms()

    def test_the_real_tree_by_another_mount_is_the_real_tree(self):
        other = self.tmp / "bkoscratch-work"
        other.mkdir()
        with mock.patch.object(VU.os.path, "samefile", lambda a, b: True):
            self.assertTrue(VU.real_tree(other))
        self.assertFalse(VU.real_tree(other))

    def test_same_path_of_something_missing(self):
        self.assertFalse(VU.same_path(self.tmp / "no", self.tmp / "nor"))
        self.assertTrue(VU.same_path(self.tmp / "no", self.tmp / "no"))

    def test_a_link_for_vms_is_refused(self):
        w = self.tmp / "world"
        (w / "testvm").mkdir(parents=True)
        (w / "vms").symlink_to(self.real / "vms")
        with self.at(w, w / "testvm"):
            with self.assertRaisesRegex(VU.Failed, "link"):
                VU.refuse_real_update()


class TestArguments(unittest.TestCase):
    def main(self, *argv):
        with mock.patch.object(sys, "argv", ["vm-update", *argv]):
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                try:
                    rc = VU.main()
                except SystemExit as e:
                    rc = e.code
        return rc, out.getvalue() + err.getvalue()

    def test_help_names_every_option(self):
        rc, text = self.main("--help")
        self.assertEqual(rc, 0)
        for opt in ("--try", "--probe", "--hosts", "--jobs", "--cpus", "--memory", "--out", "--hook", "--push", "--write-fingerprint",
                    "--merge-gate", "--keep-failed", "--status", "--finish", "--reproject", "--sync-fingerprints", "--hold-fleet-lock", "VM_UPDATE_RAM",
                    "VM_UPDATE_ROUND", "BKO_WORK", "VM_UPDATE_REMOTE_VMS", "VM_UPDATE_HOLT_BIN"):
            self.assertIn(opt, text, opt)

    def refused(self, *argv):
        rc, text = self.main(*argv)
        self.assertEqual(rc, 2, text)
        return text

    def test_modes_dont_combine(self):
        self.assertIn("don't combine", self.refused("--try", "--probe", "g"))

    def test_keep_failed_not_on_a_real_update(self):
        self.assertIn("--keep-failed", self.refused("--keep-failed", "g"))

    def test_merge_gate_only_real(self):
        self.assertIn("--merge-gate", self.refused("--try", "--merge-gate", "x", "g"))

    def test_try_writes_no_fingerprint(self):
        self.assertIn("--write-fingerprint", self.refused("--try", "--write-fingerprint", "g"))

    def test_a_hook_needs_out_and_a_file(self):
        self.assertIn("--hook", self.refused("--try", "--hook", "before=/nonexistent", "--out", "/tmp/x", "g"))
        self.assertIn("--out", self.refused("--try", "--hook", f"before={__file__}", "g"))
        self.assertIn("--hook", self.refused("--try", "--hook", f"during={__file__}", "--out", "/tmp/x", "g"))

    def test_hold_takes_no_guests(self):
        self.assertIn("no guests", self.refused("--hold-fleet-lock", "t2v-1", "g"))

    def test_no_guests(self):
        self.assertIn("no guests", self.refused("--try"))

    def test_a_reservation_is_one_guests(self):
        with mock.patch.dict(os.environ, {"VM_UPDATE_RAM": "4"}):
            self.assertIn("VM_UPDATE_RAM", self.refused("--try", "a", "b"))
            self.assertIn("VM_UPDATE_RAM", self.refused("--probe", "a", "b"))


# --- the host mount check, with stand-in commands -------------------------------------------------

class TestHostMount(World):
    def setUp(self):
        super().setUp()
        self.d = self.guest_dir()
        self.cmds = []
        self.answers = {}
        for p in (mock.patch.object(VU, "run", self.fake_run), mock.patch.object(VU.tempfile, "tempdir", str(self.tmp))):
            p.start()
            self.addCleanup(p.stop)
        os.environ.pop("VM_MOUNT_NBD", None)

    def fake_run(self, cmd, **kw):
        self.cmds.append(cmd)
        name = next((Path(c).name for c in cmd if Path(c).name in ("vm-mount", "vm-umount", "findmnt")), "?")
        rc, out, err = self.answers.get(name, (0, "", ""))
        if name == "findmnt" and out == "MP":
            out = f"{cmd[-1]} /dev/nbd14p2 bcachefs\n{cmd[-1]}/boot /dev/nbd14p1 vfat\n"
        return subprocess.CompletedProcess(cmd, rc, out, err)

    def named(self, name):
        return [c for c in self.cmds if any(Path(x).name == name for x in c)]

    def test_a_guest_not_linux_is_passed_by_with_no_command(self):
        g = VU.Guest("g1")
        for uname, said in (("FreeBSD 15.0-RELEASE", "UFS"), ("SunOS 5.11", "illumos"), ("Haiku 1", "BFS"),
                            ("OpenBSD 7.8", "disklabel"), ("NetBSD 11.0", "FFSv2"), ("DragonFly 6.4", "HAMMER2"),
                            ("Plan9 4", "only Linux")):
            rec = VU.host_mount(g, {}, uname)
            self.assertIsNone(rec["ok"])
            self.assertIn(said, rec["why"])
        self.assertEqual(self.cmds, [])

    def test_mounts_the_overlay_read_only_then_unmounts(self):
        (self.d / "g1-1.qcow2").write_text("image")
        (self.d / "vm-run-options").write_text("--uefi --disk g1-1.qcow2\n")
        (self.d / "luks-passphrase").write_text("pw\n")
        g = VU.Guest("g1")
        self.answers["findmnt"] = (0, "MP", "")
        self.answers["vm-mount"] = (0, "Mounted\n", "vm-mount: skipping /data: UUID=x is not on this image\n")
        with mock.patch.dict(os.environ, {"VM_MOUNT_NBD": "nbd14 nbd15"}):
            rec = VU.host_mount(g, {g.path("g1.qcow2"): "/ram/o"}, "Linux 6.18.3")
        self.assertTrue(rec["ok"])
        self.assertEqual(len(rec["mounts"]), 2)
        self.assertEqual(rec["warnings"], ["vm-mount: skipping /data: UUID=x is not on this image"])
        self.assertIsNone(rec["left"])
        mount = self.named("vm-mount")[0]
        self.assertEqual(mount[:3], ["sudo", "-n", "env"])
        self.assertIn("VM_MOUNT_NBD=nbd14 nbd15", mount)
        at = mount.index(str(VU.TESTVM / "vm-mount"))
        mp = mount[-1]
        self.assertEqual(mount[at + 1:], ["--ro", "--disk", g.path("g1-1.qcow2"), "--key", str(self.d / "luks-passphrase"),
                                          "/ram/o", mp])
        umount = self.named("vm-umount")
        self.assertEqual(len(umount), 1)
        self.assertEqual(umount[0][-1], mp)
        self.assertFalse(os.path.exists(mp))

    def test_the_initramfs_key_file_unlocks_too(self):
        (self.d / "luks-keyfile").write_text("k")
        self.answers["findmnt"] = (0, "MP", "")
        VU.host_mount(VU.Guest("g1"), {}, "Linux 6.18.3")
        mount = self.named("vm-mount")[0]
        self.assertEqual(mount[mount.index("--key") + 1], str(self.d / "luks-keyfile"))

    def test_a_mount_that_fails_is_a_failure_and_still_unmounts(self):
        g = VU.Guest("g1")
        self.answers["vm-mount"] = (1, "", "mount: wrong fs type\nvm-mount: no partition holds /etc/fstab\n")
        self.answers["vm-umount"] = (1, "", "vm-umount: /tmp/x was not mounted by vm-mount\n")
        rec = VU.host_mount(g, {}, "Linux 6.18.3")
        self.assertFalse(rec["ok"])
        self.assertEqual(rec["why"], "vm-mount --ro exit status 1")
        self.assertEqual(rec["tail"][-1], "vm-mount: no partition holds /etc/fstab")
        self.assertIsNone(rec["left"])                  # vm-mount undid itself
        self.assertEqual(len(self.named("vm-umount")), 1)
        self.assertEqual(self.named("findmnt"), [])

    def test_no_openzfs_here_passes_the_guest_by(self):
        self.answers["vm-mount"] = (1, "", "vm-mount: /dev/nbd3p3 is ZFS, but this host has no OpenZFS\n"
                                           "vm-mount: no partition holds /etc/fstab\n")
        rec = VU.host_mount(VU.Guest("g1"), {}, "Linux 6.8.0")
        self.assertIsNone(rec["ok"])
        self.assertEqual(rec["by"], "no OpenZFS here")
        self.assertEqual(len(self.named("vm-umount")), 1)

    def test_nothing_mounted_after_success_is_a_failure(self):
        g = VU.Guest("g1")
        self.answers["findmnt"] = (1, "", "")
        rec = VU.host_mount(g, {}, "Linux 6.18.3")
        self.assertFalse(rec["ok"])
        self.assertIn("nothing is mounted", rec["tail"][-1])

    def test_an_unmount_that_fails_is_reported(self):
        g = VU.Guest("g1")
        self.answers["findmnt"] = (0, "MP", "")
        self.answers["vm-umount"] = (1, "", "vm-umount: could not export ZFS pool vm-mount-7\n")
        rec = VU.host_mount(g, {}, "Linux 6.18.3")
        self.assertTrue(rec["ok"])
        self.assertIn("could not export ZFS pool vm-mount-7", rec["left"])
        self.assertIn("by hand", rec["left"])


# --- the flow, with a stand-in VM ----------------------------------------------------------------

BEFORE = "base pm dpkg\npkg a 1 amd64\n"
AFTER = "base pm dpkg\npkg a 2 amd64\n"


class FakeVM:
    last = None
    in_guest = "in-guest: updated\n"
    listings = (BEFORE, AFTER)
    hook_output = "=== end\n"
    fail_in = None
    stalls = 0                                 # first boots that stall (wait_ssh with stall_s)
    made = []

    def __init__(self, g, memory, cpus, guest_vars=False):
        FakeVM.last = self
        FakeVM.made.append(self)
        self.guest_vars = guest_vars
        self.g, self.port, self.ram_dir, self.reserved = g, 2222, str(g.dir / f".vm-update-run.{len(FakeVM.made)}"), None
        self.peak_kib, self.overrun = 123, None
        os.makedirs(self.ram_dir, exist_ok=True)
        self.calls, self.discarded, self.kept = [], False, False
        self.stall_s = []
        self.queue = list(self.listings)
        if g.serial_path.parent.is_dir():          # as VM: the console, written afresh
            g.serial_path.write_bytes(f"boot {len(FakeVM.made)}\n".encode())

    def wait_ssh(self, rebooting=False, stall_s=None):
        self.calls.append("reboot-up" if rebooting else "up")
        self.stall_s.append(stall_s)
        if stall_s and FakeVM.stalls:
            FakeVM.stalls -= 1
            raise VU.Stalled("the guest stalled while booting: no console output and no disk write for 300 s", self.g.serial_path)
        if not stall_s and not rebooting and FakeVM.stalls:
            raise VU.Failed(f"no SSH as root within {VU.SSH_UP_TIMEOUT} s; see {self.g.serial_path}")

    def ssh_checked(self, script, timeout, log=False):
        if script.startswith("uname"):
            self.calls.append("uname")
            return subprocess.CompletedProcess([], 0, "Linux 6.1\n", "")
        self.calls.append("hook")
        return subprocess.CompletedProcess([], 0, self.hook_output, "")

    def ssh(self, script, timeout, log=True):
        if "t2-section: prologue" in script:
            self.calls.append("in-guest")
            if self.fail_in:
                return subprocess.CompletedProcess([], self.fail_in, "E: Failed to fetch x\n", "")
            return subprocess.CompletedProcess([], 0, self.in_guest, "")
        if "fstrim" in script:
            self.calls.append("trim")
            return subprocess.CompletedProcess([], 0, "", "")
        self.calls.append("ssh")
        return subprocess.CompletedProcess([], 0, "", "")

    def uptime(self):
        return None

    def type_passphrase(self):
        pass

    def journal_start(self):
        self.calls.append("journal-start")

    def journal_before_reboot(self):
        self.calls.append("journal-pre")

    def save_journal(self):
        self.calls.append("journal-save")

    def listing(self):
        self.calls.append("pkgset")
        return self.queue.pop(0)

    def put(self, local, remote):
        self.calls.append(f"put {remote}")
        return 0

    def dump(self, uname):
        self.calls.append("dump")
        return json.dumps(dump_of("debian12")).encode(), ""

    def poweroff(self):
        self.save_journal()                    # as VM.poweroff
        self.calls.append("poweroff")
        return {self.g.path(self.g.images[0]): str(Path(self.ram_dir) / "o")}

    def discard(self, keep=False):
        self.discarded, self.kept = True, keep


class TestFlow(World):
    def setUp(self):
        super().setUp()
        self.d = self.guest_dir()
        self.state = {"generation": "a" * 64, "updates": 3, "sha256": {"g1.qcow2": "b" * 64}}
        (self.d / "image-state").write_text(json.dumps(self.state))
        FakeVM.in_guest, FakeVM.listings, FakeVM.hook_output, FakeVM.fail_in = "in-guest: updated\n", (BEFORE, AFTER), "=== end\n", None
        FakeVM.stalls, FakeVM.made = 0, []
        self.shipped = []
        self.mount_rec = {"ok": True, "why": None, "mounts": ["/tmp/m / ext4"], "warnings": [], "tail": [], "left": None, "by": None}
        self.out = self.tmp / "out"
        ps = (FIX / "pkgset" / "debian12.txt").read_text()
        FakeVM.listing_after = ps
        p = [mock.patch.object(VU, "VM", FakeVM),
             mock.patch.object(VU, "check_hosts", lambda g, h, start, exclude=None, ref=None: {None: self.state}),
             mock.patch.object(VU, "ship_and_commit", self.ship),
             mock.patch.object(VU, "host_mount", self.mount),
             mock.patch.object(VU, "by_hand_row", lambda *a: None),
             mock.patch.object(VU, "fingerprint_mod", lambda: self.fp()),
             mock.patch.object(VU.os.path, "getsize", lambda p: 5 << 20)]
        for x in p:
            x.start()
            self.addCleanup(x.stop)

    def fp(self):
        """fingerprint.py, its build taking any listing as debian12's."""
        m = types.SimpleNamespace(**{k: getattr(FP, k) for k in ("NoFingerprint", "sidecar")})
        m.build = lambda dump, listing: build("debian12")
        return m

    def mount(self, g, overlays, uname):
        FakeVM.last.calls.append("host-mount")
        self.mounted = overlays
        return dict(self.mount_rec)

    def ship(self, g, hosts, overlays, states, rec, dump, listing, ref=None):
        self.shipped.append(rec)
        self.ship_to = (list(hosts), ref)
        FakeVM.last.calls.append("ship")
        return "c" * 64

    def args(self, **kw):
        base = dict(try_=False, probe=False, status=False, finish=False, reproject=False, out=str(self.out), hook=None, push=None,
                    write_fingerprint=False, merge_gate=None, keep_failed=False, memory=None, cpus=None, guest_vars=False,
                    guests=["g1"])
        base.update(kw)
        return types.SimpleNamespace(**base)

    def hook_files(self, **names):
        out = []
        for phase, name in names.items():
            f = self.tmp / name
            f.write_text("echo x\n")
            out.append(f"{phase}={f}")
        return out

    def run_update(self, **kw):
        msg = VU.update("g1", self.args(**kw), [None])
        return msg, json.loads((self.out / "result.json").read_text())

    def fails(self, exc, **kw):
        with self.assertRaises(exc) as c:
            VU.update("g1", self.args(**kw), [None])
        return c.exception, json.loads((self.out / "result.json").read_text())

    def calls(self):
        return FakeVM.last.calls

    def test_real_order(self):
        msg, res = self.run_update(hook=self.hook_files(before="before", after="after"), merge_gate="exit 0")
        c = self.calls()
        self.assertEqual([x for x in c if x not in ("uname", "ssh", "reboot-up", "up") and not x.startswith("journal-")],
                         ["hook", "pkgset", "in-guest", "hook", "pkgset", "dump", "trim", "poweroff", "host-mount", "ship"])
        # the journal: from the first boot's SSH, read before the reboot and just before the power-off
        self.assertEqual([x for x in c if x in ("up", "reboot-up", "poweroff") or x.startswith("journal-")],
                         ["up", "journal-start", "journal-pre", "reboot-up", "journal-save", "poweroff"])
        self.assertEqual(res["phase"], "done")
        self.assertEqual(res["rc"], 0)
        self.assertTrue(res["merged"])
        self.assertEqual(res["generation_before"], "a" * 64)
        self.assertEqual(res["generation_after"], "c" * 64)
        self.assertEqual(res["merge"]["gate"], 0)
        self.assertTrue(res["merge"]["decided"])
        self.assertEqual(res["trim_rc"], 0)
        self.assertIsNotNone(res["fingerprint"])
        self.assertIsNotNone(self.shipped[0])
        self.assertTrue(FakeVM.last.discarded)
        for key in ("guest", "mode", "uname", "overlay_mib", "overlay_dir", "ram_peak_kib", "reserved_gib", "overrun", "wall_s", "tail", "hooks"):
            self.assertIn(key, res)

    def test_nothing_changed(self):
        FakeVM.listings = (BEFORE, BEFORE)
        msg, res = self.run_update()
        self.assertIn("nothing changed; no merge", msg)
        c = self.calls()
        self.assertNotIn("trim", c)
        self.assertNotIn("ship", c)
        self.assertFalse(res["merged"])
        self.assertEqual(res["generation_after"], "a" * 64)
        self.assertIsNone(res["trim_rc"])
        side = json.loads((self.d / VU.FP_FILE).read_text())
        self.assertEqual(side["source"], "update-nochange")
        self.assertEqual(side["generation"], "a" * 64)

    def test_nothing_changed_with_a_current_fingerprint_dumps_nothing(self):
        FakeVM.listings = (BEFORE, BEFORE)
        (self.d / VU.FP_FILE).write_text(json.dumps({"generation": "a" * 64}))
        self.run_update()
        self.assertNotIn("dump", self.calls())

    def test_nothing_changed_with_an_old_generations_fingerprint(self):
        FakeVM.listings = (BEFORE, BEFORE)
        (self.d / VU.FP_FILE).write_text(json.dumps({"generation": "0" * 64}))
        self.run_update()
        self.assertIn("dump", self.calls())

    def test_a_step_alone_merges(self):
        FakeVM.listings = (BEFORE, BEFORE)
        FakeVM.in_guest = "in-guest: step: rc.conf: IPv4 first\nin-guest: updated\n"
        msg, res = self.run_update()
        self.assertTrue(res["merged"])
        self.assertEqual(res["merge"]["steps"], ["rc.conf: IPv4 first"])

    def test_unknown_merges(self):
        FakeVM.listings = ("unknown x\n", "unknown x\n")
        msg, res = self.run_update()
        self.assertTrue(res["merged"])
        self.assertTrue(res["merge"]["unknown"])

    def test_gate_blocks(self):
        e, res = self.fails(VU.Blocked, merge_gate="echo new line; exit 10")
        self.assertEqual(res["rc"], 10)
        self.assertFalse(res["merged"])
        self.assertEqual(res["merge"]["gate"], 10)
        self.assertIn("new line", res["merge"]["why"])
        self.assertNotIn("trim", self.calls())
        self.assertNotIn("ship", self.calls())
        self.assertEqual(res["generation_after"], "a" * 64)

    def test_the_gate_reads_the_hooks_results(self):
        seen = {}

        def gate(cmd, m, g):
            seen.update(json.loads((self.out / "result.json").read_text()))
        with mock.patch.object(VU, "run_gate", gate):
            self.run_update(hook=self.hook_files(before="before"), merge_gate="x")
        self.assertEqual(seen["phase"], "gate")
        self.assertEqual(seen["hooks"]["before"], {"rc": 0, "sentinel": True})

    def test_a_failed_hook_means_no_merge(self):
        FakeVM.hook_output = "cut off\n"
        e, res = self.fails(VU.Blocked, hook=self.hook_files(before="before"), merge_gate="exit 0")
        self.assertIn("before", res["merge"]["why"])
        self.assertFalse(res["merged"])
        self.assertIsNone(res["merge"]["gate"])          # the gate had no say
        self.assertNotIn("ship", self.calls())

    def test_try(self):
        msg, res = self.run_update(try_=True)
        c = self.calls()
        self.assertNotIn("trim", c)
        self.assertNotIn("dump", c)
        self.assertNotIn("ship", c)
        self.assertEqual(res["mode"], "try")
        self.assertEqual(res["phase"], "done")
        self.assertIn("would merge", msg)
        self.assertTrue(res["merge"]["decided"])
        self.assertFalse(res["merged"])
        self.assertEqual(res["generation_after"], "a" * 64)
        self.assertEqual(res["overlay_mib"], 5)

    def test_try_nothing(self):
        FakeVM.listings = (BEFORE, BEFORE)
        msg, res = self.run_update(try_=True)
        self.assertIn("nothing to merge", msg)
        self.assertFalse(res["merge"]["decided"])
        self.assertNotIn("host-mount", self.calls())     # nothing would change the image
        self.assertIsNone(res["host_mount"])

    def test_the_host_mounts_the_overlays_before_the_ship(self):
        msg, res = self.run_update()
        self.assertEqual(self.mounted, {str(self.d / "g1.qcow2"): str(Path(FakeVM.last.ram_dir) / "o")})
        self.assertTrue(res["host_mount"]["ok"])
        self.assertIn("this host mounts it (1 file system(s))", msg)

    def test_a_host_that_cant_mount_it_fails_the_update_and_nothing_merges(self):
        self.mount_rec.update(ok=False, why="vm-mount --ro exit status 32", mounts=[],
                              tail=["mount: /tmp/m: wrong fs type, bad option, bad superblock on /dev/nbd14p2"])
        e, res = self.fails(VU.Failed)
        self.assertIn("can no longer mount the updated disk", str(e).splitlines()[0])
        self.assertIn("nothing is merged", str(e).splitlines()[0])
        self.assertNotIn("ship", self.calls())
        self.assertFalse(res["merged"])
        self.assertEqual(res["rc"], 1)
        self.assertEqual(res["phase"], "host-mount")
        self.assertEqual(res["generation_after"], "a" * 64)
        self.assertFalse(res["host_mount"]["ok"])
        self.assertIn("mount: /tmp/m: wrong fs type, bad option, bad superblock on /dev/nbd14p2", res["tail"])
        self.assertTrue(FakeVM.last.discarded)
        self.assertFalse(FakeVM.last.kept)

    def test_a_mount_left_behind_fails_the_update(self):
        self.mount_rec["left"] = "vm-umount /tmp/m failed (could not export ZFS pool vm-mount-1)"
        e, res = self.fails(VU.Failed)
        self.assertIn("not unmounted it", str(e))
        self.assertNotIn("ship", self.calls())

    def test_try_that_cant_mount_fails_and_says_so(self):
        self.mount_rec.update(ok=False, why="vm-mount --ro exit status 1", tail=["vm-mount: no partition holds /etc/fstab"])
        e, res = self.fails(VU.Failed, try_=True)
        self.assertIn("a real update wouldn't merge it", str(e))
        self.assertEqual(res["phase"], "host-mount")

    def test_a_guest_passed_by_still_merges(self):
        self.mount_rec.update(ok=None, why="Linux can't write UFS", by="FreeBSD", mounts=[])
        msg, res = self.run_update()
        self.assertIn("ship", self.calls())
        self.assertIn("no host mount (FreeBSD)", msg)

    def test_try_failure_keeps_its_folder(self):
        FakeVM.fail_in = 1
        e, res = self.fails(VU.Failed, try_=True, keep_failed=True)
        self.assertTrue(FakeVM.last.kept)
        self.assertTrue(res["kept_failed"])
        self.assertTrue(res["overlay_dir"])
        self.assertEqual(res["rc"], 1)
        self.assertEqual(res["phase"], "update")
        self.assertIn("E: Failed to fetch x", res["tail"])
        self.assertLessEqual(len(res["tail"]), 8)

    def test_a_stalled_first_boot_boots_once_more(self):
        """TestBootStall's stall on the first boot: that VM goes, its console kept as
        serial.stalled.log, and a second boot goes on with the update; only the first boot's
        wait looks for a stall."""
        FakeVM.stalls = 1
        msg, res = self.run_update(try_=True)
        first, second = FakeVM.made
        self.assertTrue(first.discarded)
        self.assertFalse(first.kept)
        self.assertEqual(first.calls, ["up"])
        self.assertEqual(first.stall_s, [VU.BOOT_STALL_S])
        self.assertEqual(second.stall_s, [None, None])             # its boot and the update's reboot
        self.assertEqual([c for c in second.calls if c in ("up", "reboot-up")], ["up", "reboot-up"])
        self.assertIn("would merge", msg)
        self.assertEqual(res["phase"], "done")
        self.assertEqual(res["rc"], 0)
        self.assertEqual(res["overlay_dir"], second.ram_dir)
        self.assertEqual(res["boot_stalled"], "the guest stalled while booting: no console output and no disk write for 300 s"
                                              f"; see {self.out / 'serial.stalled.log'}")
        self.assertEqual((self.out / "serial.stalled.log").read_bytes(), b"boot 1\n")
        self.assertEqual((self.out / "serial.log").read_bytes(), b"boot 2\n")
        self.assertIn("booting it once more", (self.out / "update.log").read_text())

    def test_a_boot_that_stalls_again_fails(self):
        FakeVM.stalls = 2
        e, res = self.fails(VU.Failed, try_=True, keep_failed=True)
        self.assertEqual(len(FakeVM.made), 2)
        self.assertEqual(str(e), f"no SSH as root within {VU.SSH_UP_TIMEOUT} s; see {self.out / 'serial.log'}")
        self.assertEqual(res["phase"], "boot")
        self.assertEqual(res["rc"], 1)
        self.assertTrue(res["boot_stalled"])
        self.assertFalse(FakeVM.made[0].kept)                      # the stalled one's writes: gone
        self.assertTrue(FakeVM.made[1].kept)

    def test_a_boot_that_comes_up_says_no_stall(self):
        msg, res = self.run_update(try_=True)
        self.assertEqual(len(FakeVM.made), 1)
        self.assertIsNone(res["boot_stalled"])
        self.assertFalse((self.out / "serial.stalled.log").exists())

    def test_try_failure_without_keep(self):
        FakeVM.fail_in = 1
        e, res = self.fails(VU.Failed, try_=True)
        self.assertFalse(FakeVM.last.kept)
        self.assertFalse(res["kept_failed"])

    def test_a_failure_saves_the_journal_while_the_guest_is_up(self):
        FakeVM.fail_in = 1
        self.fails(VU.Failed, try_=True)
        c = self.calls()
        self.assertEqual(c[-1], "journal-save")
        self.assertNotIn("poweroff", c)

    def test_a_stop_reads_no_journal(self):
        class Stopped(FakeVM):
            def ssh(self, script, timeout, log=True):
                if "t2-section: prologue" in script:
                    VU.stopping.set()
                    return subprocess.CompletedProcess([], 255, "", "")
                return FakeVM.ssh(self, script, timeout, log)
        self.addCleanup(VU.stopping.clear)
        with mock.patch.object(VU, "VM", Stopped):
            self.fails(VU.Failed, try_=True)
        self.assertNotIn("journal-save", self.calls())

    def test_a_probe_saves_the_journal_too(self):
        self.run_update(probe=True)
        self.assertEqual([x for x in self.calls() if x.startswith("journal-") or x == "poweroff"],
                         ["journal-start", "journal-save", "poweroff"])

    def test_nothing_to_update_saves_the_journal_too(self):
        FakeVM.fail_in = 3
        self.run_update()
        self.assertEqual([x for x in self.calls() if x.startswith("journal-") or x == "poweroff"],
                         ["journal-start", "journal-save", "poweroff"])

    def test_a_stop_during_the_update_is_a_stop(self):
        class Stopped(FakeVM):
            def ssh(self, script, timeout, log=True):
                if "t2-section: prologue" in script:       # the stop kills the VM, and so this ssh
                    VU.stopping.set()
                    return subprocess.CompletedProcess([], 255, "apt says something\n", "")
                return FakeVM.ssh(self, script, timeout, log)
        self.addCleanup(VU.stopping.clear)
        with mock.patch.object(VU, "VM", Stopped):
            e, res = self.fails(VU.Failed, try_=True, keep_failed=True)
        self.assertEqual(res["tail"], ["stopped"])
        self.assertEqual(res["phase"], "update")
        self.assertFalse(FakeVM.last.kept)
        self.assertFalse(res["kept_failed"])

    def test_a_255_with_no_stop_is_the_updates_failure(self):
        FakeVM.fail_in = 255
        e, res = self.fails(VU.Failed, try_=True)
        self.assertIn("E: Failed to fetch x", res["tail"])

    def test_a_mistyped_guest_makes_no_folder(self):
        with self.assertRaisesRegex(VU.Failed, "no such guest"):
            VU.update("typo", self.args(out=None, try_=True), [None])
        self.assertFalse((VU.VMS / "typo").exists())

    def test_nothing_updates_it(self):
        FakeVM.fail_in = 3
        msg, res = self.run_update()
        self.assertIn("nothing updates", msg)
        self.assertEqual(res["rc"], 0)

    def test_probe_does_no_update(self):
        msg, res = self.run_update(probe=True, hook=self.hook_files(before="before"))
        c = self.calls()
        self.assertNotIn("in-guest", c)
        self.assertNotIn("reboot-up", c)
        self.assertNotIn("dump", c)
        self.assertIn("poweroff", c)
        self.assertEqual(res["mode"], "probe")
        self.assertEqual(res["phase"], "done")
        self.assertFalse((self.d / VU.FP_FILE).exists())

    def test_a_guest_refused_by_name(self):
        """NOT_UPDATED (Tiny Hat, tinyhat.md decision 6): an update or --try is refused with the
        pointer before any boot; --probe updates nothing, so it goes on."""
        self.assertIn("tinyhat64", VU.NOT_UPDATED)
        self.assertIn("tinyhat-update --check", VU.NOT_UPDATED["tinyhat64"])
        with mock.patch.dict(VU.NOT_UPDATED, {"g1": "a rebuild, see tinyhat-update"}):
            for kw in ({}, {"try_": True}):
                FakeVM.last = None
                e, res = self.fails(VU.Failed, **kw)
                self.assertIn("not updated by vm-update: a rebuild, see tinyhat-update", str(e))
                self.assertIsNone(FakeVM.last)          # refused before any boot
            msg, res = self.run_update(probe=True)
            self.assertEqual(res["phase"], "done")
            self.assertNotIn("in-guest", self.calls())

    def test_probe_writes_the_fingerprint(self):
        msg, res = self.run_update(probe=True, write_fingerprint=True)
        self.assertEqual([x for x in self.calls() if x in ("pkgset", "dump")], ["pkgset", "dump"])
        side = json.loads((self.d / VU.FP_FILE).read_text())
        self.assertEqual(side["source"], "probe")
        self.assertEqual(side["generation"], "a" * 64)
        self.assertTrue((self.root / "guest-dumps" / "g1" / ("a" * 64 + ".json")).exists())

    def test_probe_needs_an_image_state(self):
        (self.d / "image-state").unlink()
        e, res = self.fails(VU.Failed, probe=True, write_fingerprint=True)
        self.assertIn("no generation", str(e))

    def test_no_fingerprint_is_no_failure(self):
        def nope(dump, listing):
            raise FP.NoFingerprint("the listing is unknown")
        m = types.SimpleNamespace(NoFingerprint=FP.NoFingerprint, sidecar=FP.sidecar, build=nope)
        with mock.patch.object(VU, "fingerprint_mod", lambda: m):
            msg, res = self.run_update()
        self.assertTrue(res["merged"])
        self.assertIsNone(res["fingerprint"])
        self.assertIn("unknown", res["fingerprint_why"])
        self.assertIsNone(self.shipped[0])

    def test_push_comes_before_the_hooks(self):
        f = self.tmp / "bin"
        f.write_text("x")
        self.run_update(try_=True, push=[f"{f}=/tmp/x"], hook=self.hook_files(before="before"))
        c = self.calls()
        self.assertLess(c.index("put /tmp/x"), c.index("hook"))

    def test_the_listings_and_steps_are_kept(self):
        FakeVM.in_guest = "in-guest: step: one\nin-guest: updated\n"
        self.run_update(try_=True)
        self.assertEqual((self.out / "pkgset-before.txt").read_text(), BEFORE)
        self.assertEqual((self.out / "pkgset-after.txt").read_text(), AFTER)
        self.assertEqual((self.out / "steps.txt").read_text(), "one\n")

    def test_out_gets_the_log_and_the_shared_log_a_pointer(self):
        self.run_update(try_=True)
        self.assertIn("vm-update --try", (self.out / "update.log").read_text())
        shared = (self.d / "update.log").read_text().splitlines()
        self.assertEqual(len(shared), 1)
        self.assertIn(str(self.out), shared[0])

    def test_without_out_result_is_in_the_guest(self):
        VU.update("g1", self.args(out=None, try_=True), [None])
        self.assertTrue((self.d / ".vm-update-last" / "result.json").exists())

    def test_several_guests_out_per_guest(self):
        self.guest_dir("g2", "g2.qcow2")
        self.assertEqual(VU.out_dir("g2", self.args(guests=["g1", "g2"])), self.out / "g2")
        self.assertEqual(VU.out_dir("g1", self.args()), self.out)

    def test_a_lock_failure_still_writes_a_result(self):
        with mock.patch.object(VU, "Guest", side_effect=VU.Failed("another vm-update is working on it")):
            e, res = self.fails(VU.Failed, try_=True)
        self.assertEqual(res["phase"], "start")
        self.assertEqual(res["rc"], 1)
        self.assertIn("another vm-update", res["tail"][0])

    def test_guest_vars_reaches_the_vm(self):
        """--guest-vars (guix15-lvm and guix15-zfs's repair, 2026-12-04): the VM boots on the
        guest's own variable store; without it, on vm-run's fresh one."""
        VU.update("g1", self.args(try_=True, guest_vars=True), ["fleet.local"])
        self.assertTrue(FakeVM.last.guest_vars)

    def test_no_guest_vars_is_a_fresh_store(self):
        VU.update("g1", self.args(try_=True), ["fleet.local"])
        self.assertFalse(FakeVM.last.guest_vars)

    def test_an_overrun_is_recorded(self):
        class Over(FakeVM):
            def wait_ssh(self, rebooting=False, stall_s=None):
                self.overrun = "over its reservation"
                raise VU.Failed("the VM stopped while booting")
        with mock.patch.object(VU, "VM", Over):
            e, res = self.fails(VU.Failed, try_=True)
        self.assertTrue(res["overrun"])
        self.assertEqual(res["overrun_why"], "over its reservation")
        self.assertEqual(res["phase"], "boot")


class TestMerges(World):
    def setUp(self):
        super().setUp()
        self.d = self.guest_dir()
        self.g = FakeGuest(d=self.d)
        self.overlay = self.d / "o"
        self.overlay.write_text("overlay")
        self.states = {None: {"generation": "a" * 64, "updates": 1, "sha256": {"g1.qcow2": "s"}},
                       "other": {"generation": "a" * 64, "updates": 1, "sha256": {"g1.qcow2": "t"}}}
        self.g.path = lambda img: "/orig"
        self.order = []
        self.pending = {}
        p = [mock.patch.object(VU, "on_host", self.on_host),
             mock.patch.object(VU, "sha256_on", lambda h, p: "sum"),
             mock.patch.object(VU, "check_hosts", lambda g, h, start, exclude=None, ref=None: self.states),
             mock.patch.object(VU, "run", lambda cmd, **kw: subprocess.CompletedProcess(cmd, 0, "", "")),
             mock.patch.object(VU, "read_json", lambda h, n, name: self.pending.get((h, name))),
             mock.patch.object(VU, "write_json", self.write_json),
             mock.patch.object(VU, "merge_on", self.merge_on)]
        for x in p:
            x.start()
            self.addCleanup(x.stop)
        self.fail_on = "no host"
        self.exc = VU.Failed("boom")
        self.moves = []

    def on_host(self, host, script, *args, input=None):
        if script.startswith("[[ ! -e $1 ]] || mv"):
            self.moves.append((host, args))
        return ""

    def write_json(self, h, n, name, data):
        if data is None:
            self.pending.pop((h, name), None)
        else:
            self.pending[(h, name)] = copy.deepcopy(data)

    def merge_on(self, g, host, pending):
        self.order.append(host)
        if host == self.fail_on:
            raise self.exc
        self.pending.pop((host, VU.PENDING_FILE), None)

    def ship(self, hosts=(None, "other"), rec=None):
        return VU.ship_and_commit(self.g, list(hosts), {"/orig": str(self.overlay)}, self.states, rec, None, None)

    def ship_elsewhere(self):
        self.states = {"other": {"generation": "a" * 64, "updates": 1, "sha256": {"g1.qcow2": "t"}}}
        return VU.ship_and_commit(self.g, ["other"], {"/orig": str(self.overlay)}, self.states, None, None, None, ref="other")

    def test_ship_merges_on_the_fleet_alone_and_keeps_no_copy_here(self):
        # vm-update --ship (img-speed F1): seen on 2026-11-27, each shipped overlay stayed in this host's RAM disk
        gen = self.ship_elsewhere()
        self.assertEqual(self.order, ["other"])
        self.assertEqual(gen, hashlib.sha256(("a" * 64 + json.dumps({"g1.qcow2": "sum"}, sort_keys=True)).encode()).hexdigest())
        self.assertEqual([p.name for p in self.d.iterdir() if p.name.startswith(".vm-update.")], [], "the shipped copy here is gone")

    def test_ship_whose_merge_fails_keeps_no_copy_here_either(self):
        self.fail_on = "other"
        with self.assertRaisesRegex(VU.Failed, "--finish g1 on other"):
            self.ship_elsewhere()
        self.assertEqual([p.name for p in self.d.iterdir() if p.name.startswith(".vm-update.")], [])
        self.assertIn(("other", VU.PENDING_FILE), self.pending, "the merge left undone is the fleet's")

    def test_one_at_a_time_this_host_last(self):
        self.assertEqual(VU.merge_order([None, "a", "b"]), ["a", "b", None])
        gen = self.ship()
        self.assertEqual(self.order, ["other", None])
        self.assertRegex(gen, r"^[0-9a-f]{64}$")

    def test_a_failure_stops_before_this_host(self):
        self.fail_on = "other"
        with self.assertRaisesRegex(VU.Failed, "--finish g1"):
            self.ship()
        self.assertEqual(self.order, ["other"])
        self.assertIn(("other", VU.PENDING_FILE), self.pending)
        self.assertIn((None, VU.PENDING_FILE), self.pending)

    def test_overlay_lost_stays_itself(self):
        self.fail_on = "other"
        self.exc = VU.OverlayLost("OVERLAY-LOST on other")
        with self.assertRaises(VU.OverlayLost):
            self.ship()

    def test_the_fingerprint_rides_in_pending(self):
        rec = build("debian12")
        self.fail_on = "other"
        with mock.patch.object(VU, "fingerprint_mod", lambda: FP), self.assertRaises(VU.Failed):
            self.ship(rec=rec)
        side = self.pending[("other", VU.PENDING_FILE)]["fingerprint"]
        self.assertEqual(side["source"], "update")
        self.assertEqual(side["generation"], self.pending[("other", VU.PENDING_FILE)]["state"]["generation"])

    def test_a_failed_merge_moves_ram_overlays_to_disk(self):
        ram = f"{VU.RAM_BASE}/vm-update.x.g1/.vm-update.g1.qcow2"
        pend = {"overlays": {"g1.qcow2": ram}, "before": {}, "state": {}}
        VU.overlays_to_disk(self.g, "other", pend)
        self.assertEqual(self.moves[0][1], (ram, f"{VU.REMOTE_VMS}/g1/.vm-update.g1.qcow2"))
        self.assertEqual(pend["overlays"]["g1.qcow2"], f"{VU.REMOTE_VMS}/g1/.vm-update.g1.qcow2")
        self.assertIn(("other", VU.PENDING_FILE), self.pending)

    def test_a_disk_overlay_stays_put(self):
        pend = {"overlays": {"g1.qcow2": "backotter-work/vms/g1/.vm-update.g1.qcow2"}, "before": {}, "state": {}}
        VU.overlays_to_disk(self.g, "other", pend)
        self.assertEqual(self.moves, [])

    def test_a_failure_right_after_the_move_leaves_no_overlay(self):
        def bad(h, p):
            raise VU.Failed("no sum")
        with mock.patch.object(VU, "sha256_on", bad), self.assertRaisesRegex(VU.Failed, "no sum"):
            self.ship()
        self.assertEqual(sorted(p.name for p in self.d.glob(".vm-update.*.qcow2")), [])
        self.assertEqual(self.order, [])

    def test_a_bad_sidecar_read_leaves_no_overlay(self):
        def bad(h, n, name):
            raise VU.Failed("not JSON")
        with mock.patch.object(VU, "fingerprint_mod", lambda: FP), mock.patch.object(VU, "read_json", bad):
            with self.assertRaisesRegex(VU.Failed, "not JSON"):
                self.ship(rec=build("debian12"))
        self.assertEqual(sorted(p.name for p in self.d.glob(".vm-update.*.qcow2")), [])

    def test_no_room_elsewhere_means_no_merge(self):
        with mock.patch.dict(os.environ, {"VM_UPDATE_RAM": "2"}):
            with mock.patch.object(VU, "RoomElsewhere") as R:
                R.return_value.wait.side_effect = VU.Failed("no room for the overlay")
                (VU.ram_dir_of("g1")).mkdir()
                with self.assertRaisesRegex(VU.Failed, "no room"):
                    self.ship()
                self.assertEqual(self.order, [])
                R.return_value.release.assert_called()
        self.assertNotIn((None, VU.PENDING_FILE), self.pending)


class TestMergeOn(World):
    def test_overlay_lost_keeps_the_marks_and_says_what_to_do(self):
        g = FakeGuest(d=self.guest_dir())
        removed = []

        def counted(host, tag, what, script, *args):
            e = VU.Failed("OVERLAY-LOST")
            e.status = 4
            raise e
        pend = {"overlays": {"g1.qcow2": "/mnt/bko-ram/x"}, "before": {"g1.qcow2": "s"}, "state": {"generation": "g", "updates": 1}}
        with mock.patch.object(VU, "on_host_counted", counted), mock.patch.object(VU, "on_host", lambda *a, **k: removed.append(a)):
            with self.assertRaises(VU.OverlayLost) as c:
                VU.merge_on(g, None, pend)
        self.assertEqual(c.exception.rc, 4)
        self.assertEqual(removed, [])
        for needle in ("OVERLAY-LOST", "g1.qcow2", "image-state", "merging", ".vm-update.pending", "update g1 again"):
            self.assertIn(needle, str(c.exception))

    def marks(self, d):
        (d / "g1.qcow2").write_text("x") if not (d / "g1.qcow2").exists() else None
        for name in (".vm-update.g1.qcow2.merging", ".vm-update.g1.qcow2.merging.committed"):
            (d / name).write_text("")

    def test_a_cut_short_runs_marks_go_at_the_resume(self):
        d = self.guest_dir()
        g = FakeGuest(d=d)
        self.marks(d)
        pend = {"overlays": {"g1.qcow2": "/x"}, "before": {"g1.qcow2": "s"}, "state": {"generation": "g2", "updates": 2},
                "overlay_sums": {"g1.qcow2": "o"}, "wear_tag": "t", "done": {"g1.qcow2": "new"}}
        VU.write_json(None, "g1", VU.PENDING_FILE, pend)
        with mock.patch.object(VU, "stat_of", lambda h, gg: {}), \
                mock.patch.object(VU, "on_host_counted", side_effect=AssertionError("committed again")):
            VU.merge_on(g, None, pend)
        self.assertEqual([p.name for p in d.glob(".vm-update.*merging*")], [])
        self.assertFalse((d / VU.PENDING_FILE).exists())

    def test_marks_that_wont_go_leave_the_pending_for_finish(self):
        d = self.guest_dir()
        g = FakeGuest(d=d)
        pend = {"overlays": {"g1.qcow2": "/x"}, "before": {"g1.qcow2": "s"}, "state": {"generation": "g2", "updates": 2},
                "overlay_sums": {"g1.qcow2": "o"}, "wear_tag": "t"}
        VU.write_json(None, "g1", VU.PENDING_FILE, pend)
        real = VU.on_host

        def flaky(host, script, *a, **k):
            if script == VU.MARKS_RM_SCRIPT:
                raise VU.Failed("ssh dropped")
            return real(host, script, *a, **k)
        with mock.patch.object(VU, "on_host_counted", lambda *a: "new\n"), mock.patch.object(VU, "on_host", flaky):
            with self.assertRaisesRegex(VU.Failed, "ssh dropped"):
                VU.merge_on(g, None, pend)
        self.assertEqual(json.loads((d / VU.PENDING_FILE).read_text())["done"], {"g1.qcow2": "new"})

    def check(self, d, g):
        (d / VU.STATE_FILE).write_text(json.dumps({"generation": "a", "updates": 1, "sha256": {"g1.qcow2": "s"}}))
        with mock.patch.object(VU, "busy", lambda *a: []), mock.patch.object(VU, "sha256_on", lambda h, p: "s"), \
                mock.patch.object(VU, "machine_id", lambda h, n: "m"):
            return VU.check_hosts(g, [None], start=False)

    def test_marks_with_no_pending_are_refused(self):
        d = self.guest_dir()
        g = FakeGuest(d=d)
        self.assertEqual(self.check(d, g)[None]["generation"], "a")
        self.marks(d)
        with self.assertRaisesRegex(VU.Failed, r"merging.*no merge pending"):
            self.check(d, g)

    def test_the_other_hosts_commit_is_counted(self):
        seen = []
        with mock.patch.object(VU, "on_host", lambda host, script, *a, **k: seen.append((host, script, a)) or ""):
            VU.on_host_counted("other", "guest:r:g", "merge", "echo hi", "x")
        self.assertIn("systemd-run", seen[0][1])
        self.assertIn("iolog.sh", seen[0][1])
        self.assertEqual(seen[0][2][:2], ("guest:r:g", "merge"))

    def test_this_hosts_commit_runs_plain(self):
        seen = []
        with mock.patch.object(VU, "on_host", lambda host, script, *a, **k: seen.append((host, script)) or ""):
            VU.on_host_counted(None, "t", "w", "echo hi")
        self.assertEqual(seen, [(None, "echo hi")])

    def test_stat_and_sidecars_are_written(self):
        d = self.guest_dir()
        g = FakeGuest(d=d)
        pend = {"overlays": {"g1.qcow2": "/x"}, "before": {"g1.qcow2": "s"}, "state": {"generation": "g2", "updates": 2},
                "overlay_sums": {"g1.qcow2": "o"}, "wear_tag": "t", "fingerprint": {"generation": "g2"}, "done": {"g1.qcow2": "new"}}
        with mock.patch.object(VU, "stat_of", lambda h, gg: {"g1.qcow2": {"size": 1, "mtime_ns": 2, "inode": 3}}):
            VU.write_json(None, "g1", VU.PENDING_FILE, pend)
            VU.merge_on(g, None, pend)
        self.assertEqual(json.loads((d / VU.FP_FILE).read_text()), {"generation": "g2"})
        self.assertEqual(json.loads((d / VU.STAT_FILE).read_text()), {"generation": "g2", "disks": {"g1.qcow2": {"size": 1, "mtime_ns": 2, "inode": 3}}})
        self.assertEqual(json.loads((d / VU.STATE_FILE).read_text())["sha256"], {"g1.qcow2": "new"})
        self.assertFalse((d / VU.PENDING_FILE).exists())


# --- stopping, and the other host's reservation ---------------------------------------------------

STOP_DRIVER = """
import importlib.machinery, importlib.util, sys, time
loader = importlib.machinery.SourceFileLoader("vmu", sys.argv[1])
spec = importlib.util.spec_from_loader(loader.name, loader)
VU = importlib.util.module_from_spec(spec)
loader.exec_module(VU)
def update(name, args, hosts):
    print("started", flush=True)
    if not VU.stopping.wait(20):
        raise VU.Failed("never told to stop")
    time.sleep(1.5)                            # as a VM's stop takes a moment: room for later signals
    raise VU.Failed("stopped")
VU.update = update
sys.argv = ["vm-update", "--try", "--hosts", "", "g"]
sys.exit(VU.main())
"""


class TestStopSignals(unittest.TestCase):
    def go(self, *signals, gap=0.1, seen=None):
        """SIGNALS to the driver, GAP apart; with SEEN, each but the last only once stderr has a
        line starting SEEN (the handler ran: two signals before it runs are one to Python)."""
        p = subprocess.Popen([sys.executable, "-c", STOP_DRIVER, str(TESTVM / "vm-update")], stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True, env=dict(os.environ, BKO_WORK=tempfile.gettempdir()))
        self.addCleanup(p.kill)
        self.assertEqual(p.stdout.readline().strip(), "started")
        for i, s in enumerate(signals):
            p.send_signal(s)
            if seen and i < len(signals) - 1:
                deadline = time.monotonic() + 20
                while True:
                    left = deadline - time.monotonic()
                    self.assertGreater(left, 0, f"no {seen!r} on stderr")
                    if select.select([p.stderr], [], [], left)[0] and p.stderr.readline().startswith(seen):
                        break
            time.sleep(gap)
        out, err = p.communicate(timeout=30)
        p.stdout.close()
        p.stderr.close()
        return p.returncode, out, err

    def test_one_term_stops(self):
        rc, out, err = self.go(signal.SIGTERM)
        self.assertEqual(rc, 1, err)
        self.assertIn("FAILED g: stopped", out)

    def test_a_burst_of_terms_is_one_stop(self):
        for gap in (0.00002, 0.0001, 0.001):
            rc, out, err = self.go(*[signal.SIGTERM] * 5, gap=gap)
            self.assertEqual(rc, 1, err)
            self.assertIn("FAILED g: stopped", out)
            self.assertNotIn("stopped at once", err)

    def test_a_hangup_stops_with_its_output_gone(self):
        rc, out, err = self.go(signal.SIGHUP)
        self.assertEqual(rc, 1, err)

    def test_a_second_ctrl_c_stops_at_once(self):
        # The second once vm-update says "Ctrl-C again", as a human's: on a loaded host the two
        # could otherwise both land before Python runs the handler, and count as one.
        rc, out, err = self.go(signal.SIGINT, signal.SIGINT, seen="vm-update: stopping:")
        self.assertEqual(rc, 130, err)
        self.assertIn("stopped at once", err)


@unittest.skipUnless(shutil.which("setsid") and shutil.which("flock"), "needs util-linux")
class TestRoomScript(TempDir):
    def fake(self, body):
        d = self.tmp / "backotter-work"
        d.mkdir(exist_ok=True)
        f = d / "cmp-run.sh"
        f.write_text("#!/bin/bash\n" + body)
        f.chmod(0o755)

    def start(self):
        self.lock = self.tmp / "lock"
        p = subprocess.Popen(["bash", "-c", VU.ROOM_SCRIPT, "bash", "1", str(self.lock)], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=dict(os.environ, HOME=str(self.tmp)))
        self.addCleanup(p.kill)
        return p

    def pid_of(self, name="pid"):
        f = self.tmp / name
        for _ in range(100):
            if f.exists() and f.read_text().strip():
                return int(f.read_text())
            time.sleep(0.05)
        self.fail("no pid")

    def gone(self, pid):
        for _ in range(100):
            if not VU.pid_alive(pid):
                return True
            time.sleep(0.05)
        return False

    def test_a_waiter_goes_when_stdin_ends(self):
        self.fake(f"echo $$ >{self.tmp}/pid; while :; do sleep 30; done")
        p = self.start()
        pid = self.pid_of()
        p.stdin.close()
        self.assertEqual(p.wait(10), 0)
        self.assertTrue(self.gone(pid))
        self.assertEqual(p.stdout.read(), b"")             # nothing left holding ssh's channel open
        p.stdout.close()
        p.stderr.close()

    def test_a_refused_reservation_ends_with_its_reason(self):
        self.fake("echo 'can never fit' >&2; exit 3")
        p = self.start()
        self.assertEqual(p.wait(10), 3)
        self.assertIn(b"can never fit", p.stderr.read())
        p.stdin.close()
        p.stdout.close()
        p.stderr.close()

    def test_held_says_so_and_goes_when_stdin_ends(self):
        self.fake(f'echo $$ >{self.tmp}/pid; shift 3; exec "$@"')
        p = self.start()
        self.assertEqual(p.stdout.readline(), b"reserved\n")
        pid = self.pid_of()
        self.assertTrue(VU.pid_alive(pid))
        p.stdin.close()
        self.assertEqual(p.wait(10), 0)
        self.assertTrue(self.gone(pid))
        p.stdout.close()
        p.stderr.close()

    def test_the_held_command_is_one_line(self):
        held = re.search(r"sh -c '(.*?)' sh", VU.ROOM_SCRIPT, re.S)[1]
        self.assertNotIn("\n", held)


# --- img-speed F1: --ship, an update on a host that caches the guest --------------------------------

class FakeGuestLock:
    made: list = []

    def __init__(self, host, guest):
        self.host, self.guest, self.gone, self.released = host, guest, False, False
        FakeGuestLock.made.append(self)

    def lost(self):
        return self.gone

    def release(self):
        self.released = True


class TestShip(TestFlow):
    """--ship's flow: the guest's lock on the fleet host before the boot, the cached copy held to
    the fleet's image-state byte for byte, the fleet lock (by hand) only for the merge, and step 5
    shipping to the fleet alone, with the fleet's state as the base."""

    def setUp(self):
        super().setUp()
        FakeGuestLock.made = []
        FakeVM.last = None
        self.order = []
        self.fleet_state = dict(self.state)
        self.sums = {"g1.qcow2": "b" * 64}
        p = [mock.patch.object(VU, "RemoteGuestLock", self.lock),
             mock.patch.object(VU, "check_hosts", self.check),
             mock.patch.object(VU, "sha256_on", lambda h, path: self.sums[os.path.basename(path)]),
             mock.patch.object(VU, "take_fleet_lock", self.fleet)]
        for x in p:
            x.start()
            self.addCleanup(x.stop)

    def lock(self, host, guest):
        self.order.append(("guest-lock", host, FakeVM.last is None))
        return FakeGuestLock(host, guest)

    def check(self, g, hosts, start, exclude=None, ref=None):
        self.order.append(("check", tuple(hosts), ref, start))
        return {ref: self.fleet_state}

    def fleet(self, shared_run, wait=0):
        self.order.append(("fleet-lock", shared_run, wait, list(FakeVM.last.calls)))
        return mock.Mock(spec=[])

    def ship(self, g, hosts, overlays, states, rec, dump, listing, ref=None):
        self.order.append(("ship", tuple(hosts), ref))
        return super().ship(g, hosts, overlays, states, rec, dump, listing, ref)

    def run_ship(self, **kw):
        msg = VU.update("g1", self.args(ship=True, **kw), ["fleet.local"])
        return msg, json.loads((self.out / "result.json").read_text())

    def test_the_lock_then_the_check_then_the_boot(self):
        msg, res = self.run_ship()
        self.assertEqual(self.order[0], ("guest-lock", "fleet.local", True), "the guest's lock comes before any boot")
        self.assertEqual(self.order[1], ("check", ("fleet.local",), "fleet.local", False))
        self.assertEqual(self.ship_to, (["fleet.local"], "fleet.local"), "step 5 ships to the fleet alone")
        self.assertIn("shipped to fleet.local", msg)
        self.assertEqual(res["shipped_to"], "fleet.local")
        self.assertTrue(res["merged"])
        self.assertTrue(FakeGuestLock.made[0].released, "the guest's lock goes with the guest's run")

    def test_by_hand_the_fleet_lock_only_for_the_merge(self):
        self.run_ship()
        took = [o for o in self.order if o[0] == "fleet-lock"]
        self.assertEqual(len(took), 1)
        _, shared, wait, calls = took[0]
        self.assertIsNone(shared, "by hand: exclusive")
        self.assertEqual(wait, VU.SHIP_FLEET_WAIT)
        self.assertIn("host-mount", calls, "taken after the update and the host's mount check")
        self.assertNotIn("ship", calls)
        self.assertLess(self.order.index(took[0]), [o[0] for o in self.order].index("ship"))

    def test_a_rounds_job_takes_no_fleet_lock_of_its_own_here(self):
        with mock.patch.dict(os.environ, {"VM_UPDATE_ROUND": "t2v-x"}):
            self.run_ship()
        self.assertFalse([o for o in self.order if o[0] == "fleet-lock"], "main() took it shared, as on the fleet")

    def test_another_generation_here_is_refused_before_the_boot(self):
        self.fleet_state = dict(self.state, generation="f" * 64)
        e, res = self.fails(VU.Failed, ship=True)
        self.assertIn("only a copy of the fleet's generation", str(e))
        self.assertIsNone(FakeVM.last, "nothing booted")

    def test_other_bytes_here_are_refused_before_the_boot(self):
        self.sums = {"g1.qcow2": "9" * 64}
        e, res = self.fails(VU.Failed, ship=True)
        self.assertIn("aren't fleet.local's", str(e))
        self.assertIsNone(FakeVM.last)

    def test_no_image_state_on_the_fleet_is_refused(self):
        self.fleet_state = None
        e, res = self.fails(VU.Failed, ship=True)
        self.assertIn("its first update runs on fleet.local", str(e))

    def test_a_lost_guest_lock_merges_nothing(self):
        real = self.lock

        def lock(host, guest):
            gl = real(host, guest)
            gl.gone = True
            return gl
        with mock.patch.object(VU, "RemoteGuestLock", lock):
            e, res = self.fails(VU.Failed, ship=True)
        self.assertIn("was lost", str(e))
        self.assertNotIn("ship", [o[0] for o in self.order])
        self.assertFalse(res.get("merged"))

    def fails(self, exc, **kw):
        with self.assertRaises(exc) as c:
            VU.update("g1", self.args(**kw), ["fleet.local"])
        return c.exception, json.loads((self.out / "result.json").read_text())

    def test_nothing_changed_writes_the_fleets_sidecar_and_dump(self):
        FakeVM.listings = (BEFORE, BEFORE)
        wrote, kept = [], []
        with mock.patch.object(VU, "write_json", lambda h, n, name, data: wrote.append((h, name))), \
                mock.patch.object(VU, "read_json", lambda h, n, name: dict(self.state) if name == VU.STATE_FILE else None), \
                mock.patch.object(VU, "keep_dump", lambda g, h, gen, d, l: kept.append(h)):
            msg, res = self.run_ship()
        self.assertIn("nothing changed", msg)
        self.assertEqual(wrote, [("fleet.local", VU.FP_FILE)], "never this host's copy, a cache's")
        self.assertEqual(kept, ["fleet.local"])

    def test_nothing_changed_with_the_fleets_sidecar_current_names_its_fingerprint(self):
        # Seen 2026-11-27 (t2v-20261127T0946-bf41): freebsd15-geli-bios, shipped from cinqcent with
        # nothing to change, reported "no fingerprint" where Chopin's own run says "unchanged"
        FakeVM.listings = (BEFORE, BEFORE)
        side = {"generation": self.state["generation"], "holt": {"digest": "d" * 64}}
        wrote = []
        with mock.patch.object(VU, "write_json", lambda h, n, name, data: wrote.append((h, name))), \
                mock.patch.object(VU, "read_json", lambda h, n, name: dict(self.state) if name == VU.STATE_FILE
                                  else dict(side) if name == VU.FP_FILE and h == "fleet.local" else None):
            msg, res = self.run_ship()
        self.assertIn("nothing changed", msg)
        self.assertEqual(res["fingerprint"], "d" * 64)
        self.assertEqual(wrote, [], "the fleet's sidecar is current: nothing rewritten")

    def test_no_architecture_on_the_fleet_is_refused(self):
        with mock.patch.object(VU, "arch_hosts", lambda name, hosts: []), self.assertRaisesRegex(VU.Failed, "nowhere to merge"):
            VU.update("g1", self.args(ship=True), ["fleet.local"])


for _n in [n for n in dir(TestFlow) if n.startswith("test") and n not in TestShip.__dict__]:
    setattr(TestShip, _n, None)                # (TestFlow's own tests run there, not again here)


class TestShipArguments(TestArguments):
    def test_ship_is_a_real_update(self):
        for mode in ("--try", "--probe", "--status", "--finish", "--reproject"):
            self.assertIn("--ship is a real update", self.refused("--ship", mode, "g"), mode)

    def test_ship_takes_no_hosts(self):
        self.assertIn("takes no --hosts", self.refused("--ship", "--hosts", "a", "g"))

    def test_ship_refuses_on_the_fleet_host(self):
        with mock.patch.object(VU, "on_first_host", lambda: True):
            rc, text = self.main("--ship", "g")
        self.assertEqual(rc, 2)
        self.assertIn("not a fleet host", text)

    def test_help_names_ship(self):
        rc, text = self.main("--help")
        self.assertIn("--ship", text)
        self.assertIn("[--try | --probe | --ship]", VU.USAGE)


class TestShipScripts(World):
    """The shell parts run for real: the guest's lock as the fleet host holds it, the dump kept
    there, and the fleet lock's wait."""

    def holder(self, d):
        return subprocess.Popen(["bash", "-c", VU.GUEST_LOCK_SCRIPT, "bash", str(d)], stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)

    def test_one_update_of_a_guest_at_a_time_across_hosts(self):
        d = self.guest_dir()
        a = self.holder(d)
        self.assertEqual(a.stdout.readline().strip(), "held")
        b = self.holder(d)
        self.assertEqual(b.stdout.readline().strip(), "busy")
        self.assertEqual(b.wait(10), 75)
        # ... and a vm-update on the fleet host itself (Guest's lock) is refused while a --ship holds it
        with self.assertRaisesRegex(VU.Failed, ".vm-update.lock is held"):
            VU.Guest("g1")
        a.stdin.close()
        self.assertEqual(a.wait(10), 0)
        g = VU.Guest("g1")                     # let go with the ssh: free again
        c = self.holder(d)
        self.assertEqual(c.stdout.readline().strip(), "busy", "and the other way round")
        c.wait(10)
        g.lock.close()

    def test_a_guest_the_fleet_host_lacks(self):
        p = self.holder(self.vms / "nope")
        self.assertIn("no ", p.stdout.readline())
        self.assertEqual(p.wait(10), 66)

    def test_the_dump_is_kept_on_the_fleet_host(self):
        g = FakeGuest(d=self.guest_dir())
        d = dump_of("debian12")
        raw = json.dumps(d).encode()
        # (run here: the fleet host's half of the ssh)
        with mock.patch.object(VU, "on_host", lambda host, script, *a, input=None: REAL_ON_HOST(None, script, *a, input=input)):
            VU.keep_dump(g, "fleet.local", "gen1", raw, "base pm dpkg\npkg a 1\n")
        dd = self.root / "guest-dumps" / "g1"
        self.assertEqual(json.loads((dd / "gen1.json").read_bytes()), d)
        self.assertEqual((dd / "gen1.pkgset").read_text(), "base pm dpkg\npkg a 1\n")
        for f in ("gen1.json", "gen1.pkgset"):
            self.assertEqual(stat.S_IMODE((dd / f).stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(dd.stat().st_mode), 0o700)

    def test_the_fleet_lock_is_waited_for_when_asked(self):
        lock, rnd = self.vms / VU.FLEET_LOCK, self.vms / VU.FLEET_ROUND
        held = subprocess.Popen(["flock", "-x", str(lock), "sleep", "30"]) if shutil.which("flock") else None
        if held is None:
            self.skipTest("no flock(1) here")
        try:
            time.sleep(0.3)
            t0 = time.monotonic()
            r = subprocess.run(["bash", "-c", VU.FLEET_SCRIPT, "bash", str(lock), str(rnd), "-x", "1"], stdin=subprocess.DEVNULL,
                               capture_output=True, text=True, timeout=20)
            self.assertEqual(r.returncode, 75)
            self.assertGreaterEqual(time.monotonic() - t0, 0.9, "it waited")
            r = subprocess.run(["bash", "-c", VU.FLEET_SCRIPT, "bash", str(lock), str(rnd), "-x", "0"], stdin=subprocess.DEVNULL,
                               capture_output=True, text=True, timeout=20)
            self.assertEqual(r.returncode, 75)
        finally:
            held.kill()
            held.wait()


REAL_ON_HOST = VU.on_host


class TestCheckHostsRef(World):
    """check_hosts holds every host to REF's image-state: --ship's fleet host, not this one."""

    def test_the_reference_is_ref(self):
        g = FakeGuest(d=self.guest_dir())
        g.images = ["g1.qcow2"]
        st = {"generation": "a" * 64, "updates": 2, "sha256": {"g1.qcow2": "s"}}
        other = dict(st, generation="b" * 64, updates=1)
        states = {"fleet": st, "two": other}
        with mock.patch.object(VU, "on_host", lambda host, script, *a, input=None: "yes" if "-d $1" in script else ""), \
                mock.patch.object(VU, "busy", lambda *a, **k: []), \
                mock.patch.object(VU, "sha256_on", lambda h, p: "s"), \
                mock.patch.object(VU, "machine_id", lambda h, n: h), \
                mock.patch.object(VU, "read_json", lambda h, n, name: states[h] if name == VU.STATE_FILE else None):
            self.assertEqual(VU.check_hosts(g, ["fleet"], start=False, ref="fleet"), {"fleet": st})
            with self.assertRaisesRegex(VU.Failed, r"two is at update 1 .*fleet at 2"):
                VU.check_hosts(g, ["fleet", "two"], start=False, ref="fleet")


if __name__ == "__main__":
    unittest.main()
