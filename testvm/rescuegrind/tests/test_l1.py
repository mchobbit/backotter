"""rg l1 (RescueGrind1's L1, the wider boot matrix; build step RG1-3): profiles.tsv (a pairwise
set) and its parser; the hardware options as changes to stick/boot-test.py's own QEMU command;
L1's guest lines, run by sh with stand-in tools; the judging of a boot; the floor's bisection;
the screen helpers; and the whole `rg l1` with a stand-in cmp-run.sh, boot-test.py and vm-store,
the deliberately bad profile among them.  Nothing boots."""
import importlib.machinery
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import test_rg   # noqa: E402 (the grind-world fixture)
from test_rg import rg, write, REPO   # noqa: E402

L1 = os.path.join(HERE, "..", "l1.py")
_l = importlib.machinery.SourceFileLoader("rg_l1_under_test", L1)
_s = importlib.util.spec_from_loader("rg_l1_under_test", _l)
l1 = importlib.util.module_from_spec(_s)
_l.exec_module(l1)

_bl = importlib.machinery.SourceFileLoader("boot_test_for_l1", os.path.join(REPO, "stick", "boot-test.py"))
_bs = importlib.util.spec_from_loader("boot_test_for_l1", _bl)
boot_test = importlib.util.module_from_spec(_bs)
_bl.exec_module(boot_test)

HAVE_QEMU_IMG = shutil.which("qemu-img") is not None


def hw(**kw):
    d = {"name": "t", "firmware": "uefi", "ram_mib": 4096, "ram": "4096", "cpus": 2, "machine": "q35", "bus": "xhci",
         "extra": "none", "vga": "std", "expect": "pass"}
    d.update(kw)
    return d


def real_cmd(plat="linux", mode="uefi"):
    """boot-test.py's own qemu_command for PLAT (its overlay and firmware copy stubbed)."""
    with mock.patch.object(boot_test.subprocess, "run"), mock.patch.object(boot_test.shutil, "copy"):
        return boot_test.qemu_command("/x/stick.img", plat, mode, "usb", "/tmp/none")


class Table(unittest.TestCase):
    def test_committed_profiles_are_pairwise(self):
        profiles, unsup = l1.read_profiles()
        passing = [p for p in profiles if p["expect"] == "pass"]
        self.assertEqual(len(passing), 20)
        self.assertEqual(l1.pairs_missing(profiles), [])
        bad = [p for p in profiles if p["expect"] == "fail"]
        self.assertEqual([(p["name"], p["platforms"]) for p in bad], [("bad-ram", ("linux",))])
        for u in unsup:
            self.assertIn(u["platform"], l1.PLATS + ("all",))
        # every factor's every value is in the set (the spec's factors, §4.1)
        self.assertEqual({p["bus"] for p in passing}, {"xhci", "ehci", "sata", "nvme", "virtio"})
        self.assertEqual({p["cpus"] for p in passing}, {1, 2, 4, 16})
        self.assertEqual({p["ram"] for p in passing}, {"floor", "floor+256", "4096", "16384"})
        self.assertEqual({p["extra"] for p in passing}, {"none", "blank", "failing"})

    def test_committed_floors_parse(self):
        floors = l1.read_floors()
        for p, m in floors.items():
            self.assertIn(p, l1.PLATS)
            self.assertGreater(m, 64)

    def test_bad_rows_are_refused(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "p.tsv")
            for row, msg in (("profile\tx\tbios\tfloor\t3\tq35\txhci\tnone\tstd\tpass\tall", "cpus"),
                             ("profile\tx\tbios\tlots\t2\tq35\txhci\tnone\tstd\tpass\tall", "ram"),
                             ("profile\tx\tbios\t512\t2\tq35\tscsi\tnone\tstd\tpass\tall", "bus"),
                             ("profile\tx\tbios\t512\t2\tq35\txhci\tnone\tstd\tpass\tbeos", "platforms"),
                             ("unsupported\tlinux\tbus=xhci", "unsupported PLATFORM"),
                             ("unsupported\tlinux\tcolour=red\tc", "match"),
                             ("thing\tx", "a row is")):
                write(p, row + "\n")
                with self.assertRaisesRegex(l1.ProfileError, msg):
                    l1.read_profiles(p)
            write(p, "profile\tx\tbios\t512\t2\tq35\txhci\tnone\tstd\tpass\tall\n" * 2)
            with self.assertRaisesRegex(l1.ProfileError, "again"):
                l1.read_profiles(p)

    def test_ram_and_unsupported(self):
        self.assertEqual(l1.ram_mib("floor", 700), 700)
        self.assertEqual(l1.ram_mib("floor+256", 700), 956)
        self.assertEqual(l1.ram_mib("16384", None), 16384)
        with self.assertRaisesRegex(l1.ProfileError, "no RAM floor"):
            l1.ram_mib("floor", None)
        unsup = [{"platform": "dragonfly", "match": {"machine": "q35"}, "cause": "interrupts astray"},
                 {"platform": "freebsd", "match": {"bus": "xhci", "firmware": "uefi"}, "cause": "bad CSW"}]
        self.assertEqual(l1.unsupported_cause(hw(machine="q35"), "dragonfly", unsup), "interrupts astray")
        self.assertIsNone(l1.unsupported_cause(hw(machine="pc"), "dragonfly", unsup))
        self.assertIsNone(l1.unsupported_cause(hw(machine="q35"), "linux", unsup))
        self.assertEqual(l1.unsupported_cause(hw(bus="xhci", firmware="uefi"), "freebsd", unsup), "bad CSW")
        self.assertIsNone(l1.unsupported_cause(hw(bus="xhci", firmware="bios"), "freebsd", unsup))

    def test_defaults_come_from_boot_test(self):
        self.assertEqual(l1.platform_defaults(boot_test, "linux"), ("q35", "xhci"))
        self.assertEqual(l1.platform_defaults(boot_test, "dragonfly"), ("pc", "ehci"))
        self.assertEqual(l1.platform_defaults(boot_test, "freebsd"), ("q35", "ehci"))
        p = {"name": "d", "firmware": "bios", "ram": "floor", "cpus": 1, "machine": "default", "bus": "default",
             "extra": "none", "vga": "std", "expect": "pass"}
        r = l1.resolve(p, "illumos", 600, l1.platform_defaults(boot_test, "illumos"))
        self.assertEqual((r["machine"], r["bus"], r["ram_mib"]), ("pc", "xhci", 600))


