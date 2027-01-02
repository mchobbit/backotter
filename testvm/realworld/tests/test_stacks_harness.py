"""stick-backup-qemu.py's stacked cases (Q35-Q42): the harness's own logic, no VM.

    python3 -m unittest discover -s testvm/realworld/tests
"""

import argparse
import gzip
import hashlib
import importlib.machinery
import importlib.util
import os
import re
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
import unittest.mock

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(os.path.dirname(HERE), "stick-backup-qemu.py")


def load():
    loader = importlib.machinery.SourceFileLoader("stick_backup_qemu_h", SCRIPT)
    spec = importlib.util.spec_from_loader("stick_backup_qemu_h", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


sbq = load()


class RestorePassphraseTest(unittest.TestCase):
    """N4 (2026-12-10): Q40 gave alpine324-luks's restore no key, so it stopped at "no
    passphrase was given".  Its only file is luks-keyfile (make-bootstrap.sh: printable, no
    newline), which opens its kept LUKS2 header as a --passphrase-file does."""

    def setUp(self):
        self.gdir = tempfile.mkdtemp(prefix="sbq-keys-")
        self.addCleanup(shutil.rmtree, self.gdir, True)

    def put(self, name, data=b"secret-passphrase\n"):
        with open(os.path.join(self.gdir, name), "wb") as f:
            f.write(data)

    def test_luks_keyfile_only(self):
        self.put("luks-keyfile", b"QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo=")
        self.assertEqual(sbq.restore_key_args(self.gdir), " --passphrase-file /run/sbk-keys/luks-keyfile")

    def test_typable_first(self):
        self.put("luks-keyfile", b"QUJD")
        self.put("console-passphrase")
        self.assertEqual(sbq.restore_key_args(self.gdir), " --passphrase-file /run/sbk-keys/console-passphrase")

    def test_none(self):
        self.assertEqual(sbq.restore_key_args(self.gdir), "")


class Q41FreesAsItGoesTest(unittest.TestCase):
    """N5 (2026-12-10): Q41 zfsmirror peaked at 30.0 GiB under a 17 GiB reservation and
    filled cinqcent's RAM disk: every backup and restore of a guest stayed until the guest
    ended.  Now each restore's disks go when it ends, and a backup's files once its last
    restore has run, so a guest holds one backup and one restore at most."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-q41-")
        self.addCleanup(shutil.rmtree, self.work, True)
        self.devnull = open(os.devnull, "w")
        self.addCleanup(self.devnull.close)
        self._stdout, sys.stdout = sys.stdout, self.devnull
        self.addCleanup(setattr, sys, "stdout", self._stdout)
        self.res = sbq.Results(self.work)
        self.seen = []          # (step, the WORK_DIR files then)
        self.fail_at = None     # a restore's ONTO+DROP that fails
        self.orders = {}        # a restore's ONTO+DROP: both_orders asked for
        self.booted = {}        # a restore's ONTO+DROP: its check of the booted guest
        self.esps = {}          # a restore's ONTO+DROP: (ESPS, STAND_IN, STOPS)
        self.asked = {}         # a restore's ONTO+DROP: (the answers, the words wanted, UNITS)
        self.nvram = {}         # a restore's ONTO+DROP: NVRAM asked for
        for name, fake in (("rt_backup", self.rt_backup), ("rt_restore", self.rt_restore),
                           ("spike", lambda: types.SimpleNamespace(guest_disks=lambda gdir, g: ["d0", "d1"]))):
            self.addCleanup(setattr, sbq, name, getattr(sbq, name))
            setattr(sbq, name, fake)
        self.addCleanup(setattr, sbq, "JANITOR", sbq.JANITOR)

    def janitor(self, keep_failed=False, keep_max=None):
        a = argparse.Namespace(work=self.work, keep_failed=keep_failed, keep_max=keep_max, work_max=None,
                               vms=self.work)
        sbq.JANITOR = sbq.Janitor(a, self.res)
        self.addCleanup(sbq.JANITOR.stop.set)
        return a

    def files(self):
        return sorted(f for f in os.listdir(self.work) if f.endswith((".qcow2", ".fd")))

    def touch(self, name):
        with open(os.path.join(self.work, name), "wb") as f:
            f.write(b"x" * 4096)

    def rt_backup(self, a, res, case, g, drop=(), baseline=False, esps=None):
        who = sbq.stack_who(g, drop)
        self.seen.append((f"backup {who}", self.files()))
        for n in ("stick", "d0", "d0-run"):
            self.touch(f"{case.lower()}-{who}-{n}.qcow2")
        return {"id": "abc"}, ""

    def rt_restore(self, a, res, case, g, *, drop=(), onto=None, pre="", want=(), booted=None,
                   before_tsv=None, before_root=None, both_orders=False, units=False, esps=None, stand_in=True,
                   stops=False, nvram=False):
        who = sbq.stack_who(g, drop)
        onto = (0, 1) if onto is None else onto
        rtag = f"{case.lower()}-{who}-onto{''.join(map(str, onto))}"
        self.seen.append((f"restore {rtag}", self.files()))
        self.orders[rtag] = both_orders
        self.booted[rtag] = booted
        self.asked[rtag] = (pre, want, units)
        self.esps[rtag] = (esps, stand_in, stops)
        self.nvram[rtag] = nvram
        for n in [f"r{i}.qcow2" for i in onto] + ["stick.qcow2", "dstick.qcow2", "vars.fd"]:
            self.touch(f"{rtag}-{n}")
        if self.fail_at == rtag:
            res.check(case, False, "a restore fails")
        return ""

    def run_guest(self, a):
        m = sbq.JANITOR.mark("Q41")
        sbq.q41_guest(a, self.res, "Q41", "zm", (), (), (), ("the mirror comes back whole",))
        sbq.JANITOR.done(("Q41",), "q41-zm-*.qcow2", "q41-zm-*.fd", since=m)

    def test_one_backup_and_one_restore_at_most(self):
        a = self.janitor()
        self.run_guest(a)
        steps = dict(self.seen)
        # The second restore starts without the first's disks.
        self.assertFalse([f for f in steps["restore q41-zm-drop1-onto0"] if "-onto01-" in f])
        # Disk 0's backup starts without disk 1's backup or restores.
        self.assertFalse([f for f in steps["backup zm-drop0"] if "drop1" in f])
        self.assertEqual(self.files(), [])

    def test_whole_restores_boot_both_orders(self):
        # Q41 zfsmirror (2026-12-11): each whole restore boots with either disk first.
        self.run_guest(self.janitor())
        self.assertEqual(self.orders, {"q41-zm-drop1-onto01": True, "q41-zm-drop1-onto0": False,
                                       "q41-zm-drop0-onto01": True, "q41-zm-drop0-onto1": False})
        # And what the guest's row says is wanted of those, and of no other.
        self.assertEqual({t: "the mirror comes back whole" in want for t, (_, want, _) in self.asked.items()}, self.orders)

    def test_disk_0_left_out_built_degraded(self):
        # A1 (2026-12-14): onto the disks the backup has, DEGRADED typed, the booted guest's
        # failed units listed; a UEFI guest's ESP note is wanted too.
        gdir = os.path.join(self.work, "zm")
        os.mkdir(gdir)
        note = "Don't connect the old missing disk to this PC again"
        for opts, uefi in (("--uefi", True), ("", False)):
            with open(os.path.join(gdir, "vm-run-options"), "w") as f:
                f.write(opts + "\n")
            self.run_guest(self.janitor())
            pre, want, units = self.asked["q41-zm-drop0-onto1"]
            self.assertEqual((pre, units), ("DEGRADED\n", True))
            self.assertEqual(note in want, uefi)
            # And its boot entry (the user, 2026-12-16): said, and in B's NVRAM.
            self.assertEqual(" made for it, on /dev/" in want, uefi)
            self.assertEqual(self.nvram, {"q41-zm-drop1-onto01": False, "q41-zm-drop1-onto0": False,
                                          "q41-zm-drop0-onto01": False, "q41-zm-drop0-onto1": uefi})
            self.assertEqual(self.esps["q41-zm-drop0-onto1"], ({} if uefi else None, True, False))
            self.assertEqual(self.esps["q41-zm-drop0-onto01"][0], None)
            self.assertFalse(any(u for k, (_, _, u) in self.asked.items() if k != "q41-zm-drop0-onto1"))
            efi = "sda1 part vfat /boot/efi\n"
            for text, bad in ((efi + sbq.UNITS_LISTED, 0), (efi, 1),
                              (efi + "failed unit: boot-efi.mount loaded failed failed /boot/efi\n" + sbq.UNITS_LISTED, 1)):
                with self.subTest(opts=opts, text=text):
                    said = []
                    self.res.check = lambda case, ok, what: ok or said.append(what)
                    self.booted["q41-zm-drop0-onto1"](text)
                    del self.res.check
                    self.assertEqual(len(said), bad, said)

    def test_the_other_esp_takes_no_uuid(self):
        # debian13-stack, whose fstab mounts the second ESP too: no stand-in, and the boot stops.
        a = self.janitor()
        sbq.q41_other_esp(a, self.res, "Q41", "ds")
        self.assertEqual([s for s, _ in self.seen], ["backup ds-drop0", "restore q41-ds-drop0-onto1"])
        pre, want, _ = self.asked["q41-ds-drop0-onto1"]
        self.assertEqual(pre, "DEGRADED\n")
        self.assertIn("the boot loader is on the other one, /boot/efi2", want)
        self.assertEqual(self.esps["q41-ds-drop0-onto1"], ({}, False, True))
        self.assertFalse(any(self.nvram.values()))
        self.assertEqual(self.files(), [])

    def test_esp_problems(self):
        src = sbq.esp_facts("open=0\nfstab aa\nspec /dev/disk/by-uuid/C92A-80C8\nclose=0\n"
                            "esp BKOS1D2 C94B-0001\nesp BKOS1D1 C94A-2B66\n")
        self.assertEqual(src, {"fstab": "aa", "spec": "/dev/disk/by-uuid/C92A-80C8",
                               "esps": {"BKOS1D1": "C94A-2B66", "BKOS1D2": "C94B-0001"}})
        good = "fstab aa\nesp BKOS1D1 C92A-80C8\nesp BKOS1D2 C94B-0001\n"
        for text, stand_in, words in (
                (good, True, None), (good + "bootefi BKOS1D1 C92A-80C8\n", True, None),
                (good + "bootefi BKOS1D2 C94B-0001\n", True, "/boot/efi is mounted from BKOS1D2"),
                (good.replace("aa", "bb"), True, "/etc/fstab's hash"),
                (good.replace("C94B-0001", "C92A-80C8"), True, "BKOS1D2's ESP has the UUID C92A-80C8"),
                (good, False, "BKOS1D1's ESP has the UUID C92A-80C8"),
                (good.replace("C92A-80C8", "C94A-2B66"), False, None),
                (good.replace("C92A-80C8", "C94A-2B66"), True, "BKOS1D1's ESP has the UUID C94A-2B66"),
                ("", True, "/etc/fstab's hash")):
            with self.subTest(text=text, stand_in=stand_in):
                bad = sbq.esp_problems(src, sbq.esp_facts(text), stand_in)
                self.assertTrue(any(words in b for b in bad) if words else not bad, bad)
        self.assertTrue(sbq.esp_problems({}, {"esps": {}}, True), "nothing read is no pass")

    # A stand-in lsblk that takes its options as util-linux's does: -l, -r, -P and -J
    # are mutually exclusive (Q41 on cinqcent, 2026-12-15, ran "lsblk -lnro FSTYPE,UUID",
    # got "lsblk: options --list and --raw cannot be combined" on the stick and
    # "lsblk: mutually exclusive arguments: --pairs --tree --list --raw" on the booted
    # guest, and read 0 ESPs).  Its output is -r's: a space between columns, an empty
    # column empty (a disk's line with neither FSTYPE nor UUID is one space).
    FAKE_LSBLK = """lsblk() {
            o=${1#-}; n=0; for f in l r P J; do case "$o" in *"$f"*) n=$((n + 1)) ;; esac; done
            [ "$n" -le 1 ] || { echo "lsblk: mutually exclusive arguments: --pairs --tree --list --raw" >&2; return 1; }
            case "$*" in
            "-dnro NAME,SERIAL") printf 'sda OTHER\\nnvme0n1 BKOS1D1\\nnvme1n1 BKOS1D2\\n' ;;
            "-nro FSTYPE,UUID /dev/nvme0n1") printf ' \\nvfat C92A-80C8\\nlinux_raid_member 5d1c0bd1-8f2a-b0b2-3a3c-6d4f20e1a7c4\\nLVM2_member QW0d6m-3Rnc-oZ2d-yv3c-zP2N-0gdY-1i8nD3\\next4 6a6f2c1e-3d10-4e3b-9c8a-2f6b1c0e9d77\\n' ;;
            "-nro FSTYPE,UUID /dev/nvme1n1") printf ' \\nvfat C94B-0001\\nlinux_raid_member 5d1c0bd1-8f2a-b0b2-3a3c-6d4f20e1a7c4\\n' ;;
            "-dno PKNAME /dev/nvme0n1p1") echo nvme0n1 ;;
            "-dno SERIAL /dev/nvme0n1") echo BKOS1D1 ;;
            "-dno UUID /dev/nvme0n1p1") echo C92A-80C8 ;;
            *) echo "lsblk $*?" ;; esac; }
            findmnt() { echo /dev/nvme0n1p1; }; true"""

    def test_esp_scripts(self):
        # With stand-in tools: what the scripts print is what esp_facts reads.  The guest's
        # /etc/fstab stood in by one of ours (a Mac has none; the host's own is no input).
        fstab = os.path.join(self.work, "fstab")
        with open(fstab, "w") as f:
            f.write("UUID=C92A-80C8 /boot/efi vfat umask=0077 0 1\n")
        self.assertEqual(sbq.BOOTED_ESPS.count("/etc/fstab"), 1)
        script = sbq.BOOTED_ESPS.replace("/etc/fstab", fstab)
        r = subprocess.run(["sh", "-c", self.FAKE_LSBLK + script], capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        got = sbq.esp_facts(r.stdout)
        with open(fstab, "rb") as f:
            self.assertEqual(got.pop("fstab"), hashlib.sha256(f.read()).hexdigest())
        self.assertEqual(got, {"esps": {"BKOS1D1": "C92A-80C8", "BKOS1D2": "C94B-0001"}, "bootefi": ["BKOS1D1", "C92A-80C8"]})
        self.assertEqual(subprocess.run(["sh", "-n", "-c", sbq.ESPS]).returncode, 0)

    def test_nvram_entry(self):
        # A1's boot entry (the user, 2026-12-16): the stick's efibootmgr, read for the ESP
        # with fstab's UUID; both efibootmgr versions' -v text.
        fake = self.FAKE_LSBLK.replace('"-nro FSTYPE,UUID /dev/nvme0n1")', '"-nro FSTYPE,UUID,PARTUUID /dev/nvme0n1") '
                                       "printf ' \\n\\nvfat C92A-80C8 bc000000-0000-4000-8000-000000000012\\n' ;; xx)")
        fake = fake.replace('"-nro FSTYPE,UUID /dev/nvme1n1")', '"-nro FSTYPE,UUID,PARTUUID /dev/nvme1n1") '
                            "printf 'vfat C94B-0001 bc000000-0000-4000-8000-000000000022\\n' ;; yy)")
        v17 = "Boot0007* Ubuntu\tHD(1,GPT,BC000000-0000-4000-8000-000000000022,0x800,0x100000)/File(\\EFI\\ubuntu\\shimx64.efi)"
        v18 = "Boot0007* Ubuntu\tHD(1,GPT,bc000000-0000-4000-8000-000000000022,0x800,0x100000)/\\EFI\\ubuntu\\shimx64.efi"
        for v, order, bad in ((v17, "0007,0001", []), (v18, "0007,0001", []), (v18, "0001,0007", ["BootOrder (0001,0007)"]),
                              ("Boot0003* other\tHD(1,GPT,bc000000-0000-4000-8000-000000000012,0x800,0x1)/\\EFI\\x.efi", "0003",
                               ["no NVRAM boot entry names its partition bc000000-0000-4000-8000-000000000022"])):
            with self.subTest(v=v, order=order):
                efi = ("efibootmgr() { if [ \"$1\" = -v ]; then printf '%s\\n' 'BootCurrent: 0001' 'Boot0001* UEFI Misc Device\tPciRoot(0x0)' "
                       f"'{v}'; else printf '%s\\n' 'BootCurrent: 0001' 'BootOrder: {order}'; fi; }}; ")
                r = subprocess.run(["sh", "-c", fake + "\n" + efi + sbq.NVRAM_ENTRY.replace("@ESPUUID@", "C94B-0001")],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertIn("partuuid bc000000-0000-4000-8000-000000000022\n", r.stdout)
                got = sbq.nvram_entry_problems(r.stdout)
                self.assertEqual(len(got), len(bad), got)
                for b, g in zip(bad, got):
                    self.assertIn(b, g)
        self.assertEqual(sbq.nvram_entry_problems("partuuid \norder 0001\n"), ["no vfat with fstab's UUID on the restored disks"])
        self.assertIn("names no loader", sbq.nvram_entry_problems("partuuid p\norder 0002\nentry Boot0002* x\tHD(1,GPT,p)\n")[0])

    def test_esp_record_on_the_stick(self):
        # ESPS as the stick runs it (bko-holt and the mounted fstab stood in), through
        # esp_record: its check passes with both ESPs read, and fails with none.
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(os.path.join(d, "src", "etc"))
            with open(os.path.join(d, "src", "etc", "fstab"), "w") as f:
                # Its ESP is on the disk left out (BKOS1D0, not among the disks).
                f.write("# /boot/efi was on /dev/nvme0n1p1 during curtin installation\n"
                        "/dev/disk/by-uuid/C90D-0000 /boot/efi vfat defaults 0 1\n")
            os.makedirs(os.path.join(d, "bin"))
            with open(os.path.join(d, "bin", "bko-holt"), "w") as f:
                f.write("#!/bin/sh\necho '{}'\n")
            os.chmod(os.path.join(d, "bin", "bko-holt"), 0o755)
            env = dict(os.environ, PATH=os.path.join(d, "bin") + os.pathsep + os.environ["PATH"])

            class VM:
                a = None

                def __init__(self, change):
                    self.change = change

                def root(self, command, timeout=300, check=False):
                    script = self.change(command).replace("/mnt/bko-src", os.path.join(d, "src"))
                    script = script.replace("/run/bs1m", os.path.join(d, "run"))
                    return subprocess.run(["sh", "-c", fake + "\n" + script], capture_output=True, text=True,
                                          timeout=30, env=env)

            fake = self.FAKE_LSBLK
            # The fixed script, and the one Q41 ran (-l with -r).
            for change, ok, n in ((lambda c: c, True, 2),
                                  (lambda c: c.replace("lsblk -nro FSTYPE", "lsblk -lnro FSTYPE"), False, 0)):
                with self.subTest(ok=ok):
                    seen = []
                    res = types.SimpleNamespace(check=lambda case, good, what: seen.append((good, what)) or good)
                    with unittest.mock.patch.object(sbq, "save_out"):
                        got = sbq.esp_record(VM(change), res, "Q41", "rd (the source)")
                    self.assertEqual(seen, [(ok, f"rd (the source): its ESPs' UUIDs and its fstab read ({n} ESPs)")])
                    self.assertEqual(got.get("spec"), "/dev/disk/by-uuid/C90D-0000")
                    if ok:
                        self.assertEqual(got["esps"], {"BKOS1D1": "C92A-80C8", "BKOS1D2": "C94B-0001"})
                        self.assertEqual(sbq.esp_problems(got, got, False), [])
                    else:
                        self.assertIn("no ESP read from the source", sbq.esp_problems(got, got, False))

    @unittest.skipUnless(shutil.which("lsblk"), "no util-linux lsblk here")
    def test_esp_lsblk_options_real(self):
        # This host's own lsblk takes every option set the ESP scripts give it (a missing
        # device is its only complaint).
        sets = set(re.findall(r"lsblk (-[a-zA-Z]+) ([A-Z,]+)", sbq.ESP_LINES + sbq.BOOTED_ESPS))
        self.assertIn(("-nro", "FSTYPE,UUID"), sets)
        for opts, cols in sorted(sets):
            r = subprocess.run(["lsblk", opts, cols, "/dev/bko-no-such-disk"], capture_output=True, text=True, timeout=30)
            with self.subTest(opts=opts):
                self.assertNotRegex(r.stderr, "exclusive|cannot be combined|invalid option|unknown column")

    def test_stopped_for_boot_efi_alone(self):
        # systemd's own lines (colours, \\x2d, a long one's middle cut).
        dev = ("[\x1b[0;1;31m TIME \x1b[0m] Timed out waiting for device \x1b[0;1;39mdev-d…\x1b[0m"
               "x2duuid-C92A\\x2d80C8.device - /dev/disk/by-uuid/C92A-80C8.\r\n")
        dep = "[\x1b[0;1;38;5;185mDEPEND\x1b[0m] Dependency failed for \x1b[0;1;39m{}\x1b[0m.\r\n"
        efi, lfs = dep.format("boot-efi.mount\x1b[0m - /boot/efi"), dep.format("local-fs.target\x1b[0m - Local File Systems")
        end = "You are in emergency mode. After logging in, type\r\n"
        for text, words in (
                (dev + efi + lfs + end, None), (dev + lfs + end, None), (efi + end, None),
                (dev + dep.format("/boot/efi") + lfs + end, None),
                (dev + efi + lfs, "no emergency mode"),
                (lfs + end, "/boot/efi isn't among"),
                (dep.format("boot-efi2.mount - /boot/efi2") + lfs + end, "/boot/efi isn't among"),
                (dev + efi + dep.format("boot-efi2.mount - /boot/efi2") + lfs + end, "another mount failed: Dependency failed for boot-efi2"),
                (efi + dep.format("srv.mount - /srv") + end, "another mount failed"),
                (efi + dep.format("/srv") + end, "another mount failed"),
                (efi + "[FAILED] Failed to mount boot.mount - /boot.\r\n" + end, "another mount failed"),
                ("debian login:", "no emergency mode")):
            with self.subTest(text=text):
                bad = sbq.stopped_problems(text, "UUID=C92A-80C8")
                self.assertTrue(any(words in b for b in bad) if words else not bad, bad)

    def test_wait_console(self):
        log = os.path.join(self.work, "console.log")
        vm = types.SimpleNamespace(proc=types.SimpleNamespace(poll=lambda: 0))
        self.assertEqual(sbq.wait_console(vm, log, sbq.EMERGENCY, 0), "")
        with open(log, "w") as f:
            f.write(sbq.EMERGENCY)
        self.assertEqual(sbq.wait_console(vm, log, sbq.EMERGENCY, 0), sbq.EMERGENCY)

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU sed -i: the script runs in Linux guests")
    def test_add_nofail_script(self):
        # Its sed and awk, on an fstab; the rest of the script parses.
        self.assertEqual(subprocess.run(["sh", "-n", "-c", sbq.ADD_NOFAIL]).returncode, 0)
        f = os.path.join(self.work, "fstab")
        keep = "# UUID=1 /boot/efi vfat umask=0077 0 1\nUUID=BC00-0002 /boot/efi2 vfat umask=0077,nofail 0 1\n"
        with open(f, "w") as o:
            o.write(keep + "UUID=BC00-0001 /boot/efi vfat umask=0077 0 1\n")
        lines = [x.strip() for x in sbq.ADD_NOFAIL.splitlines() if x.strip().startswith(("sed -i", "awk '$2 == \"/boot/efi\""))]
        self.assertEqual(len(lines), 2)
        r = subprocess.run(["sh", "-c", f"f={f}\n" + "\n".join(lines)], capture_output=True, text=True)
        line = "UUID=BC00-0001 /boot/efi vfat umask=0077,nofail 0 1\n"
        self.assertEqual((r.stdout, r.stderr), ("nofail: " + line, ""))
        with open(f) as o:
            self.assertEqual(o.read(), keep + line)

    def test_manifests_of_a_failed_compare_stay(self):
        a = self.janitor()
        m = sbq.JANITOR.mark("Q40")
        paths = [os.path.join(self.work, f"q40-zm-{x}.tsv") for x in ("before", "onto01-after")]
        for p in paths:
            with open(p, "w") as f:
                f.write(f"{p}\t0o100644\n")
        sbq.keep_manifests(*paths)
        sbq.JANITOR.done(("Q40",), "q40-zm-*.tsv", since=m)
        for p in paths:
            self.assertFalse(os.path.exists(p))
            with gzip.open(p + ".gz", "rt") as f:
                self.assertEqual(f.read(), f"{p}\t0o100644\n")

    def test_failed_units_script(self):
        # Run by sh with a stand-in systemctl: each failed unit a line, the marker last, and
        # no marker when systemctl can't answer.
        for fake, want in (('echo "a.service loaded failed failed A"; echo "b.mount loaded failed failed B"',
                            "failed unit: a.service loaded failed failed A\nfailed unit: b.mount loaded failed failed B\n"
                            + sbq.UNITS_LISTED + "\n"),
                           ("true", sbq.UNITS_LISTED + "\n"), ("false", "")):
            r = subprocess.run(["sh", "-c", "systemctl() { " + fake + "; }; timeout() { :; }; true" + sbq.FAILED_UNITS],
                               capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, want, ""))

    def test_boot_efi_only_where_the_guest_has_an_esp(self):
        # Q41 zfsmirror drop0 (2026-12-11): a SeaBIOS guest, without an ESP, failed for no
        # /boot/efi.  A UEFI one (raid: vm-run-options --uefi) must have it mounted.
        gdir = os.path.join(self.work, "zm")
        os.mkdir(gdir)
        for opts, missing in (("--uefi --disk zm-b.qcow2", ["/boot/efi"]), ("--disk zm-b.qcow2", [])):
            with open(os.path.join(gdir, "vm-run-options"), "w") as f:
                f.write(opts + "\n")
            self.run_guest(self.janitor())
            for rtag, want in (("q41-zm-drop0-onto01", missing), ("q41-zm-drop0-onto1", missing),
                               ("q41-zm-drop1-onto01", []), ("q41-zm-drop1-onto0", [])):
                for text, failed in ((f"sda1 part vfat\n{sbq.UNITS_LISTED}", want),
                                     (f"sda1 part vfat /boot/efi\n{sbq.UNITS_LISTED}", [])):
                    with self.subTest(opts=opts, rtag=rtag, text=text):
                        said = []
                        self.res.check = lambda case, ok, what: ok or said.append(what)
                        self.booted[rtag](text)
                        del self.res.check
                        self.assertEqual([w.rsplit("shows ", 1)[-1].strip("'") for w in said], failed)

    def test_failed_restore_kept_with_its_backup(self):
        a = self.janitor(keep_failed=True)
        self.fail_at = "q41-zm-drop1-onto01"
        self.run_guest(a)
        left = self.files()
        # The failed restore's files and the backup its stick overlays need stay; the
        # restore that passed after it, and disk 0's (passed) backup, go.
        self.assertIn("q41-zm-drop1-onto01-r0.qcow2", left)
        self.assertIn("q41-zm-drop1-stick.qcow2", left)
        self.assertFalse([f for f in left if "-onto0-" in f or "drop0" in f], left)


class WorkBoundTest(unittest.TestCase):
    """N5's bound: WORK_DIR over --work-max (the run's cmp-run.sh --reserve D), or its
    filesystem under MIN_FREE_BYTES free, stops the run: every guest killed, no VM started
    again, and every disk image deleted at the end, --keep-failed or not."""

    def setUp(self):
        self.work = tempfile.mkdtemp(prefix="sbq-bound-")
        self.addCleanup(shutil.rmtree, self.work, True)
        self.devnull = open(os.devnull, "w")
        self.addCleanup(self.devnull.close)
        self._stdout, sys.stdout = sys.stdout, self.devnull
        self.addCleanup(setattr, sys, "stdout", self._stdout)
        self.res = sbq.Results(self.work)
        self.addCleanup(setattr, sbq, "JANITOR", sbq.JANITOR)
        self.addCleanup(setattr, sbq, "MIN_FREE_BYTES", sbq.MIN_FREE_BYTES)

    def janitor(self, work_max=None, keep_failed=True):
        a = argparse.Namespace(work=self.work, keep_failed=keep_failed, keep_max=None, work_max=work_max)
        sbq.JANITOR = jan = sbq.Janitor(a, self.res)
        jan.stop.set()          # no sampler: measure() by hand
        return a, jan

    def touch(self, name, size):
        with open(os.path.join(self.work, name), "wb") as f:
            f.write(b"x" * size)

    def test_under_bound(self):
        _, jan = self.janitor(work_max=1)
        self.touch("q41-a-r0.qcow2", 1 << 20)
        jan.measure()
        self.assertEqual(jan.over, "")

    def test_over_work_max_stops_the_run(self):
        a, jan = self.janitor(work_max=1 / 1024)       # 1 MiB
        self.touch("q41-a-r0.qcow2", 2 << 20)
        jan.measure()
        self.assertIn("--work-max", jan.over)
        with self.assertRaises(sbq.WorkFull):
            sbq.VM(a, "x", [])
        jan.finish(crashed=True)
        self.assertFalse(os.path.exists(os.path.join(self.work, "q41-a-r0.qcow2")))

    def test_low_free_space_stops_the_run(self):
        _, jan = self.janitor()
        sbq.MIN_FREE_BYTES = 1 << 62
        jan.measure()
        self.assertIn("free", jan.over)

    def test_crash_without_bound_keeps_with_keep_failed(self):
        _, jan = self.janitor()
        self.touch("q41-a-r0.qcow2", 4096)
        jan.finish(crashed=True)
        self.assertTrue(os.path.exists(os.path.join(self.work, "q41-a-r0.qcow2")))


class StackGuestsTest(unittest.TestCase):
    """E6/E7 (2026-12-10): the farm's Solus guest is solus49 (STACKS named solus, run
    through a symlink); its ESP nothing mounts is backed up (esp_cbm), and the gpt-auto
    guest's ESP (systemd's generator mounts it: esp_gpt_auto).  Q35 and Q40 expect both."""

    def test_solus49_not_solus(self):
        want = dict(sbq.STACKS)
        self.assertNotIn("solus", want)
        self.assertEqual(want["solus49"], ("esp_cbm",))

    def test_gpt_auto_guest(self):
        self.assertEqual(sbq.GPTAUTO_GUEST, "arch-gptauto")
        self.assertEqual(dict(sbq.STACKS)[sbq.GPTAUTO_GUEST], ("esp_gpt_auto",))

    def test_roundtrip_has_them(self):
        for g in ("solus49", sbq.GPTAUTO_GUEST):
            self.assertIn(g, sbq.ROUNDTRIP)

    def test_q40_backup_expects_d9(self):
        got = {}

        def stack_run(a, res, case, g, **kw):
            got.update(kw)
            return {}, ""
        self.addCleanup(setattr, sbq, "stack_run", sbq.stack_run)
        sbq.stack_run = stack_run
        work = tempfile.mkdtemp(prefix="sbq-rt-")
        self.addCleanup(shutil.rmtree, work, True)
        open(os.path.join(work, "rt-stick0.qcow2"), "w").close()
        a = argparse.Namespace(work=work)
        sbq.rt_backup(a, None, "Q40", "solus49")
        self.assertEqual(got.get("want_extra"), ("esp_cbm",))
        sbq.rt_backup(a, None, "Q40", "rocky10-lvm")
        self.assertEqual(got.get("want_extra"), ())


class Q42ResultScreenTest(unittest.TestCase):
    """HN6/Q2-H6 (2026-12-11): the result screen's lines carry an HH:MM:SS prefix
    ("03:16:01 Enrol again: dm_crypt-0: ..."), so a check anchored at "^Enrol again:" never
    matched and Q42 failed on a restore that passed."""

    LINE = ("Enrol again: dm_crypt-0: its systemd-tpm2 enrolment came back with its kept header, "
            "but it was made for the old machine")

    def test_timestamped_line(self):
        self.assertTrue(sbq.names_tpm2_reenrol("03:16:01 RESULT: PASS\n03:16:01 " + self.LINE + "\n"))

    def test_bare_line(self):
        self.assertTrue(sbq.names_tpm2_reenrol(self.LINE + "\n"))

    def test_after_the_restore_line_is_not_it(self):
        # The opener's earlier note ("After the restore: dm_crypt-0: its systemd-tpm2 ...")
        # mustn't stand in for the result screen's line.
        self.assertFalse(sbq.names_tpm2_reenrol("After the restore: dm_crypt-0: its systemd-tpm2 "
                                                "enrolment came back with its kept header\n"))
        self.assertFalse(sbq.names_tpm2_reenrol("03:16:01 Logs: Enrol again: dm_crypt-0: its systemd-tpm2 "
                                                "enrolment came back with its kept header\n"))


class BootAVarsTest(unittest.TestCase):
    """HN3, Q2-F2 (2026-12-10): boot A ran void-zbm-enc on a fresh OVMF store, so the dump
    held no ZFSBootMenu entries, load made none, and boot C ended in the UEFI Shell (the
    guest has no EFI/BOOT fallback).  Boot A now starts from a copy of the guest's own
    store (--guest-vars, Secure Boot off); boot B from a fresh one, a new machine's."""

    def setUp(self):
        self.root = tempfile.mkdtemp(prefix="sbq-vars-")
        self.addCleanup(shutil.rmtree, self.root, True)
        self.gdir = os.path.join(self.root, "void-zbm-enc")
        self.work = os.path.join(self.root, "work")
        os.makedirs(self.gdir)
        os.makedirs(self.work)
        self.devnull = open(os.devnull, "w")
        self.addCleanup(self.devnull.close)
        self._stdout, sys.stdout = sys.stdout, self.devnull
        self.addCleanup(setattr, sys, "stdout", self._stdout)

    def guest(self, opts, vars_data=b"GUEST-NVRAM"):
        with open(os.path.join(self.gdir, "vm-run-options"), "w") as f:
            f.write(opts + "\n")
        if vars_data is not None:
            with open(os.path.join(self.gdir, "uefi-vars.fd"), "wb") as f:
                f.write(vars_data)

    def test_copy_of_the_guests_own(self):
        self.guest("--uefi --no-secure-boot --guest-vars uefi-vars.fd")
        tag = os.path.join(self.work, "q40-void-zbm-enc")
        got = sbq.boot_a_vars(self.gdir, tag)
        self.assertEqual(got, f"{tag}-vars.fd")
        with open(got, "rb") as f:
            self.assertEqual(f.read(), b"GUEST-NVRAM")
        # A copy: what boot A's firmware writes never reaches the guest's store.
        with open(got, "wb") as f:
            f.write(b"written by boot A")
        with open(os.path.join(self.gdir, "uefi-vars.fd"), "rb") as f:
            self.assertEqual(f.read(), b"GUEST-NVRAM")

    def test_none_without_own_store(self):
        tag = os.path.join(self.work, "t")
        self.assertIsNone(sbq.boot_a_vars(self.gdir, tag))              # no vm-run-options
        self.guest("--uefi", None)
        self.assertIsNone(sbq.boot_a_vars(self.gdir, tag))              # a fresh store's guest
        self.guest("--uefi --no-secure-boot --guest-vars uefi-vars.fd", None)
        self.assertIsNone(sbq.boot_a_vars(self.gdir, tag))              # named, not there
        self.guest("--uefi --guest-vars uefi-vars.fd --guest-tpm aeon.tpm")
        self.assertIsNone(sbq.boot_a_vars(self.gdir, tag))              # Secure Boot's store
        self.assertEqual(os.listdir(self.work), [])

    def test_stack_run_boots_on_it(self):
        self.guest("--uefi --no-secure-boot --guest-vars uefi-vars.fd")
        seen = {}

        class VM:
            def __init__(self, a, name, disks, **kw):
                seen.update(kw, name=name, disks=disks)

            def wait_ssh(self):
                return False        # boot A stops here: nothing else runs

            def stop(self):
                pass
        for name, fake in (("VM", VM), ("overlay", lambda path, backing, size=None: path),
                           ("own_data", lambda p: 0),
                           ("spike", lambda: types.SimpleNamespace(guest_disks=lambda gdir, g: ["d0", "d1"]))):
            self.addCleanup(setattr, sbq, name, getattr(sbq, name))
            setattr(sbq, name, fake)
        a = argparse.Namespace(work=self.work, vms=self.root)
        sbq.stack_run(a, sbq.Results(self.work), "Q40", "void-zbm-enc")
        self.assertEqual(seen["vars_file"], os.path.join(self.work, "q40-void-zbm-enc-vars.fd"))
        with open(seen["vars_file"], "rb") as f:
            self.assertEqual(f.read(), b"GUEST-NVRAM")
        # The stick boots first, and every disk has a bootindex: OVMF deletes the entries
        # of the disks QEMU's boot order doesn't name (Q40 void-zbm-enc, deepin's A and B).
        index = [re.search(r"serial=(\w+),bootindex=(\d+)", " ".join(d)) for d in seen["disks"]]
        self.assertEqual([m and m.groups() for m in index], [("BKOSTICK", "1"), ("BKOS1D0", "2"), ("BKOS1D1", "3")])
        # A guest without a store of its own has nothing to lose: its disks as ever.
        self.guest("--uefi")
        sbq.stack_run(a, sbq.Results(self.work), "Q40", "void-zbm-enc")
        self.assertIsNone(seen["vars_file"])
        self.assertEqual(["bootindex" in " ".join(d) for d in seen["disks"]], [True, False, False])

    def test_the_backups_layout_has_the_guests_entries(self):
        usb = {"number": "0003", "description": "UEFI QEMU USB", "file": None}
        own = {"number": "0002", "description": "ZFSBootMenu", "file": r"\EFI\ZBM\VMLINUZ.EFI", "partition": {"number": 1, "device": "nvme0n1p1"}}
        for efi, want in (({"entries": [usb, own]}, []), ({"entries": [usb]}, ["Q"]), ({"entries": []}, ["Q"]), (None, ["Q"]),
                          # an entry on a partition of no disk of the guest's
                          ({"entries": [own | {"partition": {"number": 1, "device": None}}]}, ["Q"])):
            with self.subTest(efi):
                failed = []
                res = types.SimpleNamespace(check=lambda c, ok, what: ok or failed.append(c))
                sbq.nvram_check(res, "Q", "g", {"efi": efi})
                self.assertEqual(failed, want)

    def test_restore_starts_fresh(self):
        # Boot B is a new machine's: rt_restore copies OVMF's own store, never the guest's.
        import inspect
        src = inspect.getsource(sbq.rt_restore)
        self.assertIn('shutil.copy(f"{OVMF}/{VARS}", vars_fd)', src)
        self.assertNotIn("boot_a_vars", src)

