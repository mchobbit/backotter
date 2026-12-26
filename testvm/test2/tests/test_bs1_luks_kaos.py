"""bs1-luks on KaOS (docs/design/kaos.md): lk_current_image finds the image
Limine boots (/boot/initramfs-linux.img, named after the kernel's package),
and lk_remake remakes both images Limine's entries name, by linux's pacman
hook script (or the same two dracut commands), never dracut's --kver image
nothing boots.  Fake os-release, hook, dracut and uname; no root, no VM."""

import os
import shutil
import stat
import subprocess
import tempfile
import unittest
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

# bs1-luks runs on Linux with GNU's touch -d @N (BSD's takes no @N).  On a Mac,
# Homebrew's gtouch first.
shtools.gnu_first("touch")

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes (test_bs1_luks.py says why
    # not as root).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
KVER = "6.18.9-1"


def modern_bash():
    for b in ("bash", "/usr/local/bin/bash", "/opt/homebrew/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        if out.returncode == 0 and out.stdout.strip().isdigit() and int(out.stdout.strip()) >= 4:
            return b
    return None


BASH = modern_bash()


def exe(path, text):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


@unittest.skipUnless(BASH, "needs bash 4 or newer")
class KaosImages(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-luks-kaos-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.bin = self.t / "bin"
        self.boot = self.t / "boot"
        self.mods = self.t / "lib/modules"
        self.hook = self.t / "usr/share/libalpm/scripts/dracut-install"
        self.osrel = self.t / "etc/os-release"
        self.log = self.t / "log"
        self.boot.mkdir()
        (self.mods / KVER / "kernel").mkdir(parents=True)
        self.osrel.parent.mkdir(parents=True)
        self.osrel.write_text('NAME="KaOS"\nPRETTY_NAME="KaOS"\nID=kaos\n')
        exe(self.bin / "uname", f"#!/bin/sh\necho {KVER}-none\n")
        # dracut: its arguments logged, the image (its first non-option
        # argument) written.
        exe(self.bin / "dracut", f'#!/bin/sh\necho "dracut $*" >>"{self.log}"\n'
                                 'for a; do case $a in -*) ;; *) echo new >"$a"; exit 0 ;; esac; done\n')
        self.img = self.boot / "initramfs-linux.img"
        self.fb = self.boot / "initramfs-linux-fallback.img"
        self.vmlinuz = self.boot / "vmlinuz-linux"
        for p in (self.img, self.fb, self.vmlinuz):
            p.write_text("old\n")
            os.utime(p, (1_600_000_000, 1_600_000_000))

    def sh(self, expr):
        script = (f'. "{BS1}/bs1-luks"; LK_BOOT="{self.boot}"; LK_MODULES_DIR="{self.mods}"; '
                  f'LK_KAOS_HOOK="{self.hook}"; LK_OS_RELEASE="{self.osrel}"; lk_sdbootutil() {{ return 1; }}\n{expr}')
        env = {**os.environ, "PATH": f"{self.bin}:{os.environ['PATH']}"}
        # In the temporary directory: another system's dracut branch loops over
        # this machine's /lib/modules, and the fake dracut writes its first
        # non-option argument (there, a kernel version) as a file.
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=env, timeout=60, cwd=self.t)
        return r.returncode, r.stdout + r.stderr

    def logged(self):
        return self.log.read_text() if self.log.exists() else ""

    def test_kaos_by_os_release(self):
        self.assertEqual(self.sh("lk_kaos")[0], 0)
        self.osrel.write_text('ID="kaos"\n')
        self.assertEqual(self.sh("lk_kaos")[0], 0)
        self.osrel.write_text("ID=arch\n")
        self.assertEqual(self.sh("lk_kaos")[0], 1)
        self.osrel.unlink()
        self.assertEqual(self.sh("lk_kaos")[0], 1)

    def test_current_image(self):
        self.assertEqual(self.sh("lk_current_image"), (0, f"{self.img}\n"))
        # Elsewhere (an Arch with mkinitcpio has the same name): not taken.
        self.osrel.write_text("ID=arch\n")
        self.assertEqual(self.sh("lk_current_image")[0], 1)

    def test_current_image_before_a_stray_one(self):
        # An image named after the running kernel, as lk_current_image looks
        # for first elsewhere: on KaOS, Limine's initramfs-linux.img wins.
        # The fixed candidates under LK_CUR_ROOT, a stray one planted there.
        for name in (f"initrd.img-{KVER}-none", f"initramfs-{KVER}-none.img"):
            with self.subTest(name=name):
                p = self.boot / name
                p.write_text("stray\n")
                self.osrel.write_text("ID=kaos\n")
                self.assertEqual(self.sh(f'LK_CUR_ROOT="{self.t}"; lk_current_image'), (0, f"{self.img}\n"))
                self.osrel.write_text("ID=arch\n")
                self.assertEqual(self.sh(f'LK_CUR_ROOT="{self.t}"; lk_current_image'), (0, f"{p}\n"))
                p.unlink()

    def test_remake_by_the_hook(self):
        exe(self.hook, f'#!/bin/sh\necho hook >>"{self.log}"\necho new >"{self.img}"\necho new >"{self.fb}"\n')
        for gen in ("dracut", "mkinitcpio"):
            self.log.unlink(missing_ok=True)
            rc, out = self.sh(f"lk_remake {gen}")
            self.assertEqual(rc, 0, out)
            self.assertEqual(self.logged(), "hook\n", gen)

    def test_hook_that_leaves_an_image_old(self):
        # Its first dracut failed, its last didn't: the script says 0.
        exe(self.hook, f'#!/bin/sh\nfalse\necho new >"{self.fb}"\n')
        rc, out = self.sh("lk_remake dracut")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"KaOS: {self.img} wasn't remade", out)

    def test_hook_failure(self):
        exe(self.hook, "#!/bin/sh\nexit 3\n")
        rc, out = self.sh("lk_remake dracut")
        self.assertEqual(rc, 1, out)
        self.assertEqual(self.img.read_text(), "old\n")

    def test_remake_without_the_hook(self):
        rc, out = self.sh("lk_remake dracut")
        self.assertEqual(rc, 0, out)
        self.assertEqual(self.logged(),
                         f"dracut -f --no-hostonly-cmdline {self.img} --kver {KVER}\n"
                         f"dracut -f --no-hostonly --no-hostonly-cmdline {self.fb} --kver {KVER}\n")
        self.assertEqual(self.fb.read_text(), "new\n")

    def test_without_the_hook_or_linux_s_files(self):
        # No hook, and an image or vmlinuz-linux missing: these aren't this
        # system's names, so nothing is made.
        for gone in (self.vmlinuz, self.fb, self.img):
            for p in (self.img, self.fb, self.vmlinuz):
                p.write_text("old\n")
            gone.unlink()
            self.log.unlink(missing_ok=True)
            rc, out = self.sh("lk_remake dracut")
            self.assertEqual(rc, 1, out)
            self.assertIn(f"and no {gone}", out)
            self.assertEqual(self.logged(), "")
            self.assertFalse(gone.exists())

    def test_two_kernels_without_the_hook(self):
        (self.mods / "6.17.1-1/kernel").mkdir(parents=True)
        rc, out = self.sh("lk_remake dracut")
        self.assertEqual(rc, 1, out)
        self.assertIn("2 kernels with modules", out)
        self.assertEqual(self.logged(), "")

    def test_not_kaos(self):
        # Another system's dracut branch: the hook isn't run.
        self.osrel.write_text("ID=arch\n")
        exe(self.hook, f'#!/bin/sh\necho hook >>"{self.log}"\n')
        self.sh("lk_remake dracut")
        self.assertNotIn("hook", self.logged())


if __name__ == "__main__":
    unittest.main()
