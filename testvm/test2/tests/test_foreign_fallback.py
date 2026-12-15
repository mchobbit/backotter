"""make-foreign-fallback.sh (testvm: a private dual-boot-like guest whose
ESP's fallback loader is Debian's, from an Ubuntu guest): what it refuses,
its NVRAM entry to the byte (ubuntu24-uefi's own, as shim's fallback wrote it
and bko-holt dump read it: holt/tests/corpus), and the cases made from a
fake guest, with the disk, the mount and the NVRAM tools faked: the ESP
each leaves, the base untouched, nothing left behind by a failure.  No root,
no disk, no VM."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "make-foreign-fallback.sh"
CORPUS = TESTVM.parent / "holt" / "tests" / "corpus" / "ubuntu24-uefi" / "src.json"
BASH = shutil.which("bash")
ROOT_UUID = "bc000000-0000-4000-8000-000000000004"
STUB = f"search.fs_uuid {ROOT_UUID} root hd0,gpt2 \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"

# The fakes: the "disk" is a directory's tree (TREE), which vm-mount copies to
# the mount point and vm-umount copies back to RESULT.
FAKES = {
    "bin/sudo": '[ "$1" = -n ] && shift; exec "$@"',
    "bin/qemu-img": 'case $1 in convert) [ -z "${FAIL_CONVERT:-}" ] || exit 1; cp "$5" "$6" ;; check) ;; *) exit 9 ;; esac',
    "bin/mountpoint": '[ -e "$2/.mounted" ]',
    "bin/findmnt": "echo /dev/nbd9p1",
    "bin/blkid": "printf 'PART_ENTRY_SCHEME=gpt\\nPART_ENTRY_UUID=bc000000-0000-4000-8000-000000000002\\n"
                 "PART_ENTRY_NUMBER=1\\nPART_ENTRY_OFFSET=2048\\nPART_ENTRY_SIZE=1562624\\n'",
    "bin/virt-fw-vars": r"""case $3 in
--set-json) cp "$4" "$6"; cp "$4" "$STATE/vars.json" ;;
--print) n=0; for d in ${PRINT:-ubuntu}; do
    printf 'Boot%04d            : boot entry: title="x" devpath=Partition(nr=1)/FilePath(\\EFI\\%s\\shimx64.efi)\n' "$n" "$d"; n=$((n + 1)); done
    [ -z "${NEXT:-}" ] || printf 'BootNext            : boot order: %s\n' "$NEXT" ;;
