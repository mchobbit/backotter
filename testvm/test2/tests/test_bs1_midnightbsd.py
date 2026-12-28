"""BackShot1's MidnightBSD install and its branches (docs/design/midnightbsd.md,
G7): what midnightbsd-bootstrap.sh refuses, the helpers it shares with
freebsd-bootstrap.sh, the partition table MidnightBSD's own installer makes,
the sets by their MANIFEST, the driver's `stage --rescue`, and bs1-adopt's,
bs1-common's and bs1-tools' MidnightBSD branches.  Fakes only, no root."""

import hashlib
import importlib.machinery
import importlib.util
import io
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

from test_bs1_ghostbsd import SHARED, exe, heredoc, sh_function

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
RW = TESTS.parent.parent / "realworld"
BS1 = RW / "backshot1"
MB = RW / "midnightbsd-bootstrap.sh"
TEXT = MB.read_text()
BASH = shutil.which("bash")


def sh(script, *args, path=None):
    return subprocess.run(["sh", "-euc", script, "sh", *map(str, args)], capture_output=True, text=True, timeout=20,
                          env={"PATH": f"{path}:{os.environ['PATH']}" if path else os.environ["PATH"], "LC_ALL": "C"})


class Bootstrap(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-mbb-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    def test_refusals(self):
        r = subprocess.run(["sh", str(MB), "S", "zfs"], capture_output=True, text=True, timeout=10)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: midnightbsd-bootstrap.sh SERIAL LAYOUT MEDIA_DIR KEYS_DIR HOSTNAME", r.stderr)
        r = subprocess.run(["sh", str(MB), "S", "zfs", "/m", "/k", "x13"], capture_output=True, text=True, timeout=10)
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, r"this is \w+, not FreeBSD")

    def test_shared_word_for_word(self):
        f = (RW / "freebsd-bootstrap.sh").read_text()
        for n in SHARED:
            self.assertEqual(sh_function(TEXT, n), sh_function(f, n), n)

    def test_guard_before_the_wipe(self):
        fore = TEXT[TEXT.index("# The checks, in the foreground"):]
        self.assertLess(fore.index('bs1-lane" guard --lane'), fore.index("daemon -o"))
        self.assertLess(fore.index('[ "$SERIAL" = "$INTERNAL_SERIAL" ]'), fore.index("daemon -o"))
        self.assertNotIn("gpart destroy", fore)

    def test_sets_verified_before_the_wipe(self):
        self.assertLess(TEXT.index('sets_ok "$MEDIA" || exit 1'), TEXT.index("gpart destroy -F"))

    def test_the_new_system_is_unmounted_before_the_tools(self):
        """down() never removes files: only empty directories."""
        self.assertNotIn("rm -", sh_function(TEXT, "down"))

    def test_installed_name(self):
        f = sh_function(TEXT, "installed_name")
        r = sh(f + "installed_name nda0; installed_name nda12; installed_name ada0; installed_name nvd0")
        self.assertEqual(r.stdout.split(), ["nvd0", "nvd12", "ada0", "nvd0"])

    def test_rounded(self):
        """humanize_number(…, 7, …, HN_NOSPACE | HN_DECIMAL) and back."""
        f = sh_function(TEXT, "rounded")
        m, g = 1 << 20, 1 << 30
        for n, want in ((4 * g, 4096 * m), (511 * g, 511 * g), (511 * g + g // 2, 512 * g), (511 * g + g // 2 - 1, 511 * g),
                        (1638 * m + 400 * 1024, 1638 * m), (9999 * m, 9999 * m), (10000 * m, 10 * g)):
            r = sh(f + 'rounded "$1"', n)
            self.assertEqual((r.returncode, r.stdout.strip()), (0, str(want)), (n, r.stderr))

    def table(self, first, count, stripe):
        r = sh(sh_function(TEXT, "rounded") + sh_function(TEXT, "up") + sh_function(TEXT, "ufs_table") + 'ufs_table "$@"', first, count, stripe)
        self.assertEqual(r.returncode, 0, r.stderr)
        return [tuple(map(int, ln.split())) for ln in r.stdout.splitlines()]

    def test_ufs_table(self):
        """A 512 GB disk and small ones: in order, apart, on 4 KiB, inside."""
        for sectors in (1000215216, 41943040, 125829120):
            for stripe in (0, 512, 4096, 131072):
                with self.subTest(sectors=sectors, stripe=stripe):
                    first, count = 40, sectors - 80
                    t = self.table(first, count, stripe)
                    self.assertEqual(len(t), 3)
                    end = first
                    for start, size in t:
                        self.assertGreaterEqual(start, end)
                        self.assertEqual(start % 8, 0)
                        self.assertGreater(size, 0)
                        end = start + size
                    self.assertLessEqual(end, first + count)
                    self.assertEqual(t[0][1], 532480)
        # / rounded up to 473 GB (less the ESP) leaves swap under its 4 GiB.
        self.assertEqual(self.table(40, 1000215136, 0), [(40, 532480), (532520, 991420416), (991952936, 8262240)])

    def test_sets(self):
        (self.t / "bin").mkdir()
        exe(self.t / "bin/sha256", '#!/bin/sh\nsha256sum "$2" | cut -d" " -f1\n')
        rows = []
        for n, on in (("base-dbg", "off"), ("kernel-dbg", "on"), ("lib32", "on"), ("kernel", "on"), ("base", "on")):
            (self.t / f"{n}.txz").write_text(n)
            rows.append("\t".join((f"{n}.txz", hashlib.sha256(n.encode()).hexdigest(), "1", n.replace("-", "_"), f'"{n}"', on)))
        (self.t / "MANIFEST").write_text("\n".join(rows) + "\n")
        f = sh_function(TEXT, "sets_on") + sh_function(TEXT, "sets_ok")
        r = sh(f + 'sets_on "$1/MANIFEST"', self.t)
        self.assertEqual(r.stdout.split(), ["base.txz", "kernel.txz", "kernel-dbg.txz", "lib32.txz"])
        self.assertEqual(sh(f + 'sets_ok "$1"', self.t, path=self.t / "bin").returncode, 0)
        (self.t / "lib32.txz").write_text("cut")
        r = sh(f + 'sets_ok "$1"', self.t, path=self.t / "bin")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("lib32.txz's SHA-256 is", r.stdout)

    def test_post_install(self):
        post = heredoc(TEXT, """    cat >"$N/tmp/bko-post.sh" <<'EOF'""")
        self.assertEqual(subprocess.run(["sh", "-n"], input=post, text=True).returncode, 0)
        for want in ("PermitRootLogin prohibit-password", "touch /etc/fbreceipt", "pw usermod root -h -",
                     "sshd_rsa_enable=NO sshd_ecdsa_enable=NO", "trap 'rm -rf \"$k\""):
            self.assertIn(want, post)


class Stage(unittest.TestCase):
    def test_bootstrap_and_media_staged(self):
        t = Path(tempfile.mkdtemp(prefix="bs1-mstg-"))
        self.addCleanup(shutil.rmtree, t, True)
        for d in ("bin", "keys", "state", "tmp", "tools/midnightbsd/media/logs"):
            (t / d).mkdir(parents=True)
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"):
            (t / "keys" / f).write_text("x\n")
        (t / "state/rescue-ip").write_text("192.0.2.9\n")
        for b in ("bko-holt", "rustic-bko"):
            exe(t / "tools" / b, "#!/bin/sh\n")
        for f in ("base.txz", "MANIFEST", "source", "logs/build.log"):
            (t / "tools/midnightbsd/media" / f).write_text("s" * 100)
        conf = t / "c.conf"
        conf.write_text("SOURCE_HOST=x13\nLANE_OS=freebsd\nINTERNAL_SERIAL=S\nBACKUP_LABEL=BS1BSD\nLANE_SERIAL=L\nSTICK_SERIAL=T\n")
        exe(t / "bin/ssh", """#!/bin/sh
for a; do l=$a; done
case $l in
*guard*) cat >/dev/null ;;
*'sh -s -- drive-check') cat >/dev/null; echo "DRIVE-CHECK OK 1" ;;
*tar\\ -xpf*) cat >"$T/stage.tar" ;;
*) ;;
esac
""")
        r = subprocess.run([BASH, str(BS1 / "backshot1"), "stage", "--rescue", str(t / "tools")],
                           capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL,
                           env={"PATH": f"{t}/bin:{os.environ['PATH']}", "T": str(t), "BS1_CONF": str(conf),
                                "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(t / "claims"),
                                "BS1_KEYS": str(t / "keys"), "BS1_STATE": str(t / "state"), "HOME": str(t), "TMPDIR": str(t / "tmp")})
        self.assertEqual(r.returncode, 0, r.stderr)
        with tarfile.open(t / "stage.tar") as tf:
            members = {m.name.lstrip("./"): m for m in tf.getmembers()}
        self.assertEqual(members["midnightbsd/midnightbsd-bootstrap.sh"].mode & 0o777, 0o755)
        self.assertEqual({n for n in members if n.startswith("midnightbsd/media/")},
                         {f"midnightbsd/media/{f}" for f in ("base.txz", "MANIFEST", "source")})


@unittest.skipUnless(BASH, "needs bash")
class Branches(unittest.TestCase):
    """The scripts that run on the installed system."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-mbr-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        exe(self.t / "bin/uname", "#!/bin/sh\necho MidnightBSD\n")

    def bash(self, script):
        return subprocess.run([BASH, "-euo", "pipefail", "-c", script], capture_output=True, text=True, timeout=20,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "LC_ALL": "C"})

    def test_ostype(self):
        line = next(ln for ln in (BS1 / "bs1-common").read_text().splitlines() if "freebsd-midnightbsd" in ln)
        for mine in ("bsd44", "midnightbsd4.1"):
            self.assertEqual(self.bash(f"OSTYPE={mine}\n{line}\necho $OSTYPE").stdout, "freebsd-midnightbsd\n")
        self.assertEqual(self.bash(f"OSTYPE=linux-gnu\n{line}\necho $OSTYPE").stdout, "linux-gnu\n")
        exe(self.t / "bin/uname", "#!/bin/sh\necho NetBSD\n")
        self.assertEqual(self.bash(f"OSTYPE=bsd44\n{line}\necho $OSTYPE").stdout, "bsd44\n")

    def test_mport(self):
        f = sh_function((BS1 / "bs1-adopt").read_text(), "bsd_pkg")
        exe(self.t / "bin/mport", '#!/bin/sh\n[ "$1" = query ] && { echo python312; exit; }\nprintf "x (4%%)\\rx (9%%)\\n"; echo "got $3"; exit 1\n')
        r = self.bash(f"midnight=yes\n{f}\nbsd_pkg python312")
        self.assertEqual((r.returncode, r.stdout), (0, "got python312\n"), r.stderr)
        r = self.bash(f"midnight=yes\n{f}\nbsd_pkg python312 sqlite")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("mport install -y sqlite failed", r.stderr)

    def test_package_list(self):
        f = sh_function((BS1 / "bs1-common-freebsd").read_text(), "package_list")
        exe(self.t / "bin/mport", '#!/bin/sh\necho "bash 5.2.37"\n')
        self.assertEqual(self.bash(f"{f}\npackage_list").stdout, "bash\t5.2.37\n")

    def test_manifest_knows_it(self):
        with mock.patch("sys.platform", "midnightbsd4"):
            ld = importlib.machinery.SourceFileLoader("bs1_manifest_mb", str(BS1 / "bs1-manifest"))
            m = importlib.util.module_from_spec(importlib.util.spec_from_loader(ld.name, ld))
            with mock.patch("sys.dont_write_bytecode", True):
                ld.exec_module(m)
        self.assertTrue(m.FREEBSD)


class ToolRoot(unittest.TestCase):
    """bs1-tools on MidnightBSD: a whole root is kept, none built or run."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-mtr-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        ld = importlib.machinery.SourceFileLoader("bs1_tools_mb", str(BS1 / "bs1-tools"))
        self.m = importlib.util.module_from_spec(importlib.util.spec_from_loader(ld.name, ld))
        with mock.patch("sys.dont_write_bytecode", True):
            ld.exec_module(self.m)

    def ensure(self, why, **kw):
        out = io.StringIO()
        with mock.patch.object(self.m, "check", return_value=why), redirect_stdout(out), \
                mock.patch.object(self.m, "read_manifest", return_value={"mb": 90, "abi": "FreeBSD:15:amd64", "built": "x"}):
            self.m.ensure_foreign(str(self.t / "tools"), kw.get("rebuild", False), False)
        return out.getvalue()

    def test_whole_root_is_current(self):
        out = self.ensure("")
        self.assertIn("is current: 90 MB", out)
        self.assertIn("TOOLS_MB=90\n", out)

    def test_never_built(self):
        with self.assertRaisesRegex(self.m.Trouble, "backshot1 tools --from DIR"):
            self.ensure("is missing")
        with self.assertRaisesRegex(self.m.Trouble, "can't build"):
            self.ensure("", rebuild=True)


class Rehearsal(unittest.TestCase):
    def setUp(self):
        ld = importlib.machinery.SourceFileLoader("bs1_qemu_mb", str(BS1 / "bs1-qemu-bsd.py"))
        self.m = importlib.util.module_from_spec(importlib.util.spec_from_loader(ld.name, ld))
        with mock.patch("sys.dont_write_bytecode", True):
            ld.exec_module(self.m)

    def test_bootstrap_for(self):
        b = self.m.bootstrap_for("midnightbsd-ufs", host="x13")
        self.assertRegex(b["cmd"], r"midnightbsd-bootstrap\.sh \S+ ufs \S+/midnightbsd/media \S+/keys x13$")
        self.assertIn(b["ok"], TEXT)
        self.assertEqual(self.m.os_label("midnightbsd-ufs"), "MidnightBSD")

    def test_facts(self):
        good = "4.1.0\n4.1.0\n/etc/ssh/ssh_host_ed25519_key\nnvd0 da0\n"
        self.assertTrue(self.m.midnight_facts(good)[0])
        for bad in (good.replace("4.1.0", "4.0.5", 1), good.replace("nvd0", "nda0"), good.replace("/etc", "/etc/ssh/ssh_host_rsa_key\n/etc", 1), ""):
            self.assertFalse(self.m.midnight_facts(bad)[0], bad)

    def test_deleted_entries(self):
        self.assertEqual(self.m.deleted_entries("  deleting Boot0004, the last install's MidnightBSD entry on nda0\n"), ["0004"])

    def test_needs_a_tool_root(self):
        r = subprocess.run(["python3", str(BS1 / "bs1-qemu-bsd.py"), "/i", "/m", "/w", "--layouts", "midnightbsd-zfs"],
                           capture_output=True, text=True, timeout=20)
        self.assertNotEqual(r.returncode, 0)
        self.assertRegex(r.stderr, re.escape("--tool-root"))


class X13Rehearsal(unittest.TestCase):
    """bs1-qemu-x13.py, the run's own rehearsal."""

    @classmethod
    def setUpClass(cls):
        loader = importlib.machinery.SourceFileLoader("bs1_qemu_x13", str(BS1 / "bs1-qemu-x13.py"))
        cls.m = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
        keep, sys.dont_write_bytecode = sys.dont_write_bytecode, True
        try:
            loader.exec_module(cls.m)
        finally:
            sys.dont_write_bytecode = keep

    def test_seed_edits_apply(self):
        root = RW.parent.parent
        for name, old, new in self.m.SEED_EDITS:
            self.assertEqual((root / name).read_text().count(old), 1, f"{name}: {old}")
            self.assertNotEqual(old, new)

    def test_tables_and_entries(self):
        text = ("=>       40  500118112  nda0  GPT  (238G)\n"
                "         40     532480     1  efi  (260M)\n"
                "     532520       1024     2  freebsd-boot  (512K)\n"
                "     533544        984        - free -  (492K)\n"
                "     534528    4194304     3  freebsd-swap  (2.0G)\n"
                "    4728832  495388672     4  freebsd-zfs  (236G)\n"
                "  500117504        648        - free -  (324K)\n")
        self.assertEqual(self.m.gpt_table(text), self.m.X13_TABLE)
        nv = {"entries": {"0001": (True, "UEFI QEMU QEMU USB HARDDRIVE BKOBSDLANE01 PciRoot(0x0)"),
                          "0002": (True, "UEFI QEMU QEMU USB HARDDRIVE BKOBSDSTICK1 PciRoot(0x0)"),
                          "0003": (True, "FreeBSD HD(1,GPT)/File(x)")}}
        self.assertEqual(self.m.stick_entry(nv, "BKOBSDSTICK1"), "0002")
        self.assertIsNone(self.m.stick_entry(nv, "OTHER"))


if __name__ == "__main__":
    unittest.main()
