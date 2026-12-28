"""The boot splash's part of the BackOtter layer (docs/design/plymouth.md, PL4): the theme
bko (stick/layer's bko.plymouth and watermark.png, and build-backotter-layer.sh's
plymouth_theme, which copies the base's spinner PNGs in), the stuck-splash drop-ins,
key-access's order before plymouth-quit.service; and the initrd's splash watchdog
(stick/initrd, which make-img.sh puts in the casper initrd; PL10 F1), which replaced the
layer's systemd splash guard.

plymouth_theme runs alone in bash on a fake root that has the file set of Ubuntu 26.10's
plymouth-theme-spinner 24.004.60+git20250831.4a3c171d-0ubuntu10.1 (dpkg-deb -c, 2026-12-20:
36 animation and 60 throbber frames, lock, entry, bullet, capslock, keyboard,
keymap-render, bgrt-fallback, a watermark.png that links to Ubuntu's logo, no
emblem-warning.png), with install(1) made to drop -o and -g.  The splash watchdog runs
under busybox sh (the initrd's shell) or, without busybox, bash, against a fake /proc
(uptime, PID/comm and PID/stat, kept by a thread, with PID 1's comm and the RAM copy's
progress file as the test sets them) and fake plymouthds (sleep(1)
processes), so on macOS too.  Runs with bash 3.2 too."""