esac""",
    "vm-mount": 'cp -R "$TREE/." "$2/"; touch "$2/.mounted"',
    "vm-umount": 'rm "$1/.mounted"; rm -rf "$STATE/result"; mkdir "$STATE/result"; cp -R "$1/." "$STATE/result/"; rm -rf "$1"; mkdir "$1"',
}


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


class Fake(unittest.TestCase):
    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="ffb-")
        self.addCleanup(t.cleanup)
        self.d = Path(os.path.realpath(t.name))
        self.script = self.d / "testvm" / SCRIPT.name
        self.script.parent.mkdir()
        shutil.copy(SCRIPT, self.script)
        for name, body in FAKES.items():
            p = self.d / "testvm" / name
            write(p, f"#!{BASH}\nset -e\n{body}\n")
            p.chmod(0o755)
        self.base = self.d / "vms" / "ubuntu24-uefi"
        for f, text in (("ubuntu24-uefi.qcow2", "disk"), ("id_ed25519", "key"), ("id_ed25519.pub", "pub"),
                        ("root-password", "pw"), ("vm-run-options", "--uefi\n")):
            write(self.base / f, text)
        self.tree = self.d / "tree"
        write(self.tree / "etc/os-release", "NAME=Ubuntu\nID=ubuntu\nID_LIKE=debian\n")
        write(self.tree / "var/lib/dpkg/status", "Package: grub-common\nVersion: 1\n\nPackage: grub2-common\nVersion: 2.12-1ubuntu7.3\n")
        write(self.tree / "usr/sbin/grub-install", "--no-extra-removable")
        efi = self.tree / "boot/efi/EFI"
        for f, text in (("ubuntu/shimx64.efi", "ushim"), ("ubuntu/grubx64.efi", "ugrub"), ("ubuntu/mmx64.efi", "umm"),
                        ("ubuntu/grub.cfg", STUB), ("ubuntu/BOOTX64.CSV", "ucsv"),
                        ("BOOT/BOOTX64.EFI", "ushim"), ("BOOT/fbx64.efi", "ufb"), ("BOOT/mmx64.efi", "umm")):
            write(efi / f, text)
        self.deb = self.d / "deb"
        for f, text in (("lib/shim/shimx64.efi.signed", "dshim shim.debian,1"), ("lib/shim/mmx64.efi.signed", "dmm"),
                        ("lib/shim/fbx64.efi.signed", "dfb"), ("lib/shim/BOOTX64.CSV", "dcsv"),
                        ("lib/grub/x86_64-efi-signed/grubx64.efi.signed", "dgrub grub.debian,5 /EFI/debian")):
            write(self.deb / "usr" / f, text)
        write(self.d / "vars.fd", "template")
        self.state = self.d / "state"
        self.state.mkdir()
        self.out = self.d / "out" / "g"

    def run_it(self, *args, **env):
        e = dict(os.environ, PATH=f"{self.d}/testvm/bin:{os.environ['PATH']}", TREE=str(self.tree), STATE=str(self.state),
                 OVMF_VARS=str(self.d / "vars.fd"), **env)
        return subprocess.run([BASH, str(self.script), *map(str, args)], env=e, capture_output=True, text=True, check=False)

    def make(self, case, **env):
        return self.run_it("--case", case, "--debian", self.deb, "ubuntu24-ffb", self.base, self.out, **env)

    def esp(self):
        efi = self.state / "result/boot/efi/EFI"
        return {str(p.relative_to(efi)): p.read_text() for p in efi.rglob("*") if p.is_file()}


class Refusals(Fake):
    def refused(self, r, word):
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(word, r.stderr)
        self.assertFalse((self.state / "result").exists())

    def test_arguments(self):
        for args, word in (
            ((), "usage:"),
            (("--case", "nvram", "ubuntu24-ffb", self.base), "usage:"),
            (("--what", "x", "a", "b", "c"), "usage:"),
            (("ubuntu24-ffb", self.base, self.out), "--case is nvram, fallback, other or lost"),
            (("--case", "both", "ubuntu24-ffb", self.base, self.out), "--case is nvram, fallback, other or lost"),
            (("--case", "nvram", "debian13-ffb", self.base, self.out), "NAME is ubuntu"),
            (("--case", "nvram", "ubuntu26-arm64", self.base, self.out), "NAME is ubuntu"),
            (("--case", "nvram", "ubuntu24-uefi", self.base, self.out), "NAME is the base guest's"),
            (("--case", "nvram", "ubuntu24-ffb", self.d / "none", self.out), "no such guest directory"),
            (("--case", "nvram", "ubuntu24-ffb", self.base, self.base / "x"), "inside the base guest's"),
        ):
            with self.subTest(args=args):
                self.refused(self.run_it(*args), word)

    def test_an_existing_output_is_kept(self):
        write(self.out / "ubuntu24-ffb.qcow2", "mine")
        self.refused(self.make("nvram"), "already exists")
        self.assertEqual((self.out / "ubuntu24-ffb.qcow2").read_text(), "mine")

    def test_bases_and_debian_files(self):
        for opts in ("--memory 4096", "--uefi --disk b.qcow2", "--uefi --guest-vars uefi-vars.fd"):
            with self.subTest(opts=opts):
                write(self.base / "vm-run-options", opts + "\n")
                self.refused(self.make("nvram"), "vm-run-options")
        write(self.base / "vm-run-options", "--uefi\n")
        write(self.deb / "usr/lib/shim/shimx64.efi.signed", "shim.ubuntu,1")
        self.refused(self.make("nvram"), "isn't Debian's shim")


@unittest.skipUnless(sys.platform.startswith("linux"), "the tool is for the farm's hosts (GNU rm and find)")
class Made(Fake):
    def test_nvram(self):
        r = self.make("nvram")
        self.assertEqual(r.returncode, 0, r.stderr)
        esp = self.esp()
        self.assertEqual({k for k in esp if not k.startswith("ubuntu/")},
                         {"debian/shimx64.efi", "debian/grubx64.efi", "debian/mmx64.efi", "debian/fbx64.efi", "debian/BOOTX64.CSV",
                          "debian/grub.cfg", "BOOT/BOOTX64.EFI", "BOOT/grubx64.efi", "BOOT/mmx64.efi", "BOOT/fbx64.efi"})
        self.assertEqual(esp["BOOT/BOOTX64.EFI"], esp["debian/shimx64.efi"])
        self.assertEqual(esp["BOOT/grubx64.efi"], esp["debian/grubx64.efi"])
        self.assertEqual(esp["ubuntu/shimx64.efi"], "ushim")
        # The other system's root, not this disk's.
        self.assertNotIn(ROOT_UUID, esp["debian/grub.cfg"])
        self.assertEqual(len(esp["debian/grub.cfg"]), len(STUB))
        self.assertEqual((self.out / "vm-run-options").read_text(), "--uefi --no-secure-boot --guest-vars uefi-vars.fd\n")
        self.assertEqual({p.name for p in self.out.iterdir()},
                         {"ubuntu24-ffb.qcow2", "id_ed25519", "id_ed25519.pub", "root-password", "vm-run-options", "uefi-vars.fd",
                          "esp-before.txt", "esp.txt", "made.txt"})
        self.assertEqual((self.out / "id_ed25519").stat().st_mode & 0o777, 0o600)
        # Byte for byte the entry shim's fallback made on ubuntu24-uefi (the same partition).
        entry = next(e for e in json.loads(CORPUS.read_text())["boot"]["efi"]["entries"] if e["file"])
        got = {v["name"]: v["data"] for v in json.loads((self.state / "vars.json").read_text())["variables"]}
        self.assertEqual(got, {"Boot0000": entry["load_option_hex"], "BootOrder": "0000"})

    def test_fallback(self):
        r = self.make("fallback")
        self.assertEqual(r.returncode, 0, r.stderr)
        esp = self.esp()
        self.assertEqual(esp["debian/grub.cfg"], STUB)
        self.assertEqual(esp["BOOT/BOOTX64.EFI"], esp["debian/shimx64.efi"])
        # (fbx64.efi there would have shim write boot entries.)
        self.assertEqual({k for k in esp if k.startswith("BOOT/")}, {"BOOT/BOOTX64.EFI", "BOOT/grubx64.efi", "BOOT/mmx64.efi"})
        self.assertEqual((self.out / "vm-run-options").read_text(), "--uefi --no-secure-boot\n")
        self.assertFalse((self.out / "uefi-vars.fd").exists())
        self.assertEqual((self.base / "vm-run-options").read_text(), "--uefi\n")
        self.assertEqual((self.base / "ubuntu24-uefi.qcow2").read_text(), "disk")

    def test_other(self):
        r = self.make("other", PRINT="debian ubuntu")
        self.assertEqual(r.returncode, 0, r.stderr)
        esp = self.esp()
        # Debian's loader leads to this disk's system; the rest is nvram's.
        self.assertEqual(esp["debian/grub.cfg"], STUB)
        self.assertEqual(esp["BOOT/BOOTX64.EFI"], esp["debian/shimx64.efi"])
        self.assertEqual({k for k in esp if k.startswith("BOOT/")},
                         {"BOOT/BOOTX64.EFI", "BOOT/grubx64.efi", "BOOT/mmx64.efi", "BOOT/fbx64.efi"})
        self.assertEqual((esp["ubuntu/shimx64.efi"], esp["ubuntu/grub.cfg"]), ("ushim", STUB))
        self.assertEqual((self.out / "vm-run-options").read_text(), "--uefi --no-secure-boot --guest-vars uefi-vars.fd\n")
        self.assertTrue((self.out / "uefi-vars.fd").exists())
        # Debian's entry first, then Ubuntu's as shim's fallback makes it; both on the same partition.
        got = {v["name"]: v["data"] for v in json.loads((self.state / "vars.json").read_text())["variables"]}
        self.assertEqual(set(got), {"Boot0000", "Boot0001", "BootOrder"})   # (no BootNext: lost's)
        self.assertEqual(got["BootOrder"], "00000100")
        ubuntu = next(e for e in json.loads(CORPUS.read_text())["boot"]["efi"]["entries"] if e["file"])["load_option_hex"]
        self.assertEqual(got["Boot0001"], ubuntu)
        # (The two names are as long as each other, so only they differ.)
        debian = bytes.fromhex(ubuntu).replace("Ubuntu".encode("utf-16-le"), "debian".encode("utf-16-le"))
        self.assertEqual(got["Boot0000"], debian.replace("ubuntu".encode("utf-16-le"), "debian".encode("utf-16-le")).hex())

    def test_lost(self):
        r = self.make("lost", PRINT="debian ubuntu", NEXT="0001")
        self.assertEqual(r.returncode, 0, r.stderr)
        esp = self.esp()
        # Debian's GRUB looks for a root on no disk here (Debian's, not in the backup); the rest is other's.
        self.assertNotIn(ROOT_UUID, esp["debian/grub.cfg"])
        self.assertIn("0deb1a00-0000-4000-8000-00000000d13b", esp["debian/grub.cfg"])
        self.assertEqual(len(esp["debian/grub.cfg"]), len(STUB))
        self.assertEqual((esp["ubuntu/shimx64.efi"], esp["ubuntu/grub.cfg"]), ("ushim", STUB))
        self.assertEqual({k for k in esp if k.startswith("BOOT/")},
                         {"BOOT/BOOTX64.EFI", "BOOT/grubx64.efi", "BOOT/mmx64.efi", "BOOT/fbx64.efi"})
        self.assertEqual((self.out / "vm-run-options").read_text(), "--uefi --no-secure-boot --guest-vars uefi-vars.fd\n")
        # other's two entries and BootOrder, and BootNext Ubuntu's: the source's boot starts it.
        got = {v["name"]: v["data"] for v in json.loads((self.state / "vars.json").read_text())["variables"]}
        self.assertEqual(set(got), {"Boot0000", "Boot0001", "BootOrder", "BootNext"})
        self.assertEqual((got["BootOrder"], got["BootNext"]), ("00000100", "0100"))
        ubuntu = next(e for e in json.loads(CORPUS.read_text())["boot"]["efi"]["entries"] if e["file"])["load_option_hex"]
        self.assertEqual(got["Boot0001"], ubuntu)

    def test_lost_needs_boot_next_in_the_store(self):
        r = self.make("lost", PRINT="debian ubuntu")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("no BootNext 1", r.stderr)
        self.assertEqual(list(self.out.parent.iterdir()), [])

    def test_other_needs_both_entries_in_the_store(self):
        r = self.make("other", PRINT="ubuntu")
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("no entry for EFI/debian", r.stderr)
        self.assertEqual(list(self.out.parent.iterdir()), [])

    def test_a_failure_leaves_nothing(self):
        for what in ("convert", "grub", "fallback"):
            with self.subTest(what=what):
                if what == "grub":
                    write(self.tree / "var/lib/dpkg/status", "Package: grub2-common\nVersion: 2.12-9+deb13u2\n")
                if what == "fallback":
                    write(self.tree / "var/lib/dpkg/status", "Package: grub2-common\nVersion: 2.12-1ubuntu7.3\n")
                    write(self.tree / "boot/efi/EFI/BOOT/BOOTX64.EFI", "other")
                r = self.make("nvram", **({"FAIL_CONVERT": "1"} if what == "convert" else {}))
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertEqual(list(self.out.parent.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
