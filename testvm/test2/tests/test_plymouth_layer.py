"""The boot splash's part of the BackOtter layer (docs/design/plymouth.md, PL4): the theme
bko (stick/layer's bko.plymouth and watermark.png, and build-backotter-layer.sh's
plymouth_theme, which copies the base's spinner PNGs in), the splash guard (its timer,
service and script), and key-access's order before plymouth-quit.service.

plymouth_theme runs alone in bash on a fake root that has the file set of Ubuntu 26.10's
plymouth-theme-spinner 24.004.60+git20250831.4a3c171d-0ubuntu10.1 (dpkg-deb -c, 2026-12-20:
36 animation and 60 throbber frames, lock, entry, bullet, capslock, keyboard,
keymap-render, bgrt-fallback, a watermark.png that links to Ubuntu's logo, no
emblem-warning.png), with install(1) made to drop -o and -g.  The splash guard runs on
Linux only (it reads /proc/PID/comm), against a fake plymouthd (a copy of sleep(1)) and a
fake plymouth client, with its pid file moved to the test's own directory.  Runs with
bash 3.2 too."""

import os
import re
import shutil
import signal
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
REPO = TESTS.parent.parent.parent
STICK = REPO / "stick"
LAYER = STICK / "layer"
BUILD = STICK / "build-backotter-layer.sh"
THEME = LAYER / "usr" / "share" / "plymouth" / "themes" / "bko"
UNITS = LAYER / "etc" / "systemd" / "system"
TIMER = UNITS / "backotter-splash-guard.timer"
SERVICE = UNITS / "backotter-splash-guard.service"
KEY_ACCESS = UNITS / "backotter-key-access.service"
GUARD = LAYER / "usr" / "lib" / "backotter" / "splash-guard"
BASH = shutil.which("bash")
SH = shutil.which("sh")
SPINNER_PNGS = (["animation-%04d.png" % i for i in range(1, 37)]
                + ["throbber-%04d.png" % i for i in range(1, 61)]
                + ["bgrt-fallback.png", "bullet.png", "capslock.png", "entry.png", "keyboard.png",
                   "keymap-render.png", "lock.png"])
PNG = b"\x89PNG\r\n\x1a\n"


def function(text, name):
    m = re.search(rf"^{name}\(\) \{{.*?^\}}\n", text, re.M | re.S)
    assert m, f"no {name}()"
    return m.group(0)


def assignment(text, name):
    m = re.search(rf"^{name}=.*\n", text, re.M)
    assert m, f"no {name}="
    return m.group(0)


def ini(path):
    """{section: {key: value}} of a systemd unit or plymouth theme (last value wins)."""
    out, sec = {}, None
    for line in Path(path).read_text().splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("["):
            sec = line.strip("[]")
            out.setdefault(sec, {})
            continue
        k, _, v = line.partition("=")
        out[sec][k] = v
    return out


class Theme(unittest.TestCase):
    def test_the_theme_file_has_the_look(self):
        t = ini(THEME / "bko.plymouth")
        self.assertEqual(t["Plymouth Theme"]["ModuleName"], "two-step")
        s = t["two-step"]
        self.assertEqual(s["ImageDir"], "/usr/share/plymouth/themes/bko")
        self.assertEqual((s["BackgroundStartColor"], s["BackgroundEndColor"]), ("0x1F2937", "0x1F2937"))
        self.assertEqual((s["ProgressBarForegroundColor"], s["ProgressBarBackgroundColor"]),
                         ("0x2563EB", "0x374151"))
        self.assertTrue(s["TitleFont"].startswith("Ubuntu Light "))
        self.assertTrue(s["MonospaceFont"].startswith("Ubuntu Mono "))
        self.assertTrue(s["Font"].startswith("Ubuntu "))
        self.assertEqual(s["WatermarkVerticalAlignment"], ".40")
        self.assertEqual(s["VerticalAlignment"], ".7")
        # Design change 8: the bar clear of the title (and its percentage line under it).
        self.assertEqual(s["ProgressBarVerticalAlignment"], ".66")
        self.assertLess(float(s["ProgressBarVerticalAlignment"]), float(s["TitleVerticalAlignment"]))
        self.assertEqual(s["MessageBelowAnimation"], "true")
        for mode in ("boot-up", "shutdown", "reboot", "system-upgrade"):
            self.assertEqual(t[mode]["UseEndAnimation"], "false", mode)
        self.assertEqual(t["boot-up"]["SubTitle"], "Esc: boot messages")
        self.assertNotIn("UseProgressBar", t["boot-up"])
        u = t["system-upgrade"]
        self.assertEqual((u["Title"], u["SubTitle"]), ("Run from RAM", "Copying BackOtter into memory"))
        self.assertEqual((u["UseProgressBar"], u["ProgressBarShowPercentComplete"], u["SuppressMessages"]),
                         ("true", "true", "false"))
        self.assertEqual((t["shutdown"]["Title"], t["reboot"]["Title"]), ("Shutting down", "Restarting"))
        # No colour key for the labels exists in two-step, so none is written; nor the
        # firmware background.
        self.assertNotIn("UseFirmwareBackground", s)

    def test_the_layer_has_only_its_own_two_files_in_the_theme(self):
        self.assertEqual(sorted(p.name for p in THEME.iterdir()), ["bko.plymouth", "watermark.png"])
        self.assertFalse((THEME / "emblem-warning.png").exists())

    def test_the_watermark_is_the_art_one(self):
        self.assertEqual((THEME / "watermark.png").read_bytes(), (STICK / "art" / "watermark.png").read_bytes())
        self.assertIn('"layer/usr/share/plymouth/themes/bko/watermark.png": wm,',
                      (STICK / "art" / "make-art.py").read_text())