class Command(unittest.TestCase):
    """The profile as changes to boot-test.py's own command: what it doesn't name stays."""

    def test_today_is_what_the_wrapper_expects(self):
        c = real_cmd()
        self.assertEqual(c[c.index("-smp") + 1], "2")
        self.assertEqual(c[c.index("-m") + 1], "4096")
        same = l1.apply_profile(c, hw(), {})
        self.assertEqual(same, c)   # linux's defaults: nothing changes

    def test_cpus_ram_machine_and_smm_kept(self):
        c = real_cmd(mode="uefi-secureboot")
        n = l1.apply_profile(c, hw(cpus=16, ram_mib=700, machine="pc"), {})
        self.assertEqual((n[n.index("-smp") + 1], n[n.index("-m") + 1]), ("16", "700"))
        self.assertEqual(n[n.index("-machine") + 1], "pc,smm=on")
        self.assertEqual(len(n), len(c))

    def test_buses(self):
        c = real_cmd()
        n = l1.apply_profile(c, hw(bus="ehci"), {})
        self.assertIn("usb-ehci,id=usb", n)
        self.assertIn("usb-storage,bus=usb.0,drive=stick,bootindex=1", n)
        n = l1.apply_profile(real_cmd("freebsd"), hw(bus="xhci"), {})
        self.assertIn("qemu-xhci,id=usb", n)
        for bus, dev in (("sata", "ide-hd,bus=bkoahci.0,drive=stick,serial=BKOSTICK,bootindex=1"),
                         ("nvme", "nvme,drive=stick,serial=BKOSTICK,bootindex=1"),
                         ("virtio", "virtio-blk-pci,drive=stick,serial=BKOSTICK,bootindex=1")):
            n = l1.apply_profile(c, hw(bus=bus), {})
            self.assertIn(dev, n, bus)
            self.assertFalse([a for a in n if a.startswith("usb-storage")], bus)
            self.assertIn("qemu-xhci,id=usb", n)   # (the zoo's USB stick goes on it)
            self.assertEqual(n.index(dev) - 1, n.index("-device", n.index(dev) - 1))
        n = l1.apply_profile(c, hw(bus="sata"), {})
        self.assertLess(n.index("ahci,id=bkoahci"), n.index("ide-hd,bus=bkoahci.0,drive=stick,serial=BKOSTICK,bootindex=1"))

    def test_extra_disks_and_vga(self):
        c = real_cmd()
        n = l1.apply_profile(c, hw(extra="blank"), {"blank": "/r/blank.qcow2"})
        self.assertIn("if=none,id=blank,format=qcow2,file=/r/blank.qcow2", n)
        self.assertIn("ide-hd,bus=bkoahcix.0,drive=blank,serial=BKOBLANK", n)
        n = l1.apply_profile(c, hw(extra="failing", vga="none"), {"failing": "/r/f.raw"})
        node = json.loads(n[n.index("-blockdev") + 1])
        self.assertEqual(node["file"]["driver"], "blkdebug")
        self.assertEqual(node["file"]["inject-error"], [{"event": "read_aio", "errno": 5}])
        self.assertEqual(node["file"]["image"]["filename"], "/r/f.raw")
        self.assertIn("virtio-blk-pci,drive=faildisk,serial=BKOFAIL", n)
        self.assertEqual(n[-2:], ["-vga", "none"])

    def test_a_changed_boot_test_is_refused(self):
        c = [a.replace("usb-storage", "usb-uas") for a in real_cmd()]
        with self.assertRaisesRegex(l1.ProfileError, "qemu_command changed"):
            l1.apply_profile(c, hw(bus="nvme"), {})

    @unittest.skipUnless(HAVE_QEMU_IMG, "qemu-img")
    def test_disks_made_and_writes_seen(self):
        with tempfile.TemporaryDirectory() as d:
            disks = l1.make_disks(hw(extra="blank"), d)
            self.assertEqual(l1.written_bytes(disks["blank"]), 0)
            subprocess.run(["qemu-io", "-f", "qcow2", "-c", "write -P 7 1M 64k", disks["blank"]], check=True,
                           capture_output=True)
            self.assertEqual(l1.written_bytes(disks["blank"]), 65536)
            disks = l1.make_disks(hw(extra="failing"), d)
            self.assertEqual(os.path.getsize(disks["failing"]), 1 << 30)
            self.assertLess(os.stat(disks["failing"]).st_blocks, 64)


