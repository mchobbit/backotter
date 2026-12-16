"""holttest1d/boot-on-load-nvram.sh: the store it makes from a run's
logs/rescuer-nvram.txt (efibootmgr 18's -v, with dp: and data: lines),
load's entries to the byte (ubuntu24-uefi's own, from holt/tests/corpus),
what it leaves out, the boot it starts and what it reports, and what it
refuses.  vm-run, virt-fw-vars and qemu-img are faked: no VM."""

import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "holttest1d" / "boot-on-load-nvram.sh"
CORPUS = TESTVM.parent / "holt" / "tests" / "corpus" / "ubuntu24-uefi" / "src.json"
BASH = shutil.which("bash")

FAKES = {
    "bin/virt-fw-vars": '[ "$3" = --set-json ] && echo "$2" >"$STATE/template" && cp "$4" "$6"',
    "bin/qemu-img": 'exit "${QI_RC:-0}"',
    # The boot: its arguments, then CONSOLE on its serial log, then up until stopped.
    "vm-run": r"""echo "$SSH_PORT $*" >"$STATE/vm-run.args"
while [ $# -gt 0 ]; do [ "$1" = --serial-log ] && log=$2; shift; done
printf '%b' "$CONSOLE" >"$log"
[ -z "${QUIT:-}" ] || { echo "qemu: $QUIT" >&2; exit 1; }
trap 'echo stopped >"$STATE/vm-run.stopped"; exit 0' TERM
while :; do sleep 0.2; done""",
}


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def nodes(dp):
    """dp's bytes as efibootmgr 18 prints them: hex, a / between nodes."""
    out, i = [], 0
    while i < len(dp):
        n = struct.unpack_from("<H", dp, i + 2)[0]
        out.append(" ".join(f"{b:02x}" for b in dp[i:i + n]))
        i += n
    return " / ".join(out)


def parts(hexopt):
    """An EFI_LOAD_OPTION's attributes, description, device path and data."""
    b = bytes.fromhex(hexopt)
    attr, plen = struct.unpack_from("<IH", b)
    end = 6
    while b[end:end + 2] != b"\0\0":
        end += 2
    title = b[6:end].decode("utf-16-le")
    dp = b[end + 2:end + 2 + plen]
    return attr, title, dp, b[end + 2 + plen:]


