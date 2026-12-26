"""Secure Boot's efivarfs variable read whole, as uutils' od can: the rescue
stick's (Ubuntu 26.10's uutils coreutils 0.12) fails "cannot skip past end of
combined input" on an efivarfs file read with -j or -N, where GNU od reads it.
The bootstraps' refusals have their own tests (shtools.SecureBootRead, in each
script's test file); here the guests' records, which only report the state and
keep their format: ht1.sh's GNOMEOS_SB, gnomeos/probe.sh's efivar and
ubuntu-core/probe.sh's secure_boot; and no SecureBoot, SetupMode or other
efivarfs read in testvm/ or stick/ skips, nor names a wrong GUID
(nvboot-efivars.sh's reads have their own test, test_nvboot_efivars.py).  No
VM, no root."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
REPO = TESTVM.parent
sys.path.insert(0, str(TESTS))
import shtools  # noqa: E402

EFIVARS = "/sys/firmware/efi/efivars"
SETUP = "SetupMode-" + shtools.SB_GUID
BASH = shutil.which("bash")


class Vars(unittest.TestCase):
    """A temporary efivars directory, VARS (name: bytes, None for absent),
    and a bin directory with uutils' od first, or not."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="sb-reads-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.vars = self.t / "efivars"
        self.vars.mkdir()
        (self.t / "bin").mkdir()
        self.bin = shtools.uutils_od(self.t / "bin")

    def put(self, **vs):
        for p in self.vars.iterdir():
            p.unlink()
        for name, data in vs.items():
            if data is not None:
                (self.vars / name).write_bytes(data)

    def run_sh(self, text, shell="sh", uutils=True):
        text = text.replace(EFIVARS, str(self.vars))
        env_path = f"{self.bin}:/usr/bin:/bin" if uutils else "/usr/bin:/bin"
        r = subprocess.run([shell, "-c", f"PATH='{env_path}'\n{text}"], capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout


class Ht1GnomeosSb(Vars):
    """ht1.sh's GNOMEOS_SB, run in the GNOME OS guest over ssh: "SecureBoot V"
    and "SetupMode V", V the fifth byte, empty for a variable that isn't there
    (gnomeos_sb_words: absent); the source's and restored boots' records are
    compared as they are, so the format stays."""
    HT1 = (TESTVM / "holttest1d" / "ht1.sh").read_text()

    def record(self, uutils=True):
        m = re.search(r"^GNOMEOS_SB='([^'\n]*)'$", self.HT1, re.M)
        self.assertIsNotNone(m)
        return self.run_sh(m.group(1), uutils=uutils)

    def words(self, record):
        fn = shtools.bash_function(self.HT1, "gnomeos_sb_words")
        f = self.t / "sb.txt"
        f.write_text(record)
        return self.run_sh(f"{fn}gnomeos_sb_words '{f}'", shell=BASH)

    def test_record(self):
        for uutils in (True, False):
            with self.subTest(uutils=uutils):
                self.put(**{shtools.SB_NAME: shtools.SB_ON, SETUP: shtools.SB_OFF})
                self.assertEqual(self.record(uutils), "SecureBoot 1\nSetupMode 0\n")
                self.put(**{shtools.SB_NAME: shtools.SB_OFF, SETUP: shtools.SB_ON})
                self.assertEqual(self.record(uutils), "SecureBoot 0\nSetupMode 1\n")
                self.put()
                self.assertEqual(self.record(uutils), "SecureBoot \nSetupMode \n")

    def test_words(self):
        self.put(**{shtools.SB_NAME: shtools.SB_ON, SETUP: shtools.SB_OFF})
        self.assertEqual(self.words(self.record()), "SecureBoot 1 SetupMode 0\n")
        self.put()
        self.assertEqual(self.words(self.record()),
                         "SecureBoot absent SetupMode absent: Secure Boot off (no SecureBoot variable)\n")

    def test_no_skip(self):
        line = re.search(r"^GNOMEOS_SB=.*$", self.HT1, re.M).group(0)
        self.assertNotRegex(line, r"\bod\b[^;]* -[jN]")


@unittest.skipUnless(BASH, "needs bash")
class GnomeosProbe(Vars):
    """gnomeos/probe.sh's efivar (GN1's facts, in the GNOME OS guest): the
    data bytes after the four of attributes, as hex; make-gnomeos.sh wants
    secure_boot=01.  Nothing for a variable that isn't there."""
    PROBE = (TESTVM / "gnomeos" / "probe.sh").read_text()

    def efivar(self, name, uutils=True):
        fn = shtools.bash_function(self.PROBE, "efivar")
        return self.run_sh(f"set -u\n{fn}efivar {name} || true", shell=BASH, uutils=uutils)

    def test_values(self):
        for uutils in (True, False):
            with self.subTest(uutils=uutils):
                self.put(**{shtools.SB_NAME: shtools.SB_ON, SETUP: shtools.SB_OFF})
                self.assertEqual(self.efivar(shtools.SB_NAME, uutils), "01")
                self.assertEqual(self.efivar(SETUP, uutils), "00")
                self.put(**{shtools.SB_NAME: b"\x07\x00\x00\x00\x01\x02"})
                self.assertEqual(self.efivar(shtools.SB_NAME, uutils), "0102")
                self.put(**{shtools.SB_NAME: b"\x07\x00\x00\x00"})
                self.assertEqual(self.efivar(shtools.SB_NAME, uutils), "")
                self.put()
                self.assertEqual(self.efivar(shtools.SB_NAME, uutils), "")

    def test_wanted(self):
        self.assertIn(f"sb=$(efivar {shtools.SB_NAME})", self.PROBE)
        self.assertIn("[[ $(val installed secure_boot) == 01 ]]", (TESTVM / "make-gnomeos.sh").read_text())
        self.assertNotRegex(shtools.bash_function(self.PROBE, "efivar"), r"\bod\b[^\n]* -[jN]")


class UbuntuCoreProbe(Vars):
    """ubuntu-core/probe.sh's secure_boot (in the Ubuntu Core guest):
    SecureBoot's value, "none" for no variable; make-ubuntu-core.sh wants 1."""
    PROBE = (TESTVM / "ubuntu-core" / "probe.sh").read_text()

    def value(self, uutils=True):
        line = re.search(r"^sb=\$\(od .*\)$", self.PROBE, re.M).group(0)
        self.assertNotRegex(line, r"\bod\b[^|]* -[jN]")
        return self.run_sh(f'{line}\necho "${{sb:-none}}"', uutils=uutils)

    def test_values(self):
        for uutils in (True, False):
            with self.subTest(uutils=uutils):
                self.put(**{shtools.SB_NAME: shtools.SB_ON})
                self.assertEqual(self.value(uutils), "1\n")
                self.put(**{shtools.SB_NAME: shtools.SB_OFF})
                self.assertEqual(self.value(uutils), "0\n")
                self.put()
                self.assertEqual(self.value(uutils), "none\n")
        self.assertIn("[[ $(val installed secure_boot) == 1 ]]", (TESTVM / "make-ubuntu-core.sh").read_text())


class NoSkip(unittest.TestCase):
    """No line in testvm/ or stick/ that reads SecureBoot or SetupMode, or
    another efivarfs variable (a line naming efivars, the EFI global variable
    GUID, BootCurrent, BootNext or BootOrder), does so with od's -j or -N, and
    no file names the wrong GUID (mageia-, gentoo- and pclinuxos-bootstrap.sh's,
    which hid the variable).  The tests themselves aside."""
    READ = re.compile(r"\bod\b[^|;\n]*\s-(?:[jN]|-skip-bytes|-read-bytes)")
    SB = re.compile(r"(?i)secure_?boot|setupmode|\bsb_var\b|efivars|boot(?:current|next|order)|" + shtools.SB_GUID)

    @staticmethod
    def files(top):
        """TOP's regular files of up to 4 MiB, links not followed, the tests aside."""
        for d, dirs, names in os.walk(top):
            dirs[:] = [n for n in dirs if n != ".git" and Path(d, n) != TESTS]
            for n in names:
                p = Path(d, n)
                if not p.is_symlink() and p.is_file() and p.stat().st_size <= 4 << 20:
                    yield p

    def test_tree(self):
        bad, skips = [], []
        for top in (REPO / "testvm", REPO / "stick"):
            for p in self.files(top):
                try:
                    text = p.read_text()
                except (UnicodeDecodeError, OSError):
                    continue
                if shtools.SB_BAD_GUID in text:
                    bad.append(str(p.relative_to(REPO)))
                for i, line in enumerate(text.splitlines(), 1):
                    if self.SB.search(line) and self.READ.search(line):
                        skips.append(f"{p.relative_to(REPO)}:{i}")
        self.assertEqual(bad, [])
        self.assertEqual(skips, [])

    def test_patterns(self):
        # The forms this replaced are caught.
        for line in ('if [[ -f $SB_VAR && $(od -An -t u1 -j 4 -N 1 "$SB_VAR" | tr -d \' \') == 1 ]]; then',
                     '[[ -r $LK_SECUREBOOT ]] && [[ $(od -An -tu1 -j4 -N1 "$LK_SECUREBOOT" 2>/dev/null)',
                     'for v in SecureBoot SetupMode; do echo "$v $(od -An -tu1 -j4 -N1 /x/$v-G)"; done',
                     # nvboot-efivars.sh's and guix-bootstrap-qemu.sh's BootCurrent reads.
                     'c=$(od -An -tx1 -v -j4 -N2 "$v/BootCurrent-$g" | awk \'{ printf "%s%s", toupper($2), toupper($1) }\')',
                     f"cur=$(on root 'od -An -tx1 -j4 /sys/firmware/efi/efivars/BootCurrent-{shtools.SB_GUID} | tr -d \" \\n\"' || true)"):
            self.assertTrue(self.SB.search(line) and self.READ.search(line), line)
        self.assertFalse(self.READ.search('out=$(od -An -t u1 -v "$1" 2>&1)'))


if __name__ == "__main__":
    unittest.main()