class GuestLines(unittest.TestCase):
    def run_lines(self, plat, tools):
        with tempfile.TemporaryDirectory() as d:
            for n, body in tools.items():
                write(os.path.join(d, "bin", n), "#!/bin/sh\n" + body + "\n", 0o755)
            script = boot_test.CHECK_FUNCTION + l1.guest_lines(plat)
            env = dict(os.environ, PATH=os.path.join(d, "bin") + ":" + os.environ["PATH"])
            r = subprocess.run(["sh", "-c", script], capture_output=True, text=True, env=env, timeout=30)
            return {m[0]: (m[1], m[2].strip()) for m in re.findall(r"BKO-CHECK (\S+) (ok|FAIL) ?(.*)", r.stdout)}

    def test_bsd_lines(self):
        sysctl = 'case $2 in hw.ncpu) echo 4 ;; hw.physmem) echo 1073741824 ;; hw.physmem64) echo 2147483648 ;; esac'
        for plat, mib in (("freebsd", "1024"), ("netbsd", "2048"), ("openbsd", "1024"), ("dragonfly", "1024")):
            got = self.run_lines(plat, {"sysctl": sysctl, "dmesg": "echo booted fine"})
            self.assertEqual(got["l1-hw"], ("ok", f"4 cpus, {mib} MiB"), plat)
            self.assertEqual(got["l1-kernel-log"], ("ok", "clean"), plat)
        got = self.run_lines("freebsd", {"sysctl": sysctl, "dmesg": "echo 'Fatal trap 12: page fault'"})
        self.assertEqual(got["l1-kernel-log"][0], "FAIL")
        self.assertIn("Fatal trap 12", got["l1-kernel-log"][1])

    def test_linux_and_illumos_and_haiku_lines(self):
        got = self.run_lines("linux", {"nproc": "echo 16", "dmesg": "echo '[ 3.1] BUG: unable to handle page fault'"})
        if test_rg.LINUX:   # (this machine's /proc/meminfo)
            self.assertRegex(got["l1-hw"][1], r"^16 cpus, \d+ MiB$")
        self.assertEqual(got["l1-kernel-log"][0], "FAIL")
        got = self.run_lines("illumos", {"psrinfo": "printf '0 on-line\\n1 on-line\\n'",
                                         "prtconf": "echo 'Memory size: 2048 Megabytes'", "dmesg": "echo ok"})
        self.assertEqual(got["l1-hw"], ("ok", "2 cpus, 2048 MiB"))
        got = self.run_lines("haiku", {"sysinfo": 'case $1 in -cpu) printf "CPU #0: x\\nCPU #1: x\\n" ;; '
                                                  '-mem) echo "1024 MB total" ;; esac', "cat": "echo boot"})
        self.assertEqual(got["l1-hw"], ("ok", "2 cpus, 1024 MB total MiB"))

    def test_lines_have_no_single_quote_inside(self):
        for p in l1.PLATS:
            for line in l1.guest_lines(p).splitlines():
                body = line.split(" ", 2)[2]
                self.assertTrue(body.startswith("'") and body.endswith("'") and "'" not in body[1:-1], line)

    def test_harness_is_the_tree_but_checks_sh(self):
        with tempfile.TemporaryDirectory() as d:
            stick = os.path.join(d, "stick")
            write(os.path.join(stick, "boot-test.py"), "# bt\n")
            write(os.path.join(stick, "zoo_guard.py"), "# zg\n")
            write(os.path.join(stick, "linux", "checks.sh"), "# c\ncheck a 'true'\n")
            write(os.path.join(stick, "linux", "config-checks.sh"), "check b 'true'\n")
            bt = l1.make_harness(stick, "linux", os.path.join(d, "h"))
            self.assertEqual(os.readlink(bt), os.path.join(stick, "boot-test.py"))
            self.assertTrue(os.path.islink(os.path.join(d, "h", "linux", "config-checks.sh")))
            with open(os.path.join(d, "h", "linux", "checks.sh")) as f:
                text = f.read()
            self.assertTrue(text.startswith("# c\ncheck a 'true'\ncheck l1-hw "))
            with open(os.path.join(stick, "linux", "checks.sh")) as f:
                self.assertEqual(f.read(), "# c\ncheck a 'true'\n")