class Fake(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="bol-")
        self.addCleanup(t.cleanup)
        self.d = Path(os.path.realpath(t.name))
        self.script = self.d / "testvm" / "holttest1d" / SCRIPT.name
        self.script.parent.mkdir(parents=True)
        shutil.copy(SCRIPT, self.script)
        for name, body in FAKES.items():
            p = self.d / "testvm" / name
            write(p, f"#!{BASH}\n{body}\n")
            p.chmod(0o755)
        for f in ("OVMF_VARS_4M.fd", "OVMF_VARS_4M.ms.fd"):
            write(self.d / "ovmf" / f, "template")
        write(self.d / "vms" / "ubuntu24-ffb-lost" / "vm-run-options", "--uefi --no-secure-boot --guest-vars uefi-vars.fd\n")
        self.run_dir = self.d / "runs" / "r1" / "ubuntu24-ffb-lost"
        write(self.run_dir / "dst-0.qcow2", "disk")
        self.state = self.d / "state"
        self.state.mkdir()
        self.out = self.d / "out"
        # The source's own Ubuntu entry, as shim's fallback wrote it; Debian's as make-foreign-fallback.sh's.
        self.ubuntu = next(e for e in json.loads(CORPUS.read_text())["boot"]["efi"]["entries"] if e["file"])["load_option_hex"]
        attr, _, dp, data = parts(self.ubuntu)
        self.assertEqual((attr, data), (1, b""))
        ddp = dp.replace("ubuntu".encode("utf-16-le"), "debian".encode("utf-16-le"))
        self.nvram = "\n".join([
            "BootCurrent: 0001",
            "Timeout: 0 seconds",
            "BootOrder: 0003,0004,0001,0000,0002",
            "Boot0000* UiApp\tFvVol(7cb8bdc9-f8eb-4f34-aaea-3ee4af6516a1)/FvFile(462caa21-7614-4503-836e-8ab6f4662331)",
            "      dp: 04 07 14 00 c9 bd b8 7c eb f8 34 4f aa ea 3e e4 af 65 16 a1 / 04 06 14 00 21 aa 2c 46 14 76 03 45 83 6e 8a b6 f4 66 23 31 / 7f ff 04 00",
            "Boot0001* Ubuntu\tHD(1,GPT,0a0a0a0a-0000-4000-8000-000000000001,0x800,0x100000)/File(\\EFI\\ubuntu\\shimx64.efi)",
            "      dp: " + nodes(dp.replace(dp[24:40], bytes(range(16)))),
            "Boot0002* UEFI Misc Device\tPciRoot(0x0)/Pci(0x3,0x0){auto_created_boot_option}",
            "      dp: 02 01 0c 00 d0 41 03 0a 00 00 00 00 / 01 01 06 00 00 03 / 7f ff 04 00",
            "    data: 4e ac 08 81 11 9f 59 4d 85 0e e2 1a 52 2c 59 b2",
            "Boot0003* debian\tHD(1,GPT,...)/File(\\EFI\\debian\\shimx64.efi)",
            "      dp: " + nodes(ddp),
            "Boot0004  Ubuntu\tHD(1,GPT,...)/File(\\EFI\\ubuntu\\shimx64.efi)0000424f",
            "      dp: " + nodes(dp),
            "    data: 00 00 42 4f",
            "Boot0005* stray\tHD(1,GPT,...)/File(\\EFI\\x.efi)",
            "      dp: " + nodes(dp),
            "",
        ])
        self.dp, self.ddp = dp, ddp

    def run_it(self, *args, nvram=None, console="", **env):
        f = self.run_dir / "logs" / "rescuer-nvram.txt"
        if nvram is False:
            f.unlink(missing_ok=True)
        else:
            write(f, self.nvram if nvram is None else nvram)
        e = dict(os.environ, PATH=f"{self.d}/testvm/bin:{os.environ['PATH']}", STATE=str(self.state), VMS=str(self.d / "vms"),
                 OVMF=str(self.d / "ovmf"), CONSOLE=console, **env)
        return subprocess.run([BASH, str(self.script), *map(str, args)], env=e, capture_output=True, text=True, check=False, timeout=60)

    def boot(self, console, *extra, **env):
        return self.run_it(*extra, "--wait", 5, self.run_dir, self.out, console=console, **env)