import os
import re
import shlex
import shutil
import signal
import subprocess
import tempfile
import threading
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
KEY_ACCESS = UNITS / "backotter-key-access.service"
WATCHDOG = STICK / "initrd" / "scripts" / "init-premount" / "backotter-splash-watchdog"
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
    def test_the_theme_is_made_after_the_layer_files_and_only_key_access_is_enabled(self):
        text = BUILD.read_text()
        loop = text.index('done < <(find "$here/layer" -type f -print0)\n')
        self.assertLess(loop, text.index('\nplymouth_theme "$root"\n'))
        self.assertLess(text.index('\nplymouth_theme "$root"\n'), text.index("\n# --- Checks"))
        self.assertIn("ENABLE_UNITS=(backotter-key-access.service)\n", text)
        # The systemd splash guard is gone: a stuck plymouthd blocks PID 1, so its timer
        # never fired (PL10 F1); the initrd's watchdog does the job.
        self.assertNotIn("splash-guard", text)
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
    def test_no_systemd_splash_guard_is_left(self):
        # PL10 F1: with plymouthd stopped PID 1 blocks writing to the console, so a timer
        # never fires; the initrd's watchdog replaced the timer, its service and script.
        for f in (UNITS / "backotter-splash-guard.timer", UNITS / "backotter-splash-guard.service",
                  LAYER / "usr" / "lib" / "backotter" / "splash-guard"):
            self.assertFalse(f.exists(), f)
        hits = [str(p.relative_to(LAYER)) for p in LAYER.rglob("*")
                if p.is_file() and "splash-guard" in p.read_text(errors="replace")]
        self.assertEqual(hits, [])

    def test_key_access_holds_the_splash_and_the_watchdog_waits_longer(self):
        ka = ini(KEY_ACCESS)
        self.assertIn("plymouth-quit.service", ka["Unit"]["Before"].split())
        for u in ("getty@tty1.service", "serial-getty@ttyS0.service", "serial-getty@ttyAMA0.service"):
            self.assertIn(u, ka["Unit"]["Before"].split())
        deadline = int(re.search(r"^DEADLINE=(\d+)$", WATCHDOG.read_text(), re.M).group(1))
        self.assertEqual(deadline, 240)
        # Counted from the switch to the real root; key-access starts some 5-10 s after it: its
        # 180 s and a margin.
        self.assertLessEqual(int(ka["Service"]["TimeoutStartSec"]) + 30, deadline)

    # The base's own start timeouts (slim-20261220: plymouth-quit.service's TimeoutSec=20;
    # plymouth-read-write.service and plymouth-start.service have none, so
    # DefaultTimeoutStartSec=90s), the keys and the commands.
    STUCK_SPLASH = {"plymouth-quit.service": (20, "ExecStart", "/usr/bin/plymouth quit"),
                    "plymouth-read-write.service": (90, "ExecStart",
                                                    "/usr/bin/plymouth update-root-fs --read-write"),
                    "plymouth-start.service": (90, "ExecStartPost", "/usr/bin/plymouth show-splash")}

    def test_a_stuck_daemon_leaves_no_plymouth_unit_failed(self):
        # PL10 stuck2: plymouth-quit's client waited on a stopped plymouthd, the unit timed out
        # at 20 s and stayed failed after the daemon was killed; the retest's STOP at about
        # 10 s: plymouth-start's show-splash, the same (and sysinit.target waited for it).
        # The drop-ins end the client first and keep the base's "-", so the unit ends ok.
        for unit, (unit_timeout, key, cmd) in self.STUCK_SPLASH.items():
            with self.subTest(unit=unit):
                conf = UNITS / f"{unit}.d" / "60-backotter-stuck-splash.conf"
                lines = [ln for ln in conf.read_text().splitlines() if ln and not ln.startswith("#")]
                self.assertEqual(lines[0], "[Service]")
                self.assertEqual(lines[1:], [f"{key}=", f"{key}=-/usr/bin/timeout -k 2 15 {cmd}"])
                m = re.fullmatch(rf"{key}=-/usr/bin/timeout -k (\d+) (\d+) .*", lines[-1])
                self.assertLess(int(m.group(1)) + int(m.group(2)), unit_timeout)
                self.assertEqual(oct(conf.stat().st_mode & 0o111), "0o0")  # installed 644
                self.assertNotIn("splash guard", conf.read_text())

    def test_the_build_checks_the_base_commands_the_drop_ins_replace(self):
        text = BUILD.read_text()
        for unit, (_, key, cmd) in self.STUCK_SPLASH.items():
            self.assertIn(f'"{unit.removesuffix(".service")}:{key}:{cmd}"', text)
        self.assertIn('grep -qx "$key=-$cmd" "$root/usr/lib/systemd/system/$u"', text)
        # The drop-in's empty KEY= clears all of the base's: it must have only that one.
        self.assertIn('[[ $(grep -c "^$key=" "$root/usr/lib/systemd/system/$u") -eq 1 ]] ||', text)
        self.assertIn('grep -qx "$key=-/usr/bin/timeout -k 2 15 $cmd" \\\n'
                      '        "$root/etc/systemd/system/$u.d/60-backotter-stuck-splash.conf"', text)
        self.assertIn("${t%s} -gt 17", text)

    THERMALD = "etc/systemd/system/thermald.service.d/60-backotter-unsupported-pc.conf"

    def test_a_pc_thermald_cannot_manage_leaves_no_failed_unit(self):
        # Its commands as systemd runs them ("$$" is a "$"), on a file of the test's.  A start
        # is skipped after two ends with status 1, not after one: thermald ends with 1 on some
        # laptops to be started again without its adaptive mode.
        conf = LAYER / self.THERMALD
        lines = [ln for ln in conf.read_text().splitlines() if ln and not ln.startswith("#")]
        self.assertEqual(lines[0], "[Service]")
        self.assertEqual([ln.split("=", 1)[0] for ln in lines[1:]], ["ExecCondition", "ExecStopPost"])
        self.assertEqual(oct(conf.stat().st_mode & 0o111), "0o0")
        self.assertNotIn("thermald", re.search(r"^MASK_UNITS=\((.*?)^\)", BUILD.read_text(), re.M | re.S).group(1))
        with tempfile.TemporaryDirectory() as d:
            cond, post = (shlex.split(ln.split("=", 1)[1].lstrip("-").replace("$$", "$")
                                      .replace("/run/backotter-thermald", f"{d}/n")) for ln in lines[1:])
            starts = lambda: subprocess.run(cond).returncode == 0
            ended = lambda code, status: subprocess.run(post, env=dict(os.environ, EXIT_CODE=code, EXIT_STATUS=status))
            self.assertTrue(starts())
            for code, status in (("exited", "0"), ("exited", "2"), ("exited", "11"), ("killed", "SEGV"), ("killed", "1")):
                ended(code, status)
                self.assertFalse(os.path.exists(f"{d}/n"), (code, status))
            ended("exited", "1")
            self.assertTrue(starts())
            ended("exited", "1")
            self.assertFalse(starts())

    def test_the_build_checks_thermalds_drop_in_only_with_thermald(self):
        m = re.search(r"^if \[\[ -e \$root/usr/lib/systemd/system/thermald\.service \]\]; then\n.*?^fi\n",
                      BUILD.read_text(), re.M | re.S)
        self.assertTrue(m)
        real, base = (LAYER / self.THERMALD).read_text(), "[Service]\nRestart=on-failure\n"
        for unit, conf, ok in ((base, real, True), (base, None, False), (base, "[Service]\n", False),
                               ("[Service]\n", real, False), (None, None, True)):       # arm64's base: no thermald
            with self.subTest(unit=unit, conf=conf), tempfile.TemporaryDirectory() as d:
                for path, text in (("usr/lib/systemd/system/thermald.service", unit), (self.THERMALD, conf)):
                    if text is not None:
                        Path(d, path).parent.mkdir(parents=True)
                        Path(d, path).write_text(text)
                r = subprocess.run([BASH, "-euo", "pipefail", "-c", 'die() { echo "$*" >&2; exit 1; }\nhere=$1 root=$2\n'
                                    + m.group(0) + "echo went on", "bash", str(STICK), d], capture_output=True, text=True)
                self.assertEqual((r.returncode, r.stdout), (0, "went on\n") if ok else (1, ""), r.stderr)


def shell_words(body):
    """The first word of each simple command in BODY (sh, one command list a line, no
    pipes), the keywords, case patterns and assignments skipped: what the shell runs as a
    builtin, a function or a program."""
    words = []
    for line in body.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        line = re.sub(r"\$\(\(.*?\)\)", "0", line)       # arithmetic
        line = re.sub(r'"[^"]*"', '""', line)            # a string's words are no commands
        m = re.match(r"case .* in\b(.*)$", line)
        if m:
            line = m.group(1).strip()
        for part in re.split(r";;|;|&&|\|\|", line):
            head = part.split(")", 1)[0]
            if ")" in part and "(" not in head and '"' not in head.replace('""', ""):
                part = part.split(")", 1)[1]            # a case pattern
            ws = part.split()
            while ws and ws[0] in ("if", "then", "elif", "else", "while", "do", "!", "{", "}"):
                ws = ws[1:]
            while ws and re.match(r"^[A-Za-z_][A-Za-z_0-9]*=", ws[0]):
                ws = ws[1:]
            if ws and ws[0] not in ("fi", "done", "esac"):
                words.append(ws[0])
    return words