class Judge(unittest.TestCase):
    F = boot_test.FAILURE
    OK = b"BKO-CHECK kernel ok Linux 6.8\nBKO-CHECK l1-hw ok 4 cpus, 3900 MiB\nBKO-CHECK l1-kernel-log ok clean\n"

    def test_pass(self):
        self.assertEqual(l1.judge(hw(cpus=4), "linux", True, "uefi (usb): reached login in 20 s\nro-boot-zoo: ok\n",
                                  self.OK, 0, self.F)[:2], ("PASS", ""))

    def test_each_cause_has_its_line(self):
        v, why, _ = l1.judge(hw(cpus=16), "linux", True, "", self.OK, 0, self.F)
        self.assertEqual((v, why), ("FAIL", "l1-hw: the guest has 4 CPUs, the profile 16"))
        log = b"[    1.2] Kernel panic - not syncing: Out of memory and no killable processes...\r\n"
        v, why, _ = l1.judge(hw(), "linux", False, "bios: boot FAILED (see x.log)\n", log, 0, self.F)
        self.assertEqual(why, "boot FAILED: [    1.2] Kernel panic - not syncing: Out of memory and no killable "
                              "processes...")
        v, why, _ = l1.judge(hw(), "linux", False, "uefi: no match for [b'x'] (see x.log)\n", b"GRUB loading\nerror: out of memory\n", 0, self.F)
        self.assertEqual(why, "timed out waiting on the console (the menu, a prompt or a check's line); its last line: "
                              "'error: out of memory'")
        # a panic that stopped the boot (Haiku's kdebug waits) beats the timeout it caused
        log = b"[=3hPANIC: did not find any boot partitions! \r\n 4 ffff (+ 240) <kernel_x86_64> panic() + 0xb7\r\nkdebug> "
        v, why, _ = l1.judge(hw(), "haiku", False, "uefi: no match for [b'x'] (see x.log)\n", log, 0, self.F)
        self.assertEqual(why, "console: [=3hPANIC: did not find any boot partitions! (then the timeout)")
        v, why, _ = l1.judge(hw(cpus=4), "linux", False, "ro-boot-zoo: FAIL p3 (ntfs) 2 blocks\n", self.OK, 0, self.F)
        self.assertEqual(why, "ro-boot-zoo: FAIL p3 (ntfs) 2 blocks")
        v, why, _ = l1.judge(hw(cpus=4), "linux", True, "", self.OK, 4096, self.F)
        self.assertEqual(why, "the blank disk was written: 4096 bytes")
        v, why, _ = l1.judge(hw(cpus=4), "linux", True, "", b"[ 9.0] INFO: task kworker blocked for more than 120 seconds.\n"
                             + self.OK, 0, self.F)
        self.assertEqual((v, why), ("FAIL", "console: [ 9.0] INFO: task kworker blocked for more than 120 seconds."))
        v, why, _ = l1.judge(hw(cpus=4), "linux", False, "", self.OK.replace(b"kernel ok", b"kernel FAIL"), 0, self.F)
        self.assertEqual(why, "check kernel FAIL: Linux 6.8")
        v, why, _ = l1.judge(hw(), "linux", False, "", b"", 0, self.F)
        self.assertEqual((v, why), ("FAIL", "no checks ran"))

    def test_screen_checks_under_vga_none_are_noted_not_counted(self):
        log = self.OK + b"BKO-CHECK console-screen FAIL \nBKO-CHECK root-shells FAIL \n"
        notes = []
        v, why, _ = l1.judge(hw(cpus=4, vga="none"), "dragonfly", False, "", log, 0, self.F, notes)
        self.assertEqual((v, why), ("PASS", ""))
        self.assertEqual(len(notes), 2)
        v, why, _ = l1.judge(hw(cpus=4, vga="none"), "freebsd", False, "", log, 0, self.F)
        self.assertEqual((v, why), ("FAIL", "check root-shells FAIL: "))   # (FreeBSD's is ttyv1-root-shell)
        v, why, _ = l1.judge(hw(cpus=4, vga="none"), "linux", False, "", log.replace(b"root-shells", b"x"), 0, self.F)
        self.assertEqual((v, why), ("FAIL", "check console-screen FAIL: "))   # (Linux's run with no card)
        v, why, _ = l1.judge(hw(cpus=4, vga="std"), "dragonfly", False, "", log, 0, self.F)
        self.assertEqual((v, why), ("FAIL", "check console-screen FAIL: "))

    def test_an_echoed_typed_line_is_not_a_console_oops(self):
        typed = ("check " + l1.guest_lines("netbsd").splitlines()[1].split(" ", 1)[1]).encode()
        self.assertFalse(l1.OOPS.search(typed.replace(b"check l1-", b"x")))   # (the pattern alone)
        v, why, _ = l1.judge(hw(cpus=4), "netbsd", True, "", b"# " + typed + b"\r\n" + self.OK, 0, self.F)
        self.assertEqual((v, why), ("PASS", ""))

    def test_a_check_result_line_is_not_a_console_oops(self):
        log = self.OK.replace(b"l1-kernel-log ok clean", b"l1-kernel-log FAIL Oops: 0002")
        v, why, _ = l1.judge(hw(cpus=4), "linux", False, "", log, 0, self.F)
        self.assertEqual(why, "check l1-kernel-log FAIL: Oops: 0002")


class Floor(unittest.TestCase):
    def test_bisect(self):
        tried = []
        f, t = l1.bisect_floor(lambda m: tried.append(m) or m >= 700, 64, 2048, 32)
        self.assertEqual(f, 704)
        self.assertEqual(t[0], (2048, True))
        self.assertEqual(t[-1], (704, True))   # the confirming boot
        self.assertTrue(all(m % 32 == 0 for m, _ in t))
        self.assertLessEqual(len(t), 9)

    def test_flaky_floor_is_raised_and_none_when_hi_fails(self):
        seen = {}

        def boot(m):
            seen[m] = seen.get(m, 0) + 1
            return m >= 736 or (m == 704 and seen[m] == 1)
        f, _ = l1.bisect_floor(boot, 64, 2048, 32)
        self.assertEqual(f, 736)
        self.assertEqual(l1.bisect_floor(lambda m: False, 64, 2048, 32)[0], None)
        self.assertEqual(l1.bisect_floor(lambda m: True, 64, 2048, 32, hi_passed=True)[0], 96)


