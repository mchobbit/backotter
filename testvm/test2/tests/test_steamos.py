"""SteamOS 3's guest tools (docs/design/steamos.md, S5): in-guest.sh's Linux.steamos under stubs
(updates start from slot B), vm-update's steamos_check, pkgset.sh's and fingerprint.py's steamos
kind, the boot records' rule (steamos/confs.py), K-steamos with check-image.sh's and
check-after.sh's blocks, and compare.py's SteamOS tree.  No VM, no ssh and no host."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

TESTS = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS))
sys.path.insert(0, str(TESTS.parent))

import test_guest_judge as TJ  # noqa: E402
import test_vm_update as TV  # noqa: E402

J, VU, FP, TESTVM = TJ.J, TV.VU, TV.FP, TV.TESTVM
GNU_SED = "GNU" in subprocess.run(["sed", "--version"], capture_output=True, text=True).stdout
OSREL = 'NAME="SteamOS"\nID=steamos\nID_LIKE=arch\nVERSION_ID=%s\nVARIANT_ID=%s\nBUILD_ID=%s\n'
GRUB = ("search --part-uuid x\n"
        "\tsteamenv_boot\tlinux /boot/vmlinuz-linux-neptune-72 console=tty1 quiet%s\n"
        "\tinitrd\t/boot/initramfs-linux-neptune-72.img\n")


def load_confs():
    import importlib.util
    spec = importlib.util.spec_from_file_location("steamos_confs_under_test", TESTVM / "steamos" / "confs.py")
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


def load_compare():
    import importlib.util
    with mock.patch.object(sys, "argv", ["compare.py"]):
        spec = importlib.util.spec_from_file_location("compare_under_steamos_test", TESTVM / "compare" / "compare.py")
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
    return m


class Tmp(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="t2-steamos-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

    def put(self, rel, text=""):
        p = self.tmp / "root" / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        return p

    def stub(self, name, body):
        d = self.tmp / "bin"
        d.mkdir(exist_ok=True)
        p = d / name
        p.write_text("#!/bin/sh\n" + body + "\n")
        p.chmod(0o755)

    def sh(self, code):
        env = dict(os.environ, PATH=f"{self.tmp}/bin:{os.environ['PATH']}")
        return subprocess.run(["sh", "-c", code], capture_output=True, text=True, env=env)


class TestConfs(unittest.TestCase):
    """steamcl's rule, case for case holt/src/steamos.rs's confs_and_selection."""

    def sel(self, a, b):
        C = load_confs()
        return C.selected({"A": C.parse(a), "B": C.parse(b)})

    def test_the_rule(self):
        a = "boot-requested-at: 20261101120000\nboot-other: 0\nimage-invalid: 0\ntitle: A\n"
        b = "boot-requested-at: 20261120080000\nboot-other: 0\nimage-invalid: 0\n"
        self.assertEqual(self.sel(a, b), "B")
        self.assertEqual(self.sel(a, b.replace("boot-other: 0", "boot-other: 1")), "A")
        self.assertEqual(self.sel(a, b.replace("image-invalid: 0", "image-invalid: 1")), "A")
        self.assertEqual(self.sel("", ""), "B")                      # a fresh install
        self.assertEqual(self.sel("boot-requested-at: 5\n", "boot-requested-at: 5\n"), "B")
        # every one skipped: the last walked, the oldest
        self.assertEqual(self.sel(a.replace("boot-other: 0", "boot-other: 1"),
                                  b.replace("boot-other: 0", "boot-other: 1")), "A")
        # the guest's own records (2026-12-03): A has the newest stamp and boot-other
        self.assertEqual(self.sel("boot-requested-at: 20261203081111\nboot-other: 1\n",
                                  "boot-requested-at: 20261203081052\nboot-other: 0\n"), "B")

    def test_the_script(self):
        d = tempfile.mkdtemp(prefix="t2-steamos-")
        self.addCleanup(shutil.rmtree, d, True)
        run = lambda: subprocess.run([sys.executable, "-I", str(TESTVM / "steamos/confs.py"), "selected", d],
                                     capture_output=True, text=True)
        Path(d, "A.conf").write_text("boot-requested-at: 2\n")
        r = run()
        self.assertEqual((r.returncode, r.stdout), (1, ""))
        self.assertIn("no boot record of slot B", r.stderr)
        Path(d, "B.conf").write_text("boot-requested-at: 1\n")
        Path(d, "dev.conf").write_bytes(b"\0" * 64)                   # 3.9.5's, all zeros
        self.assertEqual(run().stdout, "A\n")


class TestTools(unittest.TestCase):
    def test_before_pacman(self):
        t = (TESTVM / "update/in-guest.sh").read_text()
        self.assertLess(t.index("# t2-section: Linux.steamos"), t.index("# t2-section: Linux.common"))
        p = (TESTVM / "update/pkgset.sh").read_text()
        self.assertLess(p.index('echo "base pm steamos"'), p.index('echo "base pm pacman"'))

    def test_never_pacman_nor_a_writable_root(self):
        sec = TV.TestInGuest().sections()["Linux.steamos"]
        code = "\n".join(l for l in sec.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotRegex(code, r"\bpacman\b|readonly|devmode|custom-update")

    def test_vm_mount_and_vm_chroot_parse(self):
        for f in ("vm-mount", "vm-chroot"):
            r = subprocess.run(["bash", "-n", str(TESTVM / f)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


@unittest.skipUnless(GNU_SED, "in-guest.sh runs on the guest's GNU sed")
class TestInGuest(Tmp):
    def guest(self, slot="B", build="20261023.100", check=(7, "No update available"), update=(0, "20261201.100-3.9.6"),
              console=" console=ttyS0,115200", mark=None, selected=None, other_console="", cfg=GRUB):
        self.put("etc/os-release", OSREL % ("3.9.5", "steamdeck", build))
        self.put("usr/lib/steamos-atomupd/client.conf")
        self.put("efi/EFI/steamos/grub.cfg", cfg % console if "%s" in cfg else cfg)
        self.put("esp/SteamOS/conf/A.conf")
        mark = slot.lower() if mark is None else mark
        if mark:
            self.put("etc/bko-slot", mark + "\n")
        (self.tmp / "root/run/steamos-atomupd").mkdir(parents=True, exist_ok=True)
        self.put("selected", (selected or slot) + "\n")
        self.put("new-grub", GRUB % other_console)
        r = self.tmp / "root"
        self.stub("uname", "echo Linux")
        self.stub("sleep", "true")
        self.stub("holo-bootconf", f"""case $1 in
            this-image) echo {slot} ;; selected-image) cat {r}/selected ;;
            set-mode) echo "$*" >>{r}/calls; echo {"B" if slot == "A" else "A"} >{r}/selected ;; esac""")
        crc, cout = check
        other = "A" if slot == "B" else "B"
        urc, uout = update
        self.stub("steamos-update", f"""if [ "$1" = check ]; then echo check >>{r}/calls; echo '{cout}'; exit {crc}; fi
            echo update >>{r}/calls
            printf ' 1.00%%  02s\\r\\033[K 99.96%%  00s\\r\\033[K100.00%%  \\nUpdate completed\\nApplied an update\\n'
            [ {urc} -ne 0 ] || {{ echo '{uout}' >{r}/run/steamos-atomupd/reboot_for_update; echo {other} >{r}/selected; }}
            exit {urc}""")
        self.stub("mount", f'mkdir -p "$2/EFI/steamos"; cp {r}/new-grub "$2/EFI/steamos/grub.cfg"; echo "$2" >{r}/mounted')
        self.stub("umount", f'cp "$1/EFI/steamos/grub.cfg" {r}/new-grub-after')
        self.stub("journalctl", "echo journal")
        t = (TESTVM / "update/in-guest.sh").read_text()
        head = t[:t.index("\nif [ -e /etc/NIXOS ]")]
        head = re.sub(r"^PATH=.*$", "", head, flags=re.M)
        a = t.index("# t2-section: Linux.steamos")
        sec = t[a:t.index("\nfi\n", a) + 4]
        for p in ("/etc/os-release", "/etc/bko-slot", "/usr/lib/steamos-atomupd", "/run/steamos-atomupd", "/run/bko-update.log",
                  "/efi/", "/esp/", "/dev/disk/"):
            sec = re.sub(r"(?<![\w/])" + re.escape(p), str(r) + p, sec)
        res = self.sh(head + sec + "\necho FELL-THROUGH\n")
        calls = (r / "calls").read_text().split("\n") if (r / "calls").exists() else []
        return res.returncode, res.stdout + res.stderr, [c for c in calls if c]

    def test_nothing_newer(self):
        for slot in "AB":
            rc, out, calls = self.guest(slot=slot)
            self.assertEqual(rc, 0, out)
            self.assertIn(f"in-guest: steamos: expect {slot} 20261023.100\n", out)
            self.assertEqual(VU.parse_steps(out), [])
            self.assertEqual(calls, ["check"])
            (self.tmp / "root/calls").unlink()

    def test_from_b_writes_a(self):
        rc, out, calls = self.guest(check=(0, "Update available\n20261201.100"))
        self.assertEqual(rc, 0, out)
        self.assertEqual(calls, ["check", "update"])
        self.assertEqual(VU.STEAMOS_EXPECT.search(out).groups(), ("A", "20261201.100"))
        steps = VU.parse_steps(out)
        self.assertEqual(steps, ["SteamOS: slot A rewritten with 20261201.100; slot B is 20261023.100"])
        self.assertEqual(J.STEAMOS_STEP.match(steps[0]).groups(), ("A", "20261201.100"))
        self.assertIn("console=ttyS0,115200", (self.tmp / "root/new-grub-after").read_text())
        self.assertNotIn("%", out)                                     # no progress frames
        self.assertIn("Update completed\n", out)

    def test_from_a_boots_b_first(self):
        """Updates start from slot B: from A one would rewrite B."""
        rc, out, calls = self.guest(slot="A", build="20260707.10", check=(0, "20261023.100"))
        self.assertEqual(rc, 4, out)
        self.assertEqual(calls, ["check", "set-mode reboot-other"])
        self.assertTrue(VU.REBOOT_FIRST.search(out))
        self.assertIsNone(VU.STEAMOS_EXPECT.search(out))
        self.assertEqual(VU.parse_steps(out), ["SteamOS: slot B selected, to update from"])

    def test_the_seed_lost(self):
        rc, out, _ = self.guest(slot="A", console="", mark="")
        self.assertEqual(rc, 0, out)
        self.assertEqual(VU.parse_steps(out.replace(str(self.tmp / "root"), "")), ["SteamOS: slot A's grub.cfg: the serial console", "SteamOS: slot A's /etc/bko-slot"])
        self.assertEqual((self.tmp / "root/etc/bko-slot").read_text(), "a\n")
        cfg = (self.tmp / "root/efi/EFI/steamos/grub.cfg").read_text()
        self.assertEqual([("ttyS0" in l) for l in cfg.splitlines()], [False, True, False])

    def test_failures(self):
        rc, out, calls = self.guest(check=(1, "Failed to check for updates"))
        self.assertEqual((rc, len(calls)), (1, 11), out)
        self.assertIn("in-guest: a download failed: steamos-update check again in 60 s (1 of 10): Failed to check", out)
        rc, out, _ = self.guest(check=(0, "20261201.100"), update=(1, "x"))
        self.assertEqual(rc, 1)
        self.assertIn("in-guest: steamos-update failed (1)", out)
        self.put("run/steamos-atomupd/reboot_for_update", "x")
        rc, out, _ = self.guest()
        self.assertEqual(rc, 1)
        self.assertIn("already waits for a reboot", out)
        (self.tmp / "root/run/steamos-atomupd/reboot_for_update").unlink()
        rc, out, _ = self.guest(cfg="nothing here\n")
        self.assertEqual(rc, 1)
        self.assertIn("no kernel line", out)

    def test_an_update_that_names_no_build(self):
        rc, out, _ = self.guest(check=(0, "20261201.100"), update=(0, "what"))
        self.assertEqual(rc, 1)
        self.assertIn("wrote no reboot_for_update", out)


class TestCheck(unittest.TestCase):
    GOOD = "slot=A\nselected=A\nbuild=20261201.100\nattempts=0\nboot=good\n"

    def check(self, answers, seed="seed=ok\n"):
        calls = []

        class VM:
            def ssh(_, script, timeout, log=True):
                if script == VU.STEAMOS_STATE:
                    a = answers.pop(0) if len(answers) > 1 else answers[0]
                elif script == VU.STEAMOS_SEED:
                    a = seed
                else:
                    a = ""
                calls.append(script)
                return subprocess.CompletedProcess([], 0, a, "")
        res, g = {}, types.SimpleNamespace(note=lambda m: None, log=types.SimpleNamespace(name="update.log"))
        with mock.patch.object(VU, "stopping", TV.TestSnapcoreSettle.Stop()):
            VU.steamos_check(VM(), g, "A", "20261201.100", res)
        return res, calls

    def test_good(self):
        res, calls = self.check(["", self.GOOD.replace("attempts=0", "attempts=1").replace("boot=good\n", ""), self.GOOD],
                                seed="console=added\nmark=added\nseed=ok\n")
        self.assertEqual(res["steamos"]["added"], ["console=added", "mark=added"])
        self.assertEqual(calls[-1], VU.STEAMOS_SEED)

    def test_the_wrong_slot_or_build(self):
        for a, b in (("slot=A", "slot=B"), ("build=20261201.100", "build=20261023.100")):
            with self.assertRaises(VU.Failed):
                self.check([self.GOOD.replace(a, b)])

    def test_never_good(self):
        for a, b in (("attempts=0", "attempts=1"), ("boot=good\n", ""), ("selected=A", "selected=B")):
            with mock.patch.object(VU, "STEAMOS_BOOT_TIMEOUT", 0), self.assertRaises(VU.Failed):
                self.check([self.GOOD.replace(a, b)])

    def test_the_seed_must_take(self):
        with self.assertRaises(VU.Failed):
            self.check([self.GOOD], seed="console=added\n")

    def test_scripts_parse(self):
        for s in (VU.STEAMOS_STATE, VU.STEAMOS_SEED):
            r = subprocess.run(["sh", "-n"], input=s, capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr)


class TestListing(Tmp):
    def listing(self, slot="B", other="VERSION_ID=3.8.14\nVARIANT_ID=steamdeck-oobe\nBUILD_ID=20260707.10\n", unshare=None):
        root = self.tmp / "root"
        self.put("etc/os-release", OSREL % ("3.9.5", "steamdeck", "20261023.100"))
        self.put("usr/lib/steamos-atomupd/client.conf")
        self.stub("uname", "echo Linux")
        self.stub("pacman", "echo 'linux-neptune-72 7.2.7.valve2-2'; echo 'grub 2:2.14-1.6'; echo 'e2fsprogs 1.47.3-1'")
        self.stub("holo-bootconf", f"echo {slot}")
        self.stub("unshare", unshare if unshare is not None else f"cat <<'EOF'\n{other}EOF")
        t = (TESTVM / "update/pkgset.sh").read_text()
        t = re.sub(r"^PATH=.*$", "", t, count=1, flags=re.M)
        t = t.replace("/usr/lib/steamos-atomupd", f"{root}/usr/lib/steamos-atomupd").replace("/etc/os-release", f"{root}/etc/os-release")
        return self.sh(t).stdout

    def test_both_slots(self):
        out = self.listing()
        self.assertEqual(out.splitlines(), [
            "base pm steamos", "pkg linux-neptune-72 7.2.7.valve2-2", "pkg grub 2:2.14-1.6", "pkg e2fsprogs 1.47.3-1",
            "base steamos-booted B", "base steamos-A 3.8.14/20260707.10/steamdeck-oobe", "base steamos-B 3.9.5/20261023.100/steamdeck"])
        self.assertIn("base steamos-A 3.9.5/20261023.100/steamdeck\n", self.listing(slot="A"))
        self.assertIsNotNone(VU.listing_lines(out))

    def test_not_whole(self):
        self.assertEqual(self.listing(unshare="exit 1").splitlines()[-1], "unknown slot A's rootfs can't be read")
        self.assertEqual(self.listing(other="ID=steamos\n").splitlines()[-1], "unknown no BUILD_ID in slot A's os-release")
        self.assertEqual(self.listing(slot="dev").splitlines()[-1], "unknown bootconf this-image says 'dev'")

    def test_fingerprint(self):
        dump = {"os": {"kernel_release": "7.2.7-valve2-2-neptune-72-g31504582a073"}, "storage": {}}
        ls = FP.parse_pkgset(self.listing())
        f = FP.read_facts(dump, ls)
        self.assertEqual(f["os_kind"], "steamos")
        self.assertEqual(f["boot"]["steamos-A"], "3.8.14/20260707.10/steamdeck-oobe")
        self.assertEqual(f["boot"]["steamos-B"], "3.9.5/20261023.100/steamdeck")
        self.assertEqual(f["boot"]["steamos-booted"], "B")
        self.assertEqual((f["kernel_line"], f["boot"]["grub"], f["fixture"]["e2fsprogs"]), ("7.2", "2:2.14-1.6", "1.47.3-1"))
        before = FP.holt_digest(dict(f, layout="x"))
        g = FP.read_facts(dump, FP.parse_pkgset(self.listing(other="VERSION_ID=3.9.6\nBUILD_ID=20261201.100\n")))
        self.assertNotEqual(before, FP.holt_digest(dict(g, layout="x")))    # the other slot's build alone
        ls = FP.parse_pkgset("base pm steamos\npkg grub 1\npkg e2fsprogs 1\n")
        with self.assertRaises(FP.NoFingerprint):
            FP.read_facts(dump, ls)


class TestJudge(Tmp):
    IMG = "B vmlinuz-linux-neptune-72\nA vmlinuz-linux-neptune-616"

    def img(self, listing, **kw):
        c = TJ.checks(kernel="K-steamos")
        c.update(kw)
        return J.judge_image(TJ.sec(("cmd kernels", listing)), c, TJ.POLICY, 1)["image:kernels"]

    def test_image(self):
        ok = self.img(self.IMG)
        self.assertEqual((ok.v, ok.why), ("PASS", "2 kernels in 2 slots"))
        self.assertEqual(self.img(self.IMG.split("\n")[0]).lines, [J.STEAMOS_SLOTS])
        self.assertEqual(self.img(self.IMG + " no-initrd").lines, [J.STEAMOS_NO_INITRD])
        self.assertEqual(self.img("B vmlinuz-x\nA none").lines, ["no kernel in slot A's /boot"])
        self.assertEqual(self.img(self.IMG + "\nA vmlinuz-y").lines, ["more kernels than the updater keeps"])
        self.assertEqual(self.img("").v, "FAIL")

    def test_after(self):
        k = "7.2.7-valve2-2-neptune-72-g31504582a073"
        body = f"running {k}\ninstalled {k}\nbooted B\nselected B\nbuild 20261023.100"
        at = lambda b, steps=None: J.newest_kernel_lines(b.splitlines(), "K-steamos", steps=steps)
        self.assertEqual(at(body), [])
        self.assertEqual(at(body.replace("selected B", "selected A")), [J.STEAMOS_NOT_SELECTED])
        self.assertEqual(at(body.replace(f"installed {k}", "installed 6.16")), [J.NO_MODULES])
        self.assertEqual(at(body.replace("\nselected B", "")), ["kernel unverified: no booted or selected slot, or no build"])
        step = ["SteamOS: slot A rewritten with 20261201.100; slot B is 20261023.100"]
        self.assertEqual(at(body, step), [J.STEAMOS_NOT_UPDATED])
        new = body.replace("booted B", "booted A").replace("selected B", "selected A").replace("20261023.100", "20261201.100")
        self.assertEqual(at(new, step), [])
        self.assertEqual(J.after_lines(TJ.sec(("cmd kernel", body)), TJ.checks(kernel="K-steamos"))["after:newest-kernel"], [])

    def block(self, script, start, end, subst):
        text = (TESTVM / "test2/guest" / script).read_text()
        b = text[text.index(start):]
        b = b[:b.index(end, len(start))].lstrip().removeprefix("el")
        for x, y in subst:
            b = b.replace(x, y)
        r = self.sh("has_rule() { return 0; }\nr=7.2.7\n" + b + "\nfi\n")
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_check_image_block(self):
        root = self.tmp / "root"
        for s, k in (("self", "72"), ("other", "616")):
            self.put(f"{s}/boot/vmlinuz-linux-neptune-{k}", "k")
            self.put(f"{s}/boot/initramfs-linux-neptune-{k}.img", "i")
        self.stub("holo-bootconf", "echo B")
        # the mount namespace, as its script's own last step sees it
        self.stub("unshare", f'exec sh -c "$8" sh {root}/other/boot "$7"')
        sub = [(" sh /boot ", f" sh {root}/self/boot ")]
        go = lambda: self.block("check-image.sh", "    if has_rule K-steamos; then", "\n    fi\n    if has_rule K-pac", sub)
        self.assertEqual(go(), ["B vmlinuz-linux-neptune-72", "A vmlinuz-linux-neptune-616"])
        self.assertEqual(self.img("\n".join(go())).v, "PASS")
        (root / "other/boot/initramfs-linux-neptune-616.img").unlink()
        self.assertEqual(go()[1], "A vmlinuz-linux-neptune-616 no-initrd")
        shutil.rmtree(root / "other/boot")
        self.assertEqual(go()[1], "A none")

    def test_check_after_block(self):
        root = self.tmp / "root"
        self.put("etc/os-release", OSREL % ("3.9.5", "steamdeck", "20261023.100"))
        self.put("modules/7.2.7/modules.dep")
        self.stub("holo-bootconf", "[ $1 = this-image ] && echo B || echo A")
        got = self.block("check-after.sh", "    elif has_rule K-steamos; then", "\n    elif ",
                         [("/usr/lib/modules", f"{root}/modules"), ("/etc/os-release", f"{root}/etc/os-release")])
        self.assertEqual(got, ["running 7.2.7", "installed 7.2.7", "booted B", "selected A", "build 20261023.100"])


class TestCompare(Tmp):
    def test_the_tree(self):
        C = load_compare()
        root = self.tmp / "root"
        self.assertFalse(C.steamos(root))
        self.put("usr/lib/steamos-atomupd/client.conf")
        self.put("efi/SteamOS/partsets/self")
        self.assertFalse(C.steamos(root))                  # the other slot isn't mounted
        self.put("var/mnt/efi/SteamOS/partsets/self")
        self.assertTrue(C.steamos(root))
        self.assertEqual(C.torture_root(root), root / "home/.steamos/offload")
        self.assertEqual(C.torture_root(self.tmp), self.tmp)

    def test_mkfs(self):
        C = load_compare()
        dump = "Filesystem features:      has_journal ext_attr casefold extent\nBlock size:  4096\nInode size:  256\n"
        with mock.patch.object(C, "out", lambda cmd: dump):
            f = {"TYPE": "ext4", "UUID": "u", "LABEL": "home"}
            cmd = C.steamos_mkfs_cmd("/dev/x", f, "/dev/y")
            self.assertEqual(cmd[-4:], ["none,has_journal,ext_attr,casefold,extent", "-E", "encoding=utf8", "/dev/y"])
        with mock.patch.object(C, "out", lambda cmd: dump.replace("casefold ", "")):
            self.assertNotIn("-E", C.steamos_mkfs_cmd("/dev/x", f, "/dev/y"))
        self.assertIsNone(C.steamos_mkfs_cmd("/dev/x", {"TYPE": "btrfs", "UUID": "u"}, "/dev/y"))


if __name__ == "__main__":
    unittest.main()