@unittest.skipUnless(BASH, "no bash")
class CopyPngs(unittest.TestCase):
    """build-backotter-layer.sh's plymouth_theme on a fake root."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-pl4-theme-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.root = self.t / "root"
        self.src = self.root / "usr/share/plymouth/themes/spinner"
        self.dst = self.root / "usr/share/plymouth/themes/bko"
        self.src.mkdir(parents=True)
        self.dst.mkdir(parents=True)
        for n in SPINNER_PNGS:
            (self.src / n).write_bytes(PNG + n.encode())
        (self.src / "spinner.plymouth").write_text("[Plymouth Theme]\n")
        (self.src / "throbber.svg").write_text("<svg/>\n")
        pix = self.root / "usr/share/pixmaps"
        pix.mkdir(parents=True)
        (pix / "ubuntu-logo-text-dark.png").write_bytes(PNG + b"ubuntu")
        os.symlink("../../../pixmaps/ubuntu-logo-text-dark.png", self.src / "watermark.png")
        for n in ("bko.plymouth", "watermark.png"):
            shutil.copyfile(THEME / n, self.dst / n)
        text = BUILD.read_text()
        self.script = (
            'set -euo pipefail\n'
            'die() { echo "build-backotter-layer: $*" >&2; exit 1; }\n'
            'log() { echo "$*"; }\n'
            # install(1) as the build runs it, less the owner (the test isn't root).
            'install() { local a=(); while (($#)); do case $1 in -o|-g) shift 2 ;; *) a+=("$1"); shift ;; esac; done;'
            ' command install "${a[@]}"; }\n'
            + assignment(text, "SPINNER_THEME") + assignment(text, "BKO_THEME")
            + function(text, "plymouth_theme") + f'plymouth_theme "{self.root}"\necho done\n')

    def run_it(self):
        return subprocess.run([BASH, "-c", self.script], capture_output=True, text=True)

    def test_every_spinner_png_but_the_emblem_is_copied_and_ours_win(self):
        (self.src / "emblem-warning.png").write_bytes(PNG + b"emblem")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("== Plymouth theme bko: 103 PNGs from the base's spinner theme (60 throbber frames)", r.stdout)
        self.assertTrue(r.stdout.endswith("done\n"))
        names = sorted(p.name for p in self.dst.iterdir())
        self.assertEqual(names, sorted(SPINNER_PNGS + ["bko.plymouth", "watermark.png"]))
        for n in SPINNER_PNGS:
            p = self.dst / n
            self.assertFalse(p.is_symlink(), n)
            self.assertEqual(p.read_bytes(), PNG + n.encode(), n)
            self.assertEqual(p.stat().st_mode & 0o777, 0o644, n)
        self.assertEqual((self.dst / "watermark.png").read_bytes(), (THEME / "watermark.png").read_bytes())
        self.assertEqual((self.dst / "bko.plymouth").read_bytes(), (THEME / "bko.plymouth").read_bytes())

    def test_a_relative_link_is_followed(self):
        (self.src / "lock.png").unlink()
        (self.root / "usr/share/plymouth/themes/lock-real.png").write_bytes(PNG + b"real lock")
        os.symlink("../lock-real.png", self.src / "lock.png")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.dst / "lock.png").is_symlink())
        self.assertEqual((self.dst / "lock.png").read_bytes(), PNG + b"real lock")

    def test_an_absolute_link_is_refused(self):
        (self.src / "entry.png").unlink()
        os.symlink("/usr/share/pixmaps/ubuntu-logo-text-dark.png", self.src / "entry.png")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("usr/share/plymouth/themes/spinner/entry.png is a link to "
                      "/usr/share/pixmaps/ubuntu-logo-text-dark.png", r.stderr)

    def test_a_relative_link_out_of_the_root_is_refused(self):
        (self.t / "host-lock.png").write_bytes(PNG + b"host")
        (self.src / "lock.png").unlink()
        os.symlink("../../../../../../host-lock.png", self.src / "lock.png")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("usr/share/plymouth/themes/spinner/lock.png resolves to ", r.stderr)
        self.assertIn("host-lock.png, outside the base's tree here", r.stderr)
        self.assertFalse((self.dst / "lock.png").exists())

    def test_a_spinner_directory_that_leads_out_of_the_root_is_refused(self):
        host = self.t / "host-spinner"
        self.src.rename(host)
        os.symlink(host, self.src)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("usr/share/plymouth/themes/spinner resolves to ", r.stderr)
        self.assertIn("host-spinner, outside the base's tree here", r.stderr)

    def test_a_spinner_directory_linked_inside_the_root_is_followed(self):
        inside = self.root / "usr/share/plymouth/themes/spinner-real"
        self.src.rename(inside)
        os.symlink("spinner-real", self.src)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("== Plymouth theme bko: 103 PNGs", r.stdout)

    def test_a_dangling_link_is_refused(self):
        (self.src / "bullet.png").unlink()
        os.symlink("nowhere.png", self.src / "bullet.png")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("usr/share/plymouth/themes/spinner/bullet.png is no file", r.stderr)

    def test_each_must_have_missing_fails_the_build(self):
        for n in ("lock.png", "entry.png", "bullet.png", "throbber-0001.png"):
            with self.subTest(n=n):
                for p in self.dst.iterdir():
                    if p.name not in ("bko.plymouth", "watermark.png"):
                        p.unlink()
                (self.src / n).rename(self.t / n)
                try:
                    r = self.run_it()
                finally:
                    (self.t / n).rename(self.src / n)
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn(f"usr/share/plymouth/themes/bko has no {n} (the base's "
                              "usr/share/plymouth/themes/spinner has none): two-step would show no splash",
                              r.stderr)

    def test_no_throbber_frames_fails_the_build(self):
        for p in self.src.glob("throbber-*.png"):
            p.unlink()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("has no throbber-0001.png", r.stderr)

    def test_a_base_without_plymouth_fails_the_build(self):
        shutil.rmtree(self.root / "usr/share/plymouth/themes/spinner")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("the base has no usr/share/plymouth/themes/spinner: build the slim with plymouth", r.stderr)

    def test_a_layer_without_its_theme_files_fails_the_build(self):
        (self.dst / "bko.plymouth").unlink()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn("no usr/share/plymouth/themes/bko/bko.plymouth or watermark.png", r.stderr)


class KeepBaseInitrd(unittest.TestCase):
    """build-backotter-layer.sh's keep_base_initrd on a fake upper and base (PL3's choice,
    the layer's half: the base's /boot/initrd.img shows through, the triggers' rebuild goes)."""

    KVER = "7.3.0-15-generic"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-pl-initrd-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.upper, self.base = self.t / "upper", self.t / "base"
        b = self.base / "boot"
        b.mkdir(parents=True)
        (b / f"initrd.img-{self.KVER}").write_bytes(b"base initrd")
        os.symlink(f"initrd.img-{self.KVER}", b / "initrd.img")
        os.symlink(f"initrd.img-{self.KVER}", b / "initrd.img.old")
        (b / f"vmlinuz-{self.KVER}").write_bytes(b"kernel")
        (self.upper / "etc").mkdir(parents=True)
        (self.upper / "etc" / "hostname").write_text("x\n")
        text = BUILD.read_text()
        self.script = (
            'set -euo pipefail\n'
            'die() { echo "build-backotter-layer: $*" >&2; exit 1; }\n'
            'log() { echo "$*"; }\n'
            f'KVER={self.KVER}\n'
            + function(text, "overlay_opaque")
            + function(text, "keep_base_initrd")
            + f'keep_base_initrd "{self.upper}" "{self.base}"\necho done\n')

    def run_it(self):
        return subprocess.run([BASH, "-c", self.script], capture_output=True, text=True)

    def rebuilt(self):
        b = self.upper / "boot"
        b.mkdir(exist_ok=True)
        (b / f"initrd.img-{self.KVER}").write_bytes(b"x" * 4096)
        return b

    def test_the_rebuild_and_the_empty_boot_go(self):
        self.rebuilt()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.upper / "boot").exists())
        # du -k counts allocated blocks, which a compressing filesystem shrinks.
        self.assertRegex(r.stdout, re.escape(f"== /boot: the base's initrd.img-{self.KVER}; the layer's "
                                             f"rebuild dropped: initrd.img-{self.KVER} (") + r"\d+ KB\)\n")
        self.assertTrue(r.stdout.endswith("done\n"))
        # The base is never touched, and the layer's other files stay.
        self.assertEqual((self.base / "boot" / f"initrd.img-{self.KVER}").read_bytes(), b"base initrd")
        self.assertEqual(sorted(p.name for p in (self.base / "boot").iterdir()),
                         ["initrd.img", f"initrd.img-{self.KVER}", "initrd.img.old", f"vmlinuz-{self.KVER}"])
        self.assertTrue((self.upper / "etc" / "hostname").is_file())

    def test_links_go_too_and_other_boot_files_stay(self):
        b = self.rebuilt()
        os.symlink(f"initrd.img-{self.KVER}", b / "initrd.img")
        (b / "layer-own.cfg").write_text("kept\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([p.name for p in b.iterdir()], ["layer-own.cfg"])
        self.assertRegex(r.stdout, re.escape(f"dropped: initrd.img initrd.img-{self.KVER} (") + r"\d+ KB\)\n")

    def test_a_boot_that_stays_must_not_be_opaque(self):
        b = self.rebuilt()
        (b / "layer-own.cfg").write_text("kept\n")
        # Stand in for trusted.overlay.opaque y, which only root can set.
        self.script = self.script.replace(
            '\nkeep_base_initrd "', '\noverlay_opaque() { [[ $1 == */boot ]]; }\nkeep_base_initrd "', 1)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(f"the layer's /boot is opaque: the base's initrd.img-{self.KVER} would not show through",
                      r.stderr)

    def test_an_opaque_boot_that_goes_is_no_matter(self):
        self.rebuilt()
        self.script = self.script.replace(
            '\nkeep_base_initrd "', '\noverlay_opaque() { true; }\nkeep_base_initrd "', 1)
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.upper / "boot").exists())

    def test_overlay_opaque_reads_no_mark_on_a_plain_dir(self):
        script = ('set -euo pipefail\ndie() { echo "$*" >&2; exit 1; }\n'
                  + function(BUILD.read_text(), "overlay_opaque")
                  + f'if overlay_opaque "{self.base}/boot"; then echo opaque; else echo plain; fi\n')
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout), (0, "plain\n"), r.stderr)

    def test_a_layer_with_no_boot_is_left_as_it_is(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertFalse((self.upper / "boot").exists())
        self.assertIn(f"== /boot: the base's initrd.img-{self.KVER}; the layer had none of its own", r.stdout)

    def test_a_base_without_its_initrd_fails_the_build(self):
        (self.base / "boot" / f"initrd.img-{self.KVER}").unlink()
        self.rebuilt()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout)
        self.assertIn(f"the base has no /boot/initrd.img-{self.KVER}", r.stderr)
        self.assertTrue((self.upper / "boot" / f"initrd.img-{self.KVER}").exists())