class Screen(unittest.TestCase):
    def test_ppm_and_facts(self):
        with tempfile.TemporaryDirectory() as d:
            p = os.path.join(d, "s.ppm")
            w, h = 64, 40
            px = bytearray(b"\0\0\0" * w * h)
            for i in range(0, 300):
                px[i * 3:i * 3 + 3] = b"\xaa\xaa\xaa"
            with open(p, "wb") as f:
                f.write(b"P6\n%d %d\n255\n" % (w, h) + bytes(px))
            facts = l1.screen_facts(*l1.read_ppm(p))
            self.assertEqual(facts["size"], "64x40")
            self.assertGreater(facts["lit"], 0.05)
            with open(p, "wb") as f:
                f.write(b"P6\n%d %d\n255\n" % (w, h) + b"\0" * (w * h * 3))
            blank = l1.screen_facts(*l1.read_ppm(p))
            self.assertEqual(blank["lit"], 0.0)
            self.assertNotEqual(blank["sha256"], facts["sha256"])
            self.assertEqual(l1.screen_moved(blank, blank), 0.0)
            self.assertGreater(l1.screen_moved(blank, facts), 0.05)
            self.assertEqual(l1.screen_moved(blank, dict(facts, size="1x1")), 1.0)

    def test_keys(self):
        sent = []
        l1.type_keys(lambda s, c, a: sent.append(a["keys"]), "/s", "echo B-9 >/dev/ttyS0\n")
        self.assertEqual(sent[5], [{"type": "qcode", "data": "shift"}, {"type": "qcode", "data": "b"}])
        self.assertEqual(sent[-1], [{"type": "qcode", "data": "ret"}])
        for p in l1.PLATS:   # every line the release boot types has keys
            for text in (f"echo BKO-VGA-0A1B2C3D >{l1.SERIAL_DEV[p]}\n", boot_test.POWEROFF.get(p, "shutdown -p now")):
                l1.type_keys(lambda s, c, a: None, "/s", text)

    def test_the_shells_keys_follow_what_the_console_shows(self):
        # Before RT13 the old menu's item 1; since, bko-rescue's s (after a Tab off a text field),
        # or plain mode's s and Enter (rescue-tui.md, D7).
        k = lambda t: l1.shell_keys(boot_test, t)
        self.assertEqual(k(b"BackOtter rescue stick (placeholder console) on x\r\nChoose [1-6]: "), "1\n")
        self.assertEqual(k(b"\x1b[7m Arrows: move | Enter: pick | s: shell | L: lines | C: colour | P: plain"), "s")
        self.assertEqual(k(b"\x1b[7m Tab: next | s: shell | L: lines | C: colour | P: plain"), "\ts")
        self.assertEqual(k(b"1) Type a location\r\nChoose [1-2, s]: "), "s\n")
        self.assertEqual(k(b""), "\ts", "nothing seen")
        # The last one counts: the old menu after bko-rescue's screen (menu in its shell).
        self.assertEqual(k(b"\x1b[7m Tab: next | s: shell | L: lines | C: colour | P: plain\x1b[0m Choose [1-4]: "), "1\n")
        for keys in ("s", "\ts", "s\n", "1\n"):
            l1.type_keys(lambda s, c, a: None, "/s", keys)
        self.assertIn("/dev/vcs1", l1.VCS_TEXT)

    def test_release_nic_reaches_nothing_outside(self):
        # The release boot types on the screen: its one NIC is slirp with restrict=on (QEMU's
        # default NIC, which boot-test.py's command gets, reaches the internet), the key login's
        # hostfwd kept.
        for ssh in (False, True):
            args = l1.release_nic(2471, ssh)
            self.assertEqual(args[0], "-nic")
            self.assertEqual(len(args), 2)
            self.assertIn("restrict=on", args[1].split(","))
            self.assertTrue(args[1].startswith("user,"))
        self.assertIn("hostfwd=tcp:127.0.0.1:2471-:22", l1.release_nic(2471, True)[1].split(","))
        self.assertNotIn("model=", l1.release_nic(2471, False)[1])   # (the machine's default model, as before)


BLUE, WHITE, GREY, BLACK = (51, 102, 152), (255, 255, 255), (232, 232, 232), (0, 0, 0)
TAB_ON = [(255, 203, 0), (255, 210, 40), (255, 220, 87)]   # Haiku's active tab (a gradient)


def haiku_screen(w=640, h=400, active=False, other_active=False, browser=False):
    """A Haiku desktop as the release boot sees it: blue, a light bulb icon (yellow, as the
    active tab is), the console's Terminal window (a tab, a menu bar, a white text area with
    lines of text), and another window to the right (the ssh-keygen one).  (w, h, rgb)."""
    px = [list(BLUE) for _ in range(w * h)]

    def box(x0, y0, x1, y1, c):
        for y in range(y0, y1):
            for x in range(x0, x1):
                px[y * w + x] = list(c[(x - x0) % len(c)] if isinstance(c, list) else c)
    box(100, 4, 112, 20, (255, 246, 179))            # the light bulb
    box(104, 8, 108, 16, (255, 200, 0))
    box(10, 4, 90, 18, TAB_ON if active else GREY)   # the Terminal's tab
    box(40, 8, 70, 14, BLACK)                        # its title
    box(10, 18, 260, 220, GREY)                      # its frame and menu bar
    box(14, 34, 256, 216, WHITE)                     # its text area
    for y in range(38, 120, 12):                     # the menu's lines
        box(18, y, 160, y + 8, BLACK)
    box(400, 4, 480, 18, TAB_ON if other_active else GREY)   # the other window
    box(400, 18, 600, 90, GREY)
    if browser:   # an active browser over it: its tab, menu, tab bar and toolbars, its page
        box(10, 4, 120, 18, TAB_ON)
        box(10, 18, 300, 230, GREY)
        box(14, 110, 296, 226, WHITE)
    return w, h, bytes(v for p in px for v in p)


