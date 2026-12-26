"""holttest1d/nvboot-efivars.sh: the entry the firmware booted through, read
from efivarfs with od and awk (a guest without efibootmgr), as one line in
efibootmgr -v's shape.  ht1.sh compares the source's and the restored boot's
lines as they are and bs1-qemu.py reads one, so the line stays exactly as it
was; od reads each variable whole, as uutils' od (Ubuntu 26.x's
coreutils-from-uutils 0.12) can, where it fails a -j or -N in efivarfs ("cannot
skip past end of combined input").  Each case runs under every POSIX shell and
awk here, with the real od and with shtools.uutils_od.  No VM, no root."""

import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path.insert(0, str(TESTS))
import shtools  # noqa: E402

SCRIPT = TESTVM / "holttest1d" / "nvboot-efivars.sh"
G = shtools.SB_GUID
ATTR = b"\x07\x00\x00\x00"   # efivarfs's attributes: NV|BS|RT

SHELLS = [s for s in ("sh", "dash", "bash") if shutil.which(s)]
if shutil.which("busybox"):
    SHELLS.append("busybox sh")
AWKS = [a for a in ("mawk", "gawk", "original-awk") if shutil.which(a)]
if shutil.which("busybox"):
    AWKS.append("busybox awk")


def ucs2(s):
    return s.encode("utf-16-le") + b"\x00\x00"


def node(t, s, data):
    return struct.pack("<BBH", t, s, 4 + len(data)) + data


def load_option(desc, path, active=True, optional=b""):
    """An EFI_LOAD_OPTION (Boot####'s value): attributes, the path's length,
    the description, the device path, optional data."""
    return struct.pack("<IH", 1 if active else 0, len(path)) + ucs2(desc) + path + optional


HD = node(4, 1, struct.pack("<IQQ", 1, 2048, 1048576) + bytes(range(16)) + b"\x02\x02")
FILE = node(4, 4, ucs2(r"\EFI\Guix\grubx64.efi"))
PCI = node(1, 1, b"\x00\x02")
END = node(0x7F, 0xFF, b"")
ENTRY = load_option("Guix", HD + FILE + END, optional=b"\x01\x02\x03")
LINE = "Boot0003* Guix\tHD(1)/File(\\EFI\\Guix\\grubx64.efi)\n"


class NvbootEfivars(unittest.TestCase):

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="nvboot-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.vars = self.t / "efivars"
        self.vars.mkdir()
        (self.t / "uutils").mkdir()
        shtools.uutils_od(self.t / "uutils")

    def put(self, **vs):
        for p in self.vars.iterdir():
            p.unlink()
        for name, data in vs.items():
            (self.vars / f"{name}-{G}").write_bytes(data)

    def awk_dir(self, awk):
        d = self.t / ("awk-" + awk.replace(" ", "-"))
        if not d.exists():
            d.mkdir()
            a = d / "awk"
            a.write_text(f'#!/bin/sh\nexec {awk} "$@"\n')
            a.chmod(0o755)
        return d

    def runs(self):
        """(label, shell, PATH) for each shell, awk and od."""
        for sh in SHELLS:
            for awk in AWKS or [None]:
                for uutils in (False, True):
                    path = [str(self.t / "uutils")] if uutils else []
                    if awk:
                        path.append(str(self.awk_dir(awk)))
                    path.append(os.environ.get("PATH", "/usr/bin:/bin"))
                    yield f"{sh}, {awk or 'awk'}, {'uutils' if uutils else 'real'} od", sh, os.pathsep.join(path)

    def check(self, want):
        for label, sh, path in self.runs():
            with self.subTest(run=label):
                env = dict(os.environ, PATH=path, NVBOOT_EFIVARS=str(self.vars))
                r = subprocess.run(sh.split() + [str(SCRIPT)], capture_output=True, text=True, env=env, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(r.stdout, want, r.stderr)
                self.assertEqual(r.stderr, "")

    def test_active_entry(self):
        self.put(BootCurrent=ATTR + b"\x03\x00", Boot0003=ATTR + ENTRY)
        self.check(LINE)

    def test_inactive_entry(self):
        self.put(BootCurrent=ATTR + b"\x03\x00", Boot0003=ATTR + load_option("Guix", HD + FILE + END, active=False))
        self.check("Boot0003 Guix\tHD(1)/File(\\EFI\\Guix\\grubx64.efi)\n")

    def test_high_number_other_node(self):
        # Both bytes of the number matter (little-endian), hex upper case; a node
        # that's neither HD nor File by its type and subtype.
        self.put(BootCurrent=ATTR + b"\xab\x1c", Boot1CAB=ATTR + load_option("UEFI QEMU HARDDISK", PCI + HD + END))
        self.check("Boot1CAB* UEFI QEMU HARDDISK\tNode(1,1)/HD(1)\n")

    def test_no_bootcurrent(self):
        self.put(Boot0003=ATTR + ENTRY)
        self.check("no efibootmgr, no BootCurrent in efivarfs\n")

    def test_no_such_entry(self):
        self.put(BootCurrent=ATTR + b"\x04\x00", Boot0003=ATTR + ENTRY)
        self.check("BootCurrent 0004, no such entry\n")

    def test_malformed_bootcurrent(self):
        for data, n in ((ATTR + b"\x03", 5), (ATTR + b"\x03\x00\x00", 7), (ATTR, 4), (b"", 0),
                        (ATTR + bytes(14), 18)):
            with self.subTest(size=n):
                self.put(BootCurrent=data, Boot0003=ATTR + ENTRY)
                self.check(f"no efibootmgr, BootCurrent in efivarfs is {n} bytes, not 6 (4 of attributes, 2 of value)\n")

    def test_unreadable_bootcurrent(self):
        # od fails (as uutils' od did on -j/-N): its words, on one line, rc 0.
        self.put(BootCurrent=ATTR + b"\x03\x00", Boot0003=ATTR + ENTRY)
        bad = self.t / "bad"
        bad.mkdir()
        od = bad / "od"
        od.write_text("#!/bin/sh\necho 'od: first line' >&2\necho 'od: second' >&2\nexit 1\n")
        od.chmod(0o755)
        for sh in SHELLS:
            with self.subTest(shell=sh):
                env = dict(os.environ, PATH=f"{bad}{os.pathsep}{os.environ.get('PATH', '/usr/bin:/bin')}",
                           NVBOOT_EFIVARS=str(self.vars))
                r = subprocess.run(sh.split() + [str(SCRIPT)], capture_output=True, text=True, env=env, timeout=60)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(r.stdout, "no efibootmgr, BootCurrent in efivarfs unreadable: od: first line od: second\n")

    def test_long_entry(self):
        # A description and path over many of od's 16-byte lines.
        desc = "a" * 40
        f = node(4, 4, ucs2("\\EFI\\" + "b" * 60 + "\\x.efi"))
        self.put(BootCurrent=ATTR + b"\x10\x00", Boot0010=ATTR + load_option(desc, HD + f + END, optional=bytes(50)))
        self.check(f"Boot0010* {desc}\tHD(1)/File(\\EFI\\{'b' * 60}\\x.efi)\n")

    def test_no_skip(self):
        # No od in the script skips or counts.
        for line in SCRIPT.read_text().splitlines():
            if "od " in line and not line.lstrip().startswith("#"):
                self.assertNotRegex(line, r"\bod\b[^|]*\s-(?:[jN]|-skip-bytes|-read-bytes)", line)


if __name__ == "__main__":
    unittest.main()