class BuildScript(unittest.TestCase):
    def test_the_theme_is_made_after_the_layer_files_and_the_guard_is_enabled_and_checked(self):
        text = BUILD.read_text()
        loop = text.index('done < <(find "$here/layer" -type f -print0)\n')
        self.assertLess(loop, text.index('\nplymouth_theme "$root"\n'))
        self.assertLess(text.index('\nplymouth_theme "$root"\n'), text.index("\n# --- Checks"))
        self.assertIn("ENABLE_UNITS=(backotter-key-access.service backotter-splash-guard.timer)\n", text)
        self.assertIn("in_root sh -n /usr/lib/backotter/splash-guard\n", text)
        # A full build refuses a base without plymouth before the apt install.
        early = text.index('[[ -n $REFRESH_FROM || -d $SLIM/rootfs/$SPINNER_THEME ]] ||\n')
        self.assertLess(text.index("\nSPINNER_THEME="), early)
        self.assertLess(early, text.index("\ncheck_bin_files() {"))
        # The base's /boot/initrd.img: dropped from the upper once the overlay is unmounted,
        # before the whiteout check and the pack; a refresh keeps its parent's layer as it is.
        keep = text.index('\nkeep_base_initrd "$upper" "$SLIM/rootfs"\n')
        self.assertEqual(text.count('keep_base_initrd "$'), 1)
        self.assertLess(text.index('\n# --- A refresh (--refresh-from)'), keep)
        self.assertLess(text.rindex("\nunmount_from 0\n"), keep)
        self.assertLess(keep, text.rindex("\ncheck_whiteouts\n"))
        self.assertLess(keep, text.rindex("\npack_layer"))
        # Only additions: the theme's files are new, no base file is edited.
        self.assertIn("ALLOWED_WHITEOUTS=(/etc/apt/sources.list.d/cdrom.sources)\n", text)