class Focus(unittest.TestCase):
    """Haiku's console is a Terminal window on a desktop: the keys reach it only while it is
    the active window (its tab yellow), and Haiku's first boot (the ssh-keygen window) leaves
    no window active, so the keys went to the desktop, which opened the Be Book in WebPositive
    (rescuegrind1.md §15.5).  The release boot clicks the console's text area and types only
    once the screen shows its tab active."""

    def test_the_console_area_is_the_terminals_text_area(self):
        w, h, rgb = haiku_screen()
        x0, y0, x1, y1, cx, cy = l1.console_area(w, h, rgb)
        self.assertTrue(14 <= x0 <= 24 and 248 <= x1 <= 256 and 34 <= y0 <= 48 and 208 <= y1 <= 216, (x0, y0, x1, y1))
        self.assertTrue(x0 <= cx < x1 and y0 <= cy < y1)
        i = (cy * w + cx) * 3
        self.assertEqual(rgb[i:i + 3], bytes(WHITE))   # the click lands on the text area's own white
        self.assertIsNone(l1.console_area(w, h, bytes(BLUE) * (w * h)))   # no window: no area

    def test_the_active_tab_and_whose_it_is(self):
        w, h, rgb = haiku_screen()
        area = l1.console_area(w, h, rgb)
        self.assertIsNone(l1.active_tab(w, h, rgb))   # the light bulb is no tab
        self.assertFalse(l1.console_focused(area, None, h))
        w, h, rgb = haiku_screen(active=True)
        tab = l1.active_tab(w, h, rgb)
        self.assertTrue(tab and tab[0] <= 12 and tab[2] >= 88 and tab[3] <= 18, tab)
        self.assertTrue(l1.console_focused(area, tab, h))
        w, h, rgb = haiku_screen(other_active=True)   # another window is the active one
        self.assertFalse(l1.console_focused(area, l1.active_tab(w, h, rgb), h))
        w, h, rgb = haiku_screen(browser=True)   # a browser's page is far below its tab
        area = l1.console_area(w, h, rgb)
        self.assertGreaterEqual(area[1], 110)
        self.assertFalse(l1.console_focused(area, l1.active_tab(w, h, rgb), h))

    def test_click_is_absolute(self):
        sent = []
        l1.click(lambda s, c, a: sent.append((c, a)), "/s", 0, 399, 640, 400)
        self.assertEqual([c for c, _ in sent], ["input-send-event"] * len(sent))
        ev = [e for _, a in sent for e in a["events"]]
        self.assertIn({"type": "abs", "data": {"axis": "x", "value": 0}}, ev)
        self.assertIn({"type": "abs", "data": {"axis": "y", "value": 0x7fff}}, ev)
        btn = [e["data"]["down"] for e in ev if e["type"] == "btn"]
        self.assertEqual(btn, [True, False])
        self.assertTrue(all(e["data"]["button"] == "left" for e in ev if e["type"] == "btn"))
        self.assertLess(ev.index({"type": "abs", "data": {"axis": "y", "value": 0x7fff}}),
                        [e["type"] for e in ev].index("btn"))   # moved, then pressed

    def test_focus_console_clicks_until_the_tab_is_active(self):
        shots = [haiku_screen(), haiku_screen(active=True)]
        sent, names = [], []

        def shot(name):
            names.append(name)
            return shots.pop(0)
        ok, why = l1.focus_console(lambda s, c, a: sent.append(c), "/s", shot, pause=0)
        self.assertTrue(ok, why)
        self.assertIn("1 click", why)
        self.assertTrue(sent and set(sent) == {"input-send-event"})
        # already active: no click
        sent.clear()
        ok, why = l1.focus_console(lambda s, c, a: sent.append(c), "/s", lambda n: haiku_screen(active=True), pause=0)
        self.assertTrue(ok)
        self.assertEqual(sent, [])
        # never active: False after the tries, each a click; no window: no click at all
        ok, why = l1.focus_console(lambda s, c, a: sent.append(c), "/s", lambda n: haiku_screen(), tries=3, pause=0)
        self.assertFalse(ok)
        self.assertIn("3 click", why)
        n = len(sent)
        ok, why = l1.focus_console(lambda s, c, a: sent.append(c), "/s", lambda n: (8, 8, bytes(BLUE) * 64), pause=0)
        self.assertFalse(ok)
        self.assertEqual(len(sent), n)

    def test_only_haiku_gets_a_pointer(self):
        # The click needs an absolute pointer: a USB tablet on boot-test.py's own controller
        # (id usb), for Haiku only; the other platforms' screens are text consoles.
        for p in l1.PLATS:
            args = l1.release_pointer(p)
            if p in l1.FOCUS_CLICK:
                self.assertEqual(args, ["-device", "usb-tablet,bus=usb.0"])
                self.assertIn("qemu-xhci,id=usb", real_cmd(p))
            else:
                self.assertEqual(args, [])
        self.assertEqual(l1.FOCUS_CLICK, {"haiku"})