class WatchdogText(unittest.TestCase):
    """What the watchdog may do once the initrd's files are gone (docs/design/plymouth.md,
    "Failure visibility"): its loop and the functions it calls run shell builtins only and
    open no path but those relative to /proc; it writes nothing to the console."""

    def setUp(self):
        self.text = WATCHDOG.read_text()

    def body(self, name):
        return function(self.text, name)

    def test_after_the_switch_only_builtins_and_relative_paths(self):
        loop = self.body("watch_plymouthd")
        loop = loop[loop.index("    while :; do\n"):]
        log = re.search(r"^log\(\) \{ (.*) \}$", self.text, re.M).group(1)
        for name, body in (("loop", loop), ("is_plymouthd", self.body("is_plymouthd")),
                           ("find_plymouthds", self.body("find_plymouthds")), ("now", self.body("now")), ("copy_grew", self.body("copy_grew")), ("log", log)):
            with self.subTest(name=name):
                code = "\n".join(ln for ln in body.splitlines() if not ln.strip().startswith("#"))
                if name in ("is_plymouthd", "find_plymouthds", "now", "copy_grew"):
                    code = code.split("\n", 1)[1].rsplit("\n", 2)[0]     # the body, not the braces
                self.assertLessEqual(set(shell_words(code)),
                                     {"read", "kill", "log", "is_plymouthd", "find_plymouthds", "now", "copy_grew", "exec", "for",
                                      "exit", "return", "continue", "echo", ":"}, code)
                # exec with a redirection alone, once: a program would replace the watcher.
                self.assertEqual(re.findall(r"\bexec\b.*", code),
                                 ['exec 5<"$PROGRESS"'] if name == "copy_grew" else [])
                self.assertFalse(re.search(r"\$\((?!\()", code), code)     # $((...)) is no subshell
                self.assertNotIn("`", code)
                self.assertNotIn("/dev/", code)
                self.assertFalse(re.search(r"[<>]\s*\"?/", code), code)

    def test_its_paths_and_its_deadline(self):
        t = self.text
        for line in ("DEADLINE=240", "START=30", "CMDLINE=/proc/cmdline", "PROC=/proc", "PIDFILE=1/root/run/plymouth/pid",
                     "PROGRESS=1/root/run/backotter-toram-progress",
                     "FIFO=/backotter-splash-watchdog.fifo", "KMSG=/dev/kmsg", 'PREREQ=""'):
            self.assertIn(f"\n{line}\n", t)
        # The kernel log, at level 4 (not on a quiet console); the FIFO and the log opened
        # before the loop; stdin, stdout and stderr /dev/null; SIGKILL by pid alone.
        self.assertIn('log() { echo "<4>backotter-splash-watchdog: $*" >&4; }', t)
        self.assertIn('(watch_plymouthd) </dev/null >/dev/null 2>&1 &\n', t)
        self.assertEqual(t.count("kill -9 "), 1)
        self.assertIn('kill -9 "$pid"', t)
        self.assertTrue(os.access(WATCHDOG, os.X_OK))
        self.assertIn("read -t 1 _ <&3", t)
        self.assertIn('exec 3<>"$FIFO"', t)
        # The file make-img.sh's copy_live_to writes, in the initrd's /run.
        self.assertIn(">>/run/backotter-toram-progress\n", (STICK / "make-img.sh").read_text())


WATCH_SH = shutil.which("busybox") or BASH