class Units(unittest.TestCase):
    def test_the_guard_runs_without_sysinit_and_on_splash_boots_only(self):
        tm, sv = ini(TIMER), ini(SERVICE)
        for u in (tm, sv):
            self.assertEqual(u["Unit"]["DefaultDependencies"], "no")
            self.assertEqual(u["Unit"]["Conflicts"], "shutdown.target")
            self.assertEqual(u["Unit"]["Before"], "shutdown.target")
            self.assertEqual(u["Unit"]["ConditionKernelCommandLine"], "splash")
            self.assertNotIn("After", u["Unit"])
        self.assertEqual(tm["Timer"]["OnStartupSec"], "240")
        self.assertEqual(tm["Timer"]["AccuracySec"], "1s")
        self.assertEqual(tm["Install"]["WantedBy"], "sysinit.target")
        self.assertNotIn("Unit", tm["Timer"])  # the default: backotter-splash-guard.service
        self.assertEqual(sv["Service"]["Type"], "oneshot")
        self.assertEqual(sv["Service"]["ExecStart"], "/usr/lib/backotter/splash-guard")
        self.assertTrue(os.access(GUARD, os.X_OK))

    def test_key_access_holds_the_splash_and_the_guard_waits_longer(self):
        ka = ini(KEY_ACCESS)
        self.assertIn("plymouth-quit.service", ka["Unit"]["Before"].split())
        for u in ("getty@tty1.service", "serial-getty@ttyS0.service", "serial-getty@ttyAMA0.service"):
            self.assertIn(u, ka["Unit"]["Before"].split())
        self.assertLess(int(ka["Service"]["TimeoutStartSec"]), int(ini(TIMER)["Timer"]["OnStartupSec"]))

    # The base's own start timeouts (slim-20261220: plymouth-quit.service's TimeoutSec=20;
    # plymouth-read-write.service has none, so DefaultTimeoutStartSec=90s) and commands.
    STUCK_SPLASH = {"plymouth-quit.service": (20, "/usr/bin/plymouth quit"),
                    "plymouth-read-write.service": (90, "/usr/bin/plymouth update-root-fs --read-write")}

    def test_a_stuck_daemon_leaves_no_plymouth_unit_failed(self):
        # PL10 stuck2: plymouth-quit's client waited on a stopped plymouthd, the unit timed out
        # at 20 s and stayed failed after the daemon was killed.  The drop-ins end the client
        # first and keep the base's "-", so the unit ends ok.
        for unit, (unit_timeout, cmd) in self.STUCK_SPLASH.items():
            with self.subTest(unit=unit):
                conf = UNITS / f"{unit}.d" / "60-backotter-stuck-splash.conf"
                lines = [ln for ln in conf.read_text().splitlines() if ln and not ln.startswith("#")]
                self.assertEqual(lines[0], "[Service]")
                self.assertEqual(lines[1:], ["ExecStart=", f"ExecStart=-/usr/bin/timeout -k 2 15 {cmd}"])
                m = re.fullmatch(r"ExecStart=-/usr/bin/timeout -k (\d+) (\d+) .*", lines[-1])
                self.assertLess(int(m.group(1)) + int(m.group(2)), unit_timeout)
                self.assertEqual(oct(conf.stat().st_mode & 0o111), "0o0")  # installed 644

    def test_the_build_checks_the_base_commands_the_drop_ins_replace(self):
        text = BUILD.read_text()
        for unit, (_, cmd) in self.STUCK_SPLASH.items():
            self.assertIn(f'"{unit.removesuffix(".service")}:{cmd}"', text)
        self.assertIn('grep -qx "ExecStart=-$cmd" "$root/usr/lib/systemd/system/$u"', text)
        self.assertIn('grep -qx "ExecStart=-/usr/bin/timeout -k 2 15 $cmd" \\\n'
                      '        "$root/etc/systemd/system/$u.d/60-backotter-stuck-splash.conf"', text)
        self.assertIn("${t%s} -gt 17", text)