FAKE_BOOT_TEST = r'''
import re
MACHINE = {"dragonfly": "pc", "illumos": "pc"}
USB_CONTROLLER = {"dragonfly": "usb-ehci", "freebsd": "usb-ehci"}
LIVE_USER = "u"
POWEROFF = {}
FAILURE = re.compile(rb"Kernel panic|(?:^|\] )panic: ", re.M)
MENU = re.compile(rb"Choose \[1-[456]\]: ")


def qemu_command(img, platform, mode, media, tmp, arch="amd64", other=None, patches=()):
    return ["qemu-system-x86_64", "-enable-kvm", "-cpu", "host", "-smp", "2", "-m", "4096", "-display", "none",
            "-serial", "stdio", "-monitor", "none", "-device", USB_CONTROLLER.get(platform, "qemu-xhci") + ",id=usb",
            "-drive", "if=none,id=stick,format=qcow2,file=x", "-device", "usb-storage,bus=usb.0,drive=stick,bootindex=1",
            "-machine", MACHINE.get(platform, "q35")]


def run(img, platform, mode, media, log_path, timeout, user, manifest=None, arch="amd64", zoo=None, **kw):
    """A stand-in boot: the floor is 700 MiB; the checks typed from the harness's checks.sh."""
    import os
    cmd = qemu_command(img, platform, mode, media, "/nonexistent")
    m, n = int(cmd[cmd.index("-m") + 1]), cmd[cmd.index("-smp") + 1]
    here = os.path.dirname(os.path.abspath(__file__))
    with open(log_path, "wb") as f:
        f.write(("QEMU " + " ".join(cmd) + "\n").encode())
        if m < 700:
            f.write(b"[    1.0] Kernel panic - not syncing: Out of memory and no killable processes...\n")
            print(f"{mode}: boot FAILED (see {log_path})")
            return False
        with open(os.path.join(here, platform, "checks.sh")) as c:
            typed = c.read()
        assert "check l1-hw" in typed and "check l1-kernel-log" in typed
        f.write(f"BKO-CHECK kernel ok Linux\nBKO-CHECK l1-hw ok {n} cpus, {m} MiB\n"
                "BKO-CHECK l1-kernel-log ok clean\n".encode())
    print(f"{mode} (usb): reached login in 9 s")
    if zoo:
        print("ro-boot-zoo: ok")
    return True
'''

FAKE_VM_STORE = '''#!/bin/sh
# vm-store ensure ro-boot-zoo@VID: prints the folder
d=$RG_TEST_ZOO
mkdir -p "$d" && touch "$d/zoo.qcow2" "$d/usbzoo.qcow2"
echo "{\\"version\\": \\"${2#ro-boot-zoo@}\\"}" >"$d/.vm-store.json"
echo "$d"
'''