class BiosBootMemoryTest(unittest.TestCase):
    """HN1/Q2-H1 (2026-12-10): boot C of every SeaBIOS guest (rocky10-raid5, rocky10-lvm,
    fedora44, ubuntu26-zfsmirror) printed "could not read the boot disk": SeaBIOS 1.17
    can't read an NVMe disk in a 6 GiB q35 VM.  The same restored disks boot to "login:"
    at 2 GiB (or 3 GiB) on NVMe.  Boot C of a non-UEFI guest runs at vm-run's 2 GiB, on
    NVMe as before; OVMF keeps 6 GiB."""

    def cmd(self, **kw):
        a = argparse.Namespace(port=2222, vars="/nonexistent-vars", work=tempfile.mkdtemp(prefix="sbq-mem-"))
        self.addCleanup(shutil.rmtree, a.work, True)
        seen = {}

        class Proc:
            stdout = None

        def popen(cmd, **_):
            seen["cmd"] = cmd
            return Proc()

        orig_popen, orig_thread = sbq.subprocess.Popen, sbq.threading.Thread
        sbq.subprocess.Popen = popen
        sbq.threading.Thread = lambda **_: types.SimpleNamespace(start=lambda: None)
        devnull = open(os.devnull, "w")
        out, sys.stdout = sys.stdout, devnull
        try:
            vm = sbq.VM(a, "x", [sbq.bkos_boot(0, "/nonexistent.qcow2")], **kw)
        finally:
            sys.stdout = out
            devnull.close()
            sbq.subprocess.Popen, sbq.threading.Thread = orig_popen, orig_thread
        sbq.VM.running.remove(vm)
        vm.console.close()
        c = seen["cmd"]
        return int(c[c.index("-m") + 1]), c

    def test_bios_restored_boot_fits_seabios(self):
        mib, c = self.cmd(uefi=False, memory=sbq.restored_memory(False))
        self.assertLessEqual(mib, 3072)
        self.assertTrue(any(x.startswith("nvme,drive=d0,serial=BKOS1D0") for x in c))

    def test_uefi_keeps_6g(self):
        self.assertEqual(self.cmd(uefi=True, memory=sbq.restored_memory(True))[0], 6144)

    def test_default_6g(self):
        self.assertEqual(self.cmd(uefi=False)[0], 6144)