@unittest.skipUnless(SH and os.path.exists("/proc/self/comm"), "needs sh and Linux's /proc/PID/comm")
class Guard(unittest.TestCase):
    """splash-guard against a fake plymouthd (a copy of sleep(1), so its comm is plymouthd)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-pl4-guard-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.pidfile = self.t / "pid"
        text = GUARD.read_text()
        self.assertIn("\nPIDFILE=/run/plymouth/pid\n", text)
        (self.t / "guard").write_text(text.replace("\nPIDFILE=/run/plymouth/pid\n", f"\nPIDFILE={self.pidfile}\n"))
        self.bin = self.t / "bin"
        self.bin.mkdir()
        shutil.copy(shutil.which("sleep"), self.bin / "plymouthd")
        self.pids = []
        self.addCleanup(self.reap)

    def reap(self):
        for pid in self.pids:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass

    def daemon(self):
        # Started by an sh that exits at once, so init reaps it when it dies, as systemd
        # would (a zombie child of this test would still read as plymouthd).
        out = subprocess.run([SH, "-c", f'"{self.bin}/plymouthd" 300 >/dev/null 2>&1 & echo $!'],
                             capture_output=True, text=True, check=True).stdout
        pid = int(out)
        self.pids.append(pid)
        self.pidfile.write_text(f"{pid}\n")
        return pid

    def client(self, body):
        p = self.bin / "plymouth"
        p.write_text("#!/bin/sh\n" + body + "\n")
        p.chmod(0o755)

    def run_guard(self):
        env = dict(os.environ, PATH=f"{self.bin}:{os.environ['PATH']}")
        t0 = time.monotonic()
        r = subprocess.run([SH, str(self.t / "guard")], capture_output=True, text=True, env=env, timeout=60)
        return r, time.monotonic() - t0

    def alive(self, pid):
        try:
            return Path(f"/proc/{pid}/comm").read_text().strip() == "plymouthd"
        except OSError:
            return False

    def test_no_pid_file_does_nothing(self):
        self.client(f"touch {self.t}/called")
        r, _ = self.run_guard()
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertFalse((self.t / "called").exists())

    def test_a_pid_that_is_no_plymouthd_is_left_alone(self):
        other = subprocess.Popen([shutil.which("sleep"), "300"])
        self.addCleanup(other.wait)
        self.addCleanup(other.kill)
        self.pidfile.write_text(f"{other.pid}\n")
        self.client(f"touch {self.t}/called")
        r, _ = self.run_guard()
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIsNone(other.poll())
        self.assertFalse((self.t / "called").exists())

    def test_garbage_in_the_pid_file_does_nothing(self):
        self.pidfile.write_text("12ab\n")
        r, _ = self.run_guard()
        self.assertEqual(r.returncode, 0)
        self.assertIn("holds no pid (12ab)", r.stderr)

    def test_a_daemon_that_answers_is_asked_to_quit(self):
        pid = self.daemon()
        self.client(f'[ "$1" = quit ] && kill "$(cat {self.pidfile})"')
        r, _ = self.run_guard()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"plymouthd (pid {pid}) is still running", r.stderr)
        self.assertIn("plymouthd has quit", r.stderr)
        self.assertNotIn("SIGKILL", r.stderr)
        self.assertFalse(self.alive(pid))

    def test_a_stopped_daemon_is_killed_and_the_client_times_out(self):
        pid = self.daemon()
        os.kill(pid, signal.SIGSTOP)
        self.client("sleep 60")     # as `plymouth quit` blocks on a stopped daemon (PL1b)
        r, took = self.run_guard()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("plymouth quit did not succeed (exit 124)", r.stderr)
        self.assertIn(f"plymouthd (pid {pid}) is still there 10 s later: killing it (SIGKILL)", r.stderr)
        for _ in range(50):
            if not self.alive(pid):
                break
            time.sleep(0.1)
        self.assertFalse(self.alive(pid))
        # 5 s for the client, 10 s of waiting; not the client's 60.
        self.assertLess(took, 25)


if __name__ == "__main__":
    unittest.main()