@unittest.skipUnless(WATCH_SH and shutil.which("mkfifo") and shutil.which("ps"), "needs busybox or bash, mkfifo, ps")
class Watchdog(unittest.TestCase):
    """The watchdog run as init-premount runs it, on a fake /proc: "uptime" from a base the
    test sets and the clock, 1/comm "init" until switch(), and PID/comm and PID/stat for the test's fake plymouthds (sleep(1)
    processes, the test's children, plymouthd by the fake comm), gone once a daemon has died;
    the pid file in it."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="t2-pl10-watchdog-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.proc = self.t / "proc"
        self.proc.mkdir()
        self.kmsg = self.t / "kmsg"
        self.cmdline = self.t / "cmdline"
        self.cmdline.write_text("BOOT_IMAGE=/casper/vmlinuz quiet splash loglevel=3 plymouth.splash=bko\n")
        self.script = self.t / "backotter-splash-watchdog"
        text = WATCHDOG.read_text()
        for old, new in (("CMDLINE=/proc/cmdline", f"CMDLINE={self.cmdline}"),
                         ("PROC=/proc", f"PROC={self.proc}"),
                         ("PIDFILE=1/root/run/plymouth/pid", "PIDFILE=run-plymouth-pid"),
                         ("PROGRESS=1/root/run/backotter-toram-progress", "PROGRESS=run-toram-progress"),
                         ("FIFO=/backotter-splash-watchdog.fifo", f"FIFO={self.t}/fifo"),
                         ("KMSG=/dev/kmsg", f"KMSG={self.kmsg}")):
            self.assertIn(f"\n{old}\n", text)
            text = text.replace(f"\n{old}\n", f"\n{new}\n")
        self.script.write_text(text)
        self.kmsg.write_text("")                     # the device is there
        (self.proc / "1").mkdir()
        (self.proc / "1" / "comm").write_text("init\n")
        self.daemons = {}       # pid: (Popen, comm, state)
        self.base = 10.0
        self.t0 = time.monotonic()
        self.lock = threading.Lock()
        self.stop = threading.Event()
        self.ticker = threading.Thread(target=self.tick, daemon=True)
        self.tick_once()
        self.ticker.start()
        self.addCleanup(self.cleanup)

    def cleanup(self):
        self.stop.set()
        self.ticker.join(5)
        for p, _, _ in self.daemons.values():
            if p.poll() is None:
                p.kill()
                p.wait()
        for pid in self.watchers():
            os.kill(pid, signal.SIGKILL)

    def write(self, path, text):
        tmp = path.with_name(path.name + ".tmp")
        tmp.write_text(text)
        os.replace(tmp, path)

    def tick_once(self):
        with self.lock:
            self.write(self.proc / "uptime", "%.2f 1.00\n" % (self.base + time.monotonic() - self.t0))
            for pid, (p, comm, state) in list(self.daemons.items()):
                d = self.proc / str(pid)
                if p.poll() is not None:
                    shutil.rmtree(d, True)
                    continue
                d.mkdir(exist_ok=True)
                self.write(d / "comm", comm + "\n")
                self.write(d / "stat", f"{pid} ({comm}) {state} 1 {pid} {pid} 0 -1 4194560 100 0\n")

    def tick(self):
        while not self.stop.wait(0.05):
            self.tick_once()

    def uptime(self, at):
        with self.lock:
            self.base, self.t0 = at, time.monotonic()
        self.tick_once()

    def daemon(self, comm="plymouthd", pidfile=True):
        p = subprocess.Popen([shutil.which("sleep"), "300"])     # its comm is the fake /proc's
        with self.lock:
            self.daemons[p.pid] = (p, comm, "S")
        self.tick_once()
        if pidfile:
            self.write(self.proc / "run-plymouth-pid", f"{p.pid}\n")
        return p

    def stopped(self, p):
        p.send_signal(signal.SIGSTOP)
        with self.lock:
            self.daemons[p.pid] = (p, self.daemons[p.pid][1], "T")

    def switch(self):
        self.write(self.proc / "1" / "comm", "systemd\n")

    def copied(self, kib, total=850944):
        # A line of copy_live_to's, appended as its echo does.
        with open(self.proc / "run-toram-progress", "a") as f:
            f.write(f"{self.base:.2f} {kib} {total} {kib * 100 // total}\n")

    def later(self, secs, dead=None):
        # SECS more of uptime at once, then two polls of the watcher's (or DEAD's end).
        self.uptime(self.base + time.monotonic() - self.t0 + secs)
        if dead:
            self.assertTrue(self.wait_for(lambda: dead.poll() is not None, 5), self.log())
            self.assertEqual(dead.returncode, -signal.SIGKILL)
        else:
            time.sleep(1.5)

    def watching(self):
        self.start()
        self.assertTrue(self.wait_for(lambda: "watching" in self.log(), 5), self.log())
        time.sleep(1.2)

    def watchers(self):
        out = subprocess.run(["ps", "-A", "-o", "pid=,command="], capture_output=True, text=True).stdout
        return [int(ln.split()[0]) for ln in out.splitlines() if str(self.script) in ln]

    def start(self):
        t0 = time.monotonic()
        r = subprocess.run([WATCH_SH] + (["sh"] if WATCH_SH.endswith("busybox") else []) + [str(self.script)],
                           capture_output=True, text=True, timeout=10, cwd=self.t)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertLess(time.monotonic() - t0, 2)     # it doesn't hold the boot up
        return r

    def log(self):
        return self.kmsg.read_text() if self.kmsg.exists() else ""

    def wait_for(self, what, secs):
        end = time.monotonic() + secs
        while time.monotonic() < end:
            if what():
                return True
            time.sleep(0.1)
        return what()

    def test_no_splash_on_the_kernel_line_does_nothing(self):
        self.cmdline.write_text("BOOT_IMAGE=/casper/vmlinuz console=ttyS0,115200n8 nosplash\n")
        p = self.daemon()
        self.start()
        time.sleep(1.5)
        self.assertEqual((self.watchers(), self.log()), ([], ""))
        self.assertIsNone(p.poll())

    def test_a_plymouthd_that_never_starts_ends_it(self):
        other = self.daemon(comm="sleep")               # a pid that is no plymouthd
        self.start()
        time.sleep(2.5)
        self.assertEqual((len(self.watchers()), self.log()), (1, ""))
        self.write(self.proc / "run-plymouth-pid", "12ab\n")
        self.later(20)
        self.assertEqual((len(self.watchers()), self.log()), (1, ""))
        self.later(10)
        self.assertEqual(self.watchers(), [])
        self.assertRegex(self.log(), r"\A<4>backotter-splash-watchdog: no plymouthd seen in 30 s, by 4\d s of uptime: done\n\Z")
        self.assertIsNone(other.poll())

    def test_a_healthy_start_has_one_watching_line_and_no_quit(self):
        # plymouthd's own fork: the parent, then both, then the child and its pid file.
        self.start()
        time.sleep(1.5)
        parent = self.daemon(pidfile=False)
        self.assertTrue(self.wait_for(lambda: f"watching plymouthd (pid {parent.pid})" in self.log(), 5), self.log())
        child = self.daemon(pidfile=False)
        time.sleep(1.2)
        parent.terminate()
        parent.wait()
        time.sleep(1.2)                                 # the child alone, no pid file yet
        self.write(self.proc / "run-plymouth-pid", f"{child.pid}\n")
        time.sleep(1.2)
        self.assertEqual(len(self.watchers()), 1)
        self.assertEqual((self.log().count("\n"), self.log().count("watching plymouthd")), (1, 1), self.log())
        child.terminate()
        child.wait()
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))
        self.assertEqual(self.log().count("\n"), 2)
        self.assertIn(f"plymouthd (pid {child.pid}) has quit by", self.log())

    def test_a_freeze_before_the_pid_file_kills_parent_and_child(self):
        # The child froze before it wrote the pid file; the parent waits for it, and so does
        # the init.  Another program is left alone.
        self.start()
        parent, child, other = self.daemon(pidfile=False), self.daemon(pidfile=False), self.daemon("plymouth", False)
        self.stopped(child)
        self.assertTrue(self.wait_for(lambda: "watching" in self.log(), 5), self.log())
        self.later(200)
        self.assertEqual((parent.poll(), child.poll()), (None, None), self.log())
        self.later(40, dead=child)
        self.assertTrue(self.wait_for(lambda: parent.poll() is not None, 5), self.log())
        self.assertIsNone(other.poll())
        self.assertRegex(self.log(), rf"plymouthd \(pid {child.pid}\) is still running at 2\d\d s of uptime, "
                                     r"2\d\d s after the kernel's start, .*: killing it \(SIGKILL\)\n")
        self.assertNotIn("can't kill", self.log())
        time.sleep(1.5)
        self.assertEqual(len(self.watchers()), 1)       # on for the real root's plymouthd
        self.assertNotIn("has quit", self.log())

    def test_a_daemon_that_quits_ends_it_within_a_second_or_two(self):
        p = self.daemon()
        self.start()
        self.assertTrue(self.wait_for(lambda: "watching plymouthd" in self.log(), 5), self.log())
        self.assertIn(f"<4>backotter-splash-watchdog: watching plymouthd (pid {p.pid}): SIGKILL if it is "
                      "still running 240 s after the kernel's start, the RAM copy's last progress or the "
                      "switch to the real root, whichever comes last\n", self.log())
        self.assertEqual(len(self.watchers()), 1)
        time.sleep(1)
        p.terminate()
        p.wait()
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))
        self.assertNotIn("killing", self.log())
        self.assertRegex(self.log(), rf"plymouthd \(pid {p.pid}\) has quit by \d+ s of uptime: done\n\Z")

    def test_a_daemon_stopped_in_the_initrd_is_killed_at_240_s(self):
        self.uptime(235.5)
        p = self.daemon()
        self.stopped(p)
        self.start()
        self.assertTrue(self.wait_for(lambda: "watching" in self.log(), 5), self.log())
        time.sleep(1.5)
        self.assertIsNone(p.poll())                     # not before 240 s
        self.assertTrue(self.wait_for(lambda: p.poll() is not None, 6))
        self.assertEqual(p.returncode, -signal.SIGKILL)
        self.assertRegex(self.log(), rf"plymouthd \(pid {p.pid}\) is still running at 24[01] s of uptime, "
                                     r"24[01] s after the kernel's start, and the boot waits for it: "
                                     r"killing it \(SIGKILL\)\n")

    def test_a_slow_copy_past_240_s_keeps_its_splash(self):
        # About 1 MB/s, 750 s of copy, then the switch and a splash that quits: no kill.
        self.uptime(20.0)
        p = self.daemon()
        self.watching()
        for i in range(1, 6):
            self.copied(i * 170188)
            self.later(150)
            self.assertIsNone(p.poll(), self.log())
        self.assertGreater(self.base, 700)
        self.switch()
        self.later(1)
        self.later(200)
        self.assertIsNone(p.poll(), self.log())
        self.assertRegex(self.log(), r"the switch to the real root, seen at 7\d\d s of uptime")
        p.terminate()
        p.wait()
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))
        self.assertNotIn("killing", self.log())
        self.assertIn("has quit by", self.log())

    def test_a_stalled_copy_is_killed(self):
        # The stick is dead: the loop goes on writing lines, all with the same KIB.
        self.uptime(20.0)
        p = self.daemon()
        self.watching()
        self.copied(0)
        self.copied(300000)
        self.later(1)
        for _ in range(2):
            self.later(110)
            self.copied(300000)
            self.assertIsNone(p.poll(), self.log())
        self.later(30, dead=p)
        self.assertRegex(self.log(), r"24\d|25\d s after the RAM copy's last progress, and the boot waits")

    def test_a_daemon_frozen_in_the_copy_is_killed_240_s_after_its_last_line(self):
        # The loop waits for plymouthd's answer, so its lines stop; cp ends, and the line after it
        # (100%) is the last: 240 s from there, since the boot waits for plymouthd's answer again.
        self.uptime(100.0)
        p = self.daemon()
        self.watching()
        self.copied(300000)
        time.sleep(1.2)
        self.stopped(p)
        self.later(200)
        self.copied(850940)
        self.later(1)
        self.later(200)
        self.assertIsNone(p.poll(), self.log())
        self.later(50, dead=p)
        self.assertIn("s after the RAM copy's last progress", self.log())

    def test_after_the_switch_the_limit_counts_from_it(self):
        # A late switch: at 235 s.  The RAM copy's file counts no more.
        self.uptime(230.0)
        p = self.daemon()
        self.watching()
        self.switch()
        self.later(3)
        self.stopped(p)
        self.later(200)
        self.assertIsNone(p.poll(), self.log())
        self.copied(400000)
        self.later(40, dead=p)
        self.assertRegex(self.log(), r"24\d s after the switch to the real root, and the boot waits for it")
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))

    def killed_in_the_initrd(self):
        self.uptime(230.0)
        p = self.daemon()
        self.stopped(p)
        self.watching()
        self.later(10, dead=p)
        time.sleep(1.5)
        self.assertEqual(len(self.watchers()), 1)       # on for the real root's plymouthd
        self.switch()
        time.sleep(1.5)

    def test_after_a_kill_in_the_initrd_the_next_daemon_is_watched_too(self):
        self.killed_in_the_initrd()
        second = self.daemon()
        self.stopped(second)
        self.later(200)
        self.assertIsNone(second.poll(), self.log())
        self.later(50, dead=second)
        self.assertEqual(self.log().count("killing it (SIGKILL)"), 2)
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))

    def test_after_a_kill_in_the_initrd_it_ends_with_the_next_daemon(self):
        self.killed_in_the_initrd()
        second = self.daemon()
        time.sleep(1.5)
        second.terminate()
        second.wait()
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 3))
        self.assertEqual(self.log().count("killing it (SIGKILL)"), 1)
        self.assertIn(f"plymouthd (pid {second.pid}) has quit", self.log())

    def test_after_a_kill_in_the_initrd_with_no_next_daemon_it_ends_240_s_after_the_switch(self):
        self.killed_in_the_initrd()
        self.assertEqual(len(self.watchers()), 1)
        self.later(245)
        self.assertEqual(self.watchers(), [])

    def test_a_missing_pid_file_ends_nothing_and_a_new_daemon_is_followed(self):
        # While the init moves /run the pid file is gone; a daemon that plymouth-start.service
        # started after the initrd's died is the pid file's.
        self.uptime(234.0)
        first = self.daemon()
        self.start()
        self.assertTrue(self.wait_for(lambda: "watching" in self.log(), 5), self.log())
        (self.proc / "run-plymouth-pid").unlink()
        time.sleep(1.5)
        self.assertEqual(len(self.watchers()), 1)
        second = self.daemon()
        first.terminate()
        first.wait()
        self.assertTrue(self.wait_for(lambda: second.poll() is not None, 8))
        self.assertEqual(second.returncode, -signal.SIGKILL)
        self.assertIn(f"plymouthd (pid {second.pid}) is still running", self.log())
        self.assertNotIn(f"(pid {first.pid}) is still running", self.log())

    def test_at_240_s_a_pid_that_is_no_plymouthd_is_left_alone(self):
        self.uptime(238.0)
        p = self.daemon()
        self.start()
        self.assertTrue(self.wait_for(lambda: "watching" in self.log(), 5), self.log())
        with self.lock:                                 # the pid now names another program
            self.daemons[p.pid] = (p, "bash", "S")
        self.tick_once()
        self.assertTrue(self.wait_for(lambda: not self.watchers(), 6))
        self.assertIsNone(p.poll())
        self.assertNotIn("killing", self.log())


@unittest.skipUnless(WATCH_SH, "needs busybox or bash")
class CopyOnAFrozenDaemon(unittest.TestCase):
    """make-img.sh's RAM copy (copy_live_to's ours_cp) with a plymouthd that froze: plymouth's
    client waits for its answer with no time limit."""

    def test_the_lines_stop_the_copy_ends_and_the_boot_waits_for_the_kill(self):
        # A daemon that freezes at the first percent holds the progress loop, so its lines stop
        # (what the splash watchdog counts from), but not cp; the calls after cp hold the boot
        # until the daemon is killed, and then the boot goes on.
        m = re.search(r"ours_cp <<'EOF' \|\| true\n(.*?)^EOF\n", (STICK / "make-img.sh").read_text(), re.M | re.S)
        t = Path(tempfile.mkdtemp(prefix="t2-frozen-copy-"))
        self.addCleanup(shutil.rmtree, t, True)
        progress, killed, out = t / "progress", t / "killed", t / "out"
        block = m.group(1).replace("/run/backotter-toram-progress", str(progress))
        (t / "from" / "casper").mkdir(parents=True)
        (t / "from" / ".disk").mkdir()
        (t / "to").mkdir()
        (t / "from" / "casper" / "base.squashfs").write_bytes(os.urandom(600 * 1024))
        script = ('cut() { echo 12.00; }\n'                  # /proc/uptime
                  'cp() { sleep 2.5; command cp "$@"; }\n'
                  'plymouth() { case $1 in --ping|change-mode) [ ! -e "$KILLED" ] ;; '
                  '*) while [ ! -e "$KILLED" ]; do sleep 0.1; done; return 1 ;; esac; }\n'
                  'copytodev=ram copyfrom=$T/from copyto=$T/to LIVE_MEDIA_PATH=casper\n'
                  + block + 'echo "the boot goes on"\n')
        with open(out, "w") as f:
            p = subprocess.Popen([WATCH_SH] + (["sh"] if WATCH_SH.endswith("busybox") else []) + ["-c", script],
                                 stdout=f, stderr=subprocess.STDOUT, env=dict(os.environ, T=str(t), KILLED=str(killed)))
        try:
            rows = []
            end = time.monotonic() + 20
            while len(rows) < 2 and time.monotonic() < end:
                time.sleep(0.1)
                rows = [ln.split() for ln in progress.read_text().splitlines()] if progress.exists() else []
            time.sleep(1.5)
            rows = [ln.split() for ln in progress.read_text().splitlines()]
            self.assertEqual([w[3] for w in rows], ["0", "100"], out.read_text())   # the loop's one, and cp's end
            self.assertGreater(int(rows[1][1]), int(rows[0][1]))
            self.assertEqual((t / "to" / "casper" / "base.squashfs").stat().st_size, 600 * 1024)
            self.assertIsNone(p.poll())
            self.assertEqual(out.read_text(), "")
            killed.write_text("")
            self.assertEqual(p.wait(10), 0)
            self.assertEqual(out.read_text(), "the boot goes on\n")
        finally:
            killed.write_text("")
            if p.poll() is None:
                p.kill()
                p.wait()


class ShutdownHold(unittest.TestCase):
    """screen-checks.sh's shutdown-hold: the unit it starts, and that unit's stop, run here."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="t2-hold-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name)
        text = (STICK / "linux" / "screen-checks.sh").read_text()
        line = [ln for ln in text.splitlines() if ln.startswith("[splash-toram] check shutdown-hold ")]
        self.assertEqual(len(line), 1)
        self.cmd = shlex.split(line[0].removeprefix("[splash-toram] "))[2]
        # systemd-run keeps its arguments; systemctl shows them, and says the splash is up from its
        # UP-th is-active on; sleep only notes its argument (but takes a moment)
        self.tool("systemd-run", 'printf "%s\\n" "$@" >"$T/args"')
        self.tool("systemctl", 'case "$*" in *ActiveState*) echo "${STATE:-active}" ;; '
                  '*ExecStop*) grep "^ExecStop=" "$T/args" ;; '
                  '"-q is-active plymouth-poweroff.service") echo x >>"$T/asked"; '
                  'test "$(grep -c x "$T/asked")" -ge "$UP" ;; *) exit 9 ;; esac')
        self.tool("timeout", 'shift; exec "$@"')
        self.tool("sleep", 'echo "$1" >>"$T/slept"; exec /bin/sleep 0.05')

    def tool(self, name, body):
        f = self.t / "bin" / name
        f.parent.mkdir(exist_ok=True)
        f.write_text(f"#!/bin/sh\n{body}\n")
        f.chmod(0o755)

    def run_it(self, argv, **env):
        return subprocess.run(argv, capture_output=True, text=True, timeout=60,
                              env=dict(os.environ, T=str(self.t), PATH=f"{self.t}/bin:{os.environ['PATH']}", **env))

    def stop_argv(self):
        r = self.run_it([SH, "-c", self.cmd])
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        args = (self.t / "args").read_text().splitlines()
        self.assertIn("RemainAfterExit=yes", args)      # or the unit is gone before the power-off
        self.assertEqual(args[-1], "/bin/true")
        stop = [a.removeprefix("ExecStop=") for a in args if a.startswith("ExecStop=")]
        self.assertEqual(len(stop), 1)
        self.assertNotRegex(stop[0], r"[$%]")           # systemd would expand them
        argv = shlex.split(stop[0])                     # as systemd splits it
        self.assertEqual((argv[:2], len(argv)), (["/bin/bash", "-c"], 3))
        return argv

    def test_the_stop_waits_for_the_shutdown_splash_and_two_seconds(self):
        r = self.run_it(self.stop_argv(), UP="4")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual((self.t / "slept").read_text().split(), ["0.2"] * 3 + ["2"])

    def test_a_splash_that_never_comes_holds_it_for_a_time_only(self):
        argv = self.stop_argv()
        self.assertEqual(argv[2].count("SECONDS >= 15"), 1)
        argv[2] = argv[2].replace("SECONDS >= 15", "SECONDS >= 1")
        r = self.run_it(argv, UP="999999")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual((self.t / "slept").read_text().split()[-1], "2")

    def test_no_unit_or_no_stop_fails(self):
        self.assertNotEqual(self.run_it([SH, "-c", self.cmd], STATE="inactive").returncode, 0)
        self.tool("systemd-run", ': >"$T/args"')
        r = self.run_it([SH, "-c", self.cmd])
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("its stop: nothing", r.stdout)