@unittest.skipUnless(HAVE_QEMU_IMG, "qemu-img (the blank disk)")
class Run(test_rg.Base):
    """The whole `rg l1`, in-process, with a stand-in cmp-run.sh, boot-test.py and vm-store."""

    def setUp(self):
        super().setUp()
        st = os.path.join(self.tree, "stick")
        write(os.path.join(st, "boot-test.py"), FAKE_BOOT_TEST)
        write(os.path.join(st, "linux", "checks.sh"), "# checks\ncheck kernel 'uname -s'\n")
        shutil.copy(os.path.join(REPO, "stick", "ro-boot-zoo.pin"), st)
        write(os.path.join(self.tree, "testvm", "vm-store"), FAKE_VM_STORE, 0o755)
        self.saved = dict(os.environ)
        os.environ.update(self.env, RG_TEST_RESERVE=os.path.join(self.t, "res"), RG_TEST_ZOO=os.path.join(self.t, "zoo"))

    def tearDown(self):
        os.environ.clear()
        os.environ.update(self.saved)
        super().tearDown()

    def grind_linux(self, w):
        d = os.path.join(w.images, "linux")
        for k, sub in (("release", ""), ("test", "test")):
            img = os.path.join(d, sub, "backotter-live-linux-x-amd64.img")
            write(img, f"{k} image")
            write(os.path.join(d, sub, "SHA256SUMS"), f"{rg.sha256_file(img)}  {os.path.basename(img)}\n")
        write(os.path.join(d, "done.exit"), "0\n")

    @unittest.skipUnless(test_rg.LINUX, "rm --one-file-system: GNU rm only (rg's builds run on the Linux hosts)")
    def test_profiles_floor_and_the_bad_profile(self):
        w = self.init()
        self.grind_linux(w)
        before = rg.real_state(w.real_images, hash_plats=rg.PLATS)
        said = []
        plan = rg.l1_plan(w, "linux", "r1", "floor,profiles", profiles="p02,p05,p15,bad-ram", width=3)
        self.assertEqual(plan["mem_gib"], 16.5)   # p15's 16 GiB guest and 0.5
        rc = rg.do_l1(w, plan, out=said.append)
        text = "\n".join(said)
        self.assertEqual(rc, 0, text)
        with open(os.path.join(self.t, "res")) as f:
            d, m, tag = f.read().split()
        self.assertEqual((m, tag), ("16.5", "WEAR_TAG=rg1:r1:l1.linux"))
        with open(os.path.join(plan["out"], "results.json")) as f:
            res = json.load(f)
        self.assertEqual(res["floor"]["floor_mib"], 704)
        self.assertEqual([r["hw"]["ram_mib"] for r in res["floor_boots"]].count(2048), 1)   # (booted once)
        self.assertEqual(res["floor_used"], 704)
        self.assertEqual({k: v["outcome"] for k, v in res["profiles"].items()},
                         {"p02": "PASS", "p05": "PASS", "p15": "PASS", "bad-ram": "XFAIL"})
        self.assertEqual(res["profiles"]["p05"]["hw"]["ram_mib"], 960)   # floor+256
        self.assertIn("l1 linux bad-ram (bios, 96 MiB, 2 cpus, q35, stick on xhci, extra none, vga std): FAIL: "
                      "boot FAILED: [    1.0] Kernel panic - not syncing: Out of memory", text)
        self.assertIn("l1 linux p15 (uefi, 16384 MiB, 16 cpus, pc, stick on nvme, extra blank, vga none): PASS", text)
        with open(os.path.join(plan["out"], "p15", "serial.log")) as f:
            q = f.read()
        self.assertIn("nvme,drive=stick,serial=BKOSTICK,bootindex=1", q)
        self.assertIn("-smp 16 -m 16384", q)
        self.assertFalse(os.listdir(self.ram))
        self.assertEqual(rg.diff_state(before, rg.real_state(w.real_images, hash_plats=rg.PLATS)), [])
        with open(os.path.join(w.out, "l1.jsonl")) as f:
            rec = json.loads(f.readlines()[-1])
        self.assertEqual((rec["verdict"], rec["floor"], rec["profiles"]["bad-ram"]), ("PASS", 704, "XFAIL"))
        with self.assertRaisesRegex(rg.Refused, "name another --run"):
            rg.do_l1(w, rg.l1_plan(w, "linux", "r1", "profiles", profiles="p02"), out=said.append)

    def test_a_failing_profile_fails_the_run_and_unsupported_is_skipped(self):
        w = self.init()
        self.grind_linux(w)
        tsv = os.path.join(self.t, "p.tsv")
        write(tsv, "profile\tlow\tuefi\t512\t2\tdefault\tdefault\tnone\tstd\tpass\tall\n"
                   "profile\tq\tuefi\t1024\t2\tq35\tsata\tnone\tstd\tpass\tall\n"
                   "unsupported\tlinux\tbus=sata\tno AHCI driver (a stand-in)\n")
        plan = rg.l1_plan(w, "linux", "r2", "profiles", floor_mib=600)
        i = plan["argv"].index("--profiles")
        plan["argv"][i:i + 2] = ["--profiles", "all", "--profiles-tsv", tsv]
        said = []
        self.assertEqual(rg.do_l1(w, plan, out=said.append), 1)
        text = "\n".join(said)
        self.assertIn("l1 linux low (uefi, 512 MiB, 2 cpus, q35, stick on xhci, extra none, vga std): FAIL: boot FAILED", text)
        self.assertIn("l1 linux q (uefi, 1024 MiB, 2 cpus, q35, stick on sata, extra none, vga std): UNSUPPORTED: "
                      "no AHCI driver (a stand-in)", text)
        self.assertIn("l1 linux: FAIL", text)

    def test_rejudge(self):
        w = self.init()
        self.grind_linux(w)
        plan = rg.l1_plan(w, "linux", "r4", "profiles", profiles="p02,bad-ram", floor_mib=600)
        self.assertEqual(rg.do_l1(w, plan, out=lambda s: None), 0)
        # a judge that changed its mind: the record says FAIL; rejudged, it is the PASS it is
        res_p = os.path.join(plan["out"], "results.json")
        with open(res_p) as f:
            res = json.load(f)
        res["profiles"]["p02"].update(verdict="FAIL", outcome="FAIL", why="old judge")
        res["verdict"] = "FAIL"
        with open(res_p, "w") as f:
            json.dump(res, f)
        r = subprocess.run([sys.executable, "-B", L1, "rejudge", plan["out"], "--tree", self.tree],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("p02: FAIL -> PASS", r.stdout)
        with open(res_p) as f:
            self.assertEqual(json.load(f)["profiles"]["bad-ram"]["outcome"], "XFAIL")
        self.assertTrue(os.path.isfile(os.path.join(plan["out"], "results.orig.json")))
        # a FAIL that profiles.tsv now calls unsupported is UNSUPPORTED once rejudged
        res["profiles"]["p02"]["dir"] = "p02"
        with open(os.path.join(plan["out"], "p02", "boot.out"), "a") as f:
            f.write("ro-boot-zoo: FAIL p1 (x) 1 blocks\n")
        tsv = os.path.join(self.t, "u.tsv")
        write(tsv, "unsupported\tlinux\tbus=xhci,vga=none\ta stand-in cause\n")
        r = subprocess.run([sys.executable, "-B", L1, "rejudge", plan["out"], "--tree", self.tree, "--profiles-tsv", tsv],
                           capture_output=True, text=True, timeout=60)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("p02: PASS -> UNSUPPORTED", r.stdout)

    def test_dry_run_and_refusals(self):
        w = self.init()
        self.grind_linux(w)
        said = []
        plan = rg.l1_plan(w, "linux", "r3", "release,modes", width=2)
        self.assertEqual(rg.do_l1(w, plan, dry=True, out=said.append), 0)
        self.assertFalse(os.path.exists(plan["out"]))
        self.assertIn("--release-img", plan["argv"])
        self.assertEqual(plan["mem_gib"], 9)
        with self.assertRaisesRegex(rg.Refused, "Linux's"):
            rg.l1_plan(w, "haiku", "r3", "modes")
        with self.assertRaisesRegex(rg.Refused, "--parts"):
            rg.l1_plan(w, "linux", "r3", "everything")


if __name__ == "__main__":
    unittest.main()