class BootCBusTest(unittest.TestCase):
    """Boot C boots every guest's restored disks on NVMe, as the stick sees them.  The Alpine
    guests were on their own bus from HN2/Q2-H2 (2026-12-10: their mkinitfs features have no
    nvme, and their initramfs found no root) until load adds that feature (the user's
    decision, 2026-12-14).  A prefix in OWN_BUS_BOOT_PREFIXES still boots its guests on their
    own bus (vm-run-options' --disk-bus, vm-run's default virtio-blk), the same serials."""

    def setUp(self):
        self.gdir = tempfile.mkdtemp(prefix="sbq-bus-")
        self.addCleanup(shutil.rmtree, self.gdir, True)

    def opts(self, text):
        with open(os.path.join(self.gdir, "vm-run-options"), "w") as f:
            f.write(text)

    def test_default_is_virtio(self):
        self.assertEqual(sbq.guest_disk_bus(self.gdir), "virtio")
        self.opts("--uefi --no-secure-boot\n")
        self.assertEqual(sbq.guest_disk_bus(self.gdir), "virtio")

    def test_named_bus(self):
        self.opts("--uefi --disk-bus nvme --disk b.qcow2\n")
        self.assertEqual(sbq.guest_disk_bus(self.gdir), "nvme")

    def test_every_guest_on_nvme(self):
        self.opts("--uefi --no-secure-boot\n")
        for g in ("alpine324-luks", "alpine324-lvm", "ubuntu26-luks", "rocky10-lvm", "leap16"):
            self.assertEqual(sbq.boot_c_bus(self.gdir, g), "nvme")

    def test_a_prefix_boots_on_its_own_bus(self):
        self.addCleanup(setattr, sbq, "OWN_BUS_BOOT_PREFIXES", sbq.OWN_BUS_BOOT_PREFIXES)
        sbq.OWN_BUS_BOOT_PREFIXES = ("alpine",)
        self.assertEqual(sbq.boot_c_bus(self.gdir, "alpine324-luks"), "virtio")
        self.assertEqual(sbq.boot_c_bus(self.gdir, "leap16"), "nvme")

    def test_virtio_device(self):
        d = sbq.bkos_boot(1, "/w/r1.qcow2", "virtio")
        self.assertIn("virtio-blk-pci,drive=d1,serial=BKOS1D1,bootindex=3", d)
        self.assertFalse(any(x.startswith("nvme,") for x in d))

    def test_nvme_device(self):
        self.assertIn("nvme,drive=d0,serial=BKOS1D0,bootindex=2", sbq.bkos_boot(0, "/w/r0.qcow2"))

    def test_rank_reverses_order(self):
        # Q41 zfsmirror's second boot C: disk 1 first, disk 0 second.
        self.assertIn("nvme,drive=d1,serial=BKOS1D1,bootindex=2", sbq.bkos_boot(1, "/w/r1.qcow2", rank=0))
        self.assertIn("nvme,drive=d0,serial=BKOS1D0,bootindex=3", sbq.bkos_boot(0, "/w/r0.qcow2", rank=1))

    def test_other_bus_refused(self):
        with self.assertRaises(SystemExit):
            sbq.bkos_boot(0, "/w/r0.qcow2", "sata")


if __name__ == "__main__":
    unittest.main()