@unittest.skipUnless(sys.platform.startswith("linux"), "the tool is for the farm's hosts")
class Store(Fake):
    def test_loads_entries_to_the_byte_in_the_rescuers_order(self):
        r = self.boot("BdsDxe: loading Boot0003 \"debian\" from HD(1,GPT)\\r\\nBdsDxe: starting Boot0003\\r\\ngrub> ")
        self.assertEqual(r.returncode, 1, r.stderr)
        got = {v["name"]: v["data"] for v in json.loads((self.out / "vars.json").read_text())["variables"]}
        # On a disk and in BootOrder only: not UiApp's nor the PCI device's, nor Boot0005 (in no BootOrder).
        self.assertEqual(set(got), {"Boot0003", "Boot0004", "Boot0001", "BootOrder"})
        self.assertEqual(got["BootOrder"], "030004000100")
        debian = bytes.fromhex(self.ubuntu).replace("Ubuntu".encode("utf-16-le"), "debian".encode("utf-16-le"))
        self.assertEqual(got["Boot0003"], debian.replace("ubuntu".encode("utf-16-le"), "debian".encode("utf-16-le")).hex())
        # Inactive (no *), its optional data kept; else the source's entry to the byte.
        attr, title, dp, data = parts(got["Boot0004"])
        self.assertEqual((attr, title, dp, data), (0, "Ubuntu", self.dp, b"\0\0BO"))
        self.assertEqual(parts(got["Boot0001"])[1:], ("Ubuntu", self.dp.replace(self.dp[24:40], bytes(range(16))), b""))
        store = (self.out / "store.txt").read_text()
        self.assertTrue(store.startswith("BootOrder: 0003,0004,0001   (the rescuer's: 0003,0004,0001,0000,0002)\n"), store)
        for word in ("Boot0000 'UiApp': not on a disk", "Boot0002 'UEFI Misc Device': not on a disk", "Boot0005 'stray': not in BootOrder"):
            self.assertIn(word, store)
        # The boot: the guest's firmware options and the store, never the guest's own; --snapshot.
        args = (self.state / "vm-run.args").read_text().split()
        self.assertEqual(args[0], "2699")
        self.assertEqual(args[1:9], ["--uefi", "--no-secure-boot", "--uefi-vars", str(self.out / "vars.fd"), "--snapshot",
                                     "--serial-log", str(self.out / "serial.log"), str(self.run_dir / "dst-0.qcow2")])
        self.assertNotIn("--guest-vars", args)
        self.assertTrue((self.state / "vm-run.stopped").exists())
        report = (self.out / "report.txt").read_text()
        self.assertIn("  BdsDxe: starting Boot0003\n", report)
        self.assertTrue(report.endswith("RESULT: grub> (stopped at GRUB's prompt)\n"), report)

    def test_login(self):
        write(self.run_dir / "dst-1.qcow2", "disk 2")
        r = self.boot("BdsDxe: starting Boot0001\\r\\n\\r\\nubuntu login: ", "--port", 2698)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("RESULT: login: (the restored system started)", r.stdout)
        args = (self.state / "vm-run.args").read_text().split()
        self.assertEqual(args[0], "2698")
        self.assertEqual(args[-2:], ["--disk", str(self.run_dir / "dst-1.qcow2")])

    def test_neither(self):
        r = self.boot("BdsDxe: starting Boot0001\\r\\n")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("RESULT: neither login: nor grub> in 5s", r.stdout)
        r = self.run_it("--wait", 5, self.run_dir, self.d / "out2", QUIT="Could not set up host forwarding rule")
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("RESULT: neither: vm-run ended first: qemu: Could not set up host forwarding rule", r.stdout)

    def test_secure_boot_takes_the_ms_template(self):
        write(self.d / "ovmf" / "OVMF_VARS_4M.ms.fd", "ms")
        write(self.d / "vms" / "ubuntu24-ffb-lost" / "vm-run-options", "--uefi --memory 4096\n")
        self.assertEqual(self.boot("login: ").returncode, 0)
        self.assertEqual((self.state / "template").read_text().strip(), str(self.d / "ovmf" / "OVMF_VARS_4M.ms.fd"))
        self.assertNotIn("--no-secure-boot", (self.state / "vm-run.args").read_text())


class Refusals(Fake):
    def refused(self, r, word, mine=False):
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn(word, r.stderr)
        self.assertFalse((self.state / "vm-run.args").exists())
        # OUT_DIR is left out, or as it was (mine: the test's own).
        self.assertEqual(self.out.exists(), mine)

    def test_refusals(self):
        # A refusal after OUT_DIR is made removes it with GNU rm's --one-file-system.
        if not shtools.gnu_bin(self.d / "testvm" / "bin", "rm"):
            self.skipTest("the script's refusals remove what they made with GNU rm (--one-file-system): "
                          "needs it (on a Mac, Homebrew's coreutils)")
        self.refused(self.run_it(self.run_dir), "usage:")
        self.refused(self.run_it("--port", "22", self.run_dir, self.out), "--port 22")
        self.refused(self.run_it(self.run_dir, self.out, nvram=False), "HT_NVRAM=1")
        self.refused(self.run_it(self.run_dir, self.out, nvram="BootOrder: 0001\nBoot0001* x\tHD(...)\n"), "no dp: lines")
        self.refused(self.run_it(self.run_dir, self.out, nvram="BootOrder: 0000\n" + self.nvram.split("BootOrder: 0003,0004,0001,0000,0002\n")[1]),
                     "no store made")
        self.refused(self.run_it(self.run_dir, self.out, QI_RC="1"), "in use")
        self.refused(self.run_it("--guest", "none", self.run_dir, self.out), "no ")
        write(self.d / "vms" / "ubuntu24-ffb-lost" / "vm-run-options", "--memory 4096\n")
        self.refused(self.run_it(self.run_dir, self.out), "doesn't boot with UEFI")
        write(self.d / "vms" / "ubuntu24-ffb-lost" / "vm-run-options", "--uefi\n")
        (self.run_dir / "dst-0.qcow2").unlink()
        self.refused(self.run_it(self.run_dir, self.out), "HT_CLEAN=0 keeps it")
        write(self.run_dir / "dst-0.qcow2", "disk")
        self.out.mkdir()
        self.refused(self.run_it(self.run_dir, self.out), "already exists", mine=True)


if __name__ == "__main__":
    unittest.main()