class WatchdogChecks(unittest.TestCase):
    """The image's checks of the watchdog (stick/linux/screen-checks.sh's splash-watchdog,
    checks.sh's no-splash-watchdog), run as boot-test.py's check() does (sh -c), with a dmesg
    and a /proc of the test's."""
    W = "[    2.8] backotter-splash-watchdog: watching plymouthd (pid 199): SIGKILL if it is still running ...\n"
    S = "[   12.1] backotter-splash-watchdog: the switch to the real root, seen at 12 s of uptime: 240 s from here\n"
    Q = "[   18.9] backotter-splash-watchdog: plymouthd (pid 199) has quit by 18 s of uptime: done\n"
    K = ("[  240.3] backotter-splash-watchdog: plymouthd (pid 199) is still running at 240 s of uptime, 240 s after "
         "the kernel's start, and the boot waits for it: killing it (SIGKILL)\n")
    N = "[    2.8] backotter-splash-watchdog: can't make /x.fifo: not watching plymouthd\n"
    E = "[   33.9] backotter-splash-watchdog: no plymouthd seen in 30 s, by 33 s of uptime: done\n"
    OTHER = "[    0.0] Linux version 7.3\n[    2.9] systemd[1]: watching plymouthd (pid 199)\n"

    def run_check(self, file, name, dmesg, left=False):
        text = (STICK / "linux" / file).read_text()
        line = [ln for ln in text.splitlines() if re.match(rf"(\[splash\] )?check {name} ", ln)]
        self.assertEqual(len(line), 1)
        cmd = shlex.split(line[0].removeprefix("[splash] "))[2]
        with tempfile.TemporaryDirectory(prefix="t2-wd-check-") as t:
            t = Path(t)
            (t / "dmesg.txt").write_text(dmesg)
            tool = t / "bin" / "dmesg"
            tool.parent.mkdir()
            tool.write_text(f'#!/bin/sh\ncat "{t}/dmesg.txt"\n')
            tool.chmod(0o755)
            for pid, argv in ((1, "/sbin/init\0splash\0"), (77, f"sh\0-c\0{cmd}\0")) + (
                    ((198, "/bin/sh\0/scripts/init-premount/backotter-splash-watchdog\0"),) if left else ()):
                (t / "proc" / str(pid)).mkdir(parents=True)
                (t / "proc" / str(pid) / "cmdline").write_text(argv)
            self.assertEqual(cmd.count("/proc/["), 1)
            r = subprocess.run([SH, "-c", cmd.replace("/proc/[", f"{t}/proc/[")], capture_output=True, text=True,
                               env=dict(os.environ, PATH=f"{t}/bin:{os.environ['PATH']}"))
        self.assertEqual(r.stderr, "")
        return r.returncode == 0, r.stdout

    def test_a_splash_boot_needs_the_watchdogs_lines(self):
        ok = self.OTHER + self.W + self.S + self.Q
        for what, dmesg, left, want in (
                ("a healthy boot", ok, False, True),
                ("no line at all", self.OTHER, False, False),
                ("an empty kernel log", "", False, False),
                ("it gave up at its start", self.OTHER + self.N, False, False),
                ("plymouthd never started", self.OTHER + self.S + self.E, False, False),
                ("it died before the switch", self.OTHER + self.W, False, False),
                ("it died after the switch", self.OTHER + self.W + self.S, False, False),
                ("it never saw the switch", self.OTHER + self.W + self.Q, False, False),
                ("it killed", self.OTHER + self.W + self.K + self.S + self.Q, False, False),
                ("it is still there", ok, True, False),
                ("two of them", self.OTHER + self.W * 2 + self.S * 2 + self.Q * 2, False, False)):
            with self.subTest(what=what):
                got, out = self.run_check("screen-checks.sh", "splash-watchdog", dmesg, left)
                self.assertEqual(got, want, out)
                self.assertIn("kernel log: watching ", out)

    def test_a_boot_with_no_splash_has_none(self):
        for what, dmesg, left, want in (("none", self.OTHER, False, True), ("a line", self.OTHER + self.W, False, False),
                                        ("a process", self.OTHER, True, False)):
            with self.subTest(what=what):
                got, out = self.run_check("checks.sh", "no-splash-watchdog", dmesg, left)
                self.assertEqual(got, want, out)

    def test_the_check_reads_the_scripts_own_words(self):
        # The lines above are the script's: its log calls begin with these words.
        t = WATCHDOG.read_text()
        for words in ("watching plymouthd (pid $pid): SIGKILL", "the switch to the real root, seen at $secs s",
                      "plymouthd (pid $pid) has quit by $secs s", ": not watching plymouthd\"",
                      "no plymouthd seen in $START s, by $secs s"):
            self.assertIn(words, t)
        self.assertRegex(t, r'log "plymouthd \(pid \$pid\) is still running .*: killing it \(SIGKILL\)"')


if __name__ == "__main__":
    unittest.main()
