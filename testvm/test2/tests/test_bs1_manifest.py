"""bs1-manifest's boot and login churn on fake trees: MX Linux's (lightdm's
early-bg /.fehbg and mx-goodies' xdg-user-dirs-update rewriting ~/.bashrc,
held to the same bytes and only on an MX baseline, and lightdm-shutdown's
/etc/current_run_level, MX 25.4's rehearsal) and dbus-launch's
~/.dbus/session-bus file (BackShot1 debian-13-20261121-065025); and the
inode flags of every regular file, with the btrfs.compression property the
kernel writes for a restored compress flag (openSUSE Aeon,
aeon-20261121-20261123-131915); and gcov's counter files, rewritten by a
coverage-built program (PikaOS 4, pika-4-20261127-070909).  No root, no VM."""

import base64
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
import re
import shutil
import struct
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, str(path))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


M = load("bs1_manifest_under_test", BS1 / "bs1-manifest")

FEHBG = "#!/bin/sh\nfeh --no-fehbg --bg-scale '/usr/share/backgrounds/default25.png'\n"
BASHRC = '[ -z "$LESS" ] && export LESS="-R -i"\n'
BUS = "760f66bc3e191a1d338d96056b013935-0"


def put(root, rel, content=""):
    p = Path(root) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(content)
    p.chmod(0o644)  # not the umask's: tests name the old mode, and a moved mode is a change
    return p


class Churn(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "usr/bin/early-bg", "#!/bin/sh\n")
        put(self.root, "usr/bin/xdg-user-dirs-update.real", "\x7fELF")
        put(self.root, ".fehbg", FEHBG)
        put(self.root, "home/m/.bashrc", BASHRC)
        put(self.root, "home/m/.profile", "# ~/.profile\n")
        put(self.root, "root/.bashrc", BASHRC)
        put(self.root, f"home/m/.dbus/session-bus/{BUS}", "DBUS_SESSION_BUS_PID=2948\n")

    def manifest(self, name):
        out = self.t / name
        if hasattr(os, "listxattr"):
            M.write(str(self.root), str(out))
        else:
            with mock.patch.object(M, "xattrs", lambda p: "-"):
                M.write(str(self.root), str(out))
        return out

    def touch(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def after(self, *changes):
        a = self.manifest("a.tsv")
        for c in changes:
            self.touch(*c) if isinstance(c, tuple) else self.touch(c)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(self.manifest("b.tsv")))
        return rc, buf.getvalue()

    def test_mx_login_rewrites(self):
        # The same bytes again, new mtimes: expected on MX.
        rc, out = self.after(".fehbg", "home/m/.bashrc")
        self.assertEqual(rc, 0, out)
        self.assertIn("MX Linux: written again", out)
        self.assertIn("changed: 0, of which unexpected: 0", out)

    def test_mx_other_bytes_are_a_change(self):
        rc, out = self.after((".fehbg", FEHBG.replace("default25", "other")),
                             ("home/m/.bashrc", BASHRC + "alias ll='ls -l'\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: .fehbg", out)
        self.assertIn("changed: home/m/.bashrc", out)

    def test_mx_only_those_files(self):
        # Not root's .bashrc (no session runs the wrapper for root), nor the
        # rest of the home directory.
        rc, out = self.after("root/.bashrc", "home/m/.profile")
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: root/.bashrc", out)
        self.assertIn("changed: home/m/.profile", out)

    def test_each_by_its_writer(self):
        # Without early-bg, /.fehbg is held; without the diversion, .bashrc.
        (self.root / "usr/bin/early-bg").unlink()
        rc, out = self.after(".fehbg", "home/m/.bashrc")
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: .fehbg", out)
        self.assertNotIn("changed: home/m/.bashrc", out)
        put(self.root, "usr/bin/early-bg", "#!/bin/sh\n")
        (self.root / "usr/bin/xdg-user-dirs-update.real").unlink()
        rc, out = self.after(".fehbg", "home/m/.bashrc")
        self.assertEqual(rc, 1, out)
        self.assertNotIn("changed: .fehbg", out)
        self.assertIn("changed: home/m/.bashrc", out)

    def test_not_mx(self):
        for rel in ("usr/bin/early-bg", "usr/bin/xdg-user-dirs-update.real"):
            (self.root / rel).unlink()
        rc, out = self.after(".fehbg", "home/m/.bashrc")
        self.assertEqual(rc, 1, out)
        self.assertNotIn("MX Linux", out)

    def test_dbus_session_bus_file(self):
        # dbus-launch's file: other bytes at every X login, on any system.
        for rel in ("usr/bin/early-bg", "usr/bin/xdg-user-dirs-update.real"):
            (self.root / rel).unlink()
        rc, out = self.after((f"home/m/.dbus/session-bus/{BUS}", "DBUS_SESSION_BUS_PID=2995\n"))
        self.assertEqual(rc, 0, out)
        # A new display's beside it, and one from a different machine ID; but
        # nothing removes one.
        rc, out = self.after(("home/m/.dbus/session-bus/0123-1", "DBUS_SESSION_BUS_PID=2995\n"))
        self.assertEqual(rc, 0, out)
        a = self.manifest("a.tsv")
        (self.root / f"home/m/.dbus/session-bus/{BUS}").unlink()
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(self.manifest("b.tsv")))
        self.assertEqual(rc, 1, buf.getvalue())
        self.assertIn(f"\nmissing: home/m/.dbus/session-bus/{BUS}\n", buf.getvalue())

    def test_dbus_only_session_bus(self):
        put(self.root, "home/m/.dbus/other", "x\n")
        rc, out = self.after(("home/m/.dbus/other", "y\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: home/m/.dbus/other", out)



class PlasmaBrowserIntegration(unittest.TestCase):
    """Plasma's flatpak browser integrator writes its host and the
    browsers' native-messaging manifests into ~/.var/app/ID at every login:
    the same bytes, new mtimes (steamos3's restore, S9: 14 files).  Any
    other change there, or one of their bytes, is still a difference."""

    FILES = ["home/deck/.var/app/org.mozilla.firefox/plasma-browser-integration-host",
             "home/deck/.var/app/org.mozilla.firefox/.mozilla/native-messaging-hosts/org.kde.plasma.browser_integration.json",
             "home/deck/.var/app/com.google.Chrome/plasma-browser-integration-host",
             "home/deck/.var/app/com.google.Chrome/config/google-chrome/NativeMessagingHosts/org.kde.plasma.browser_integration.json"]
    OTHER = "home/deck/.var/app/org.mozilla.firefox/.mozilla/firefox/profiles.ini"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in self.FILES + [self.OTHER]:
            put(self.root, rel, f"{rel}\n")

    def compare(self, change):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def touch(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def test_a_login(self):
        rc, out = self.compare(lambda: [self.touch(rel) for rel in self.FILES])
        self.assertEqual(rc, 0, out)

    def test_other_bytes(self):
        rc, out = self.compare(lambda: self.touch(self.FILES[1], "{}\n"))
        self.assertNotEqual(rc, 0, out)
        self.assertIn(self.FILES[1], out)

    def test_another_file_there(self):
        rc, out = self.compare(lambda: self.touch(self.OTHER))
        self.assertNotEqual(rc, 0, out)
        self.assertIn(self.OTHER, out)


class FoomaticUpgradeMarker(unittest.TestCase):
    """EL10's foomaticrip-upgrade.service touches its empty marker
    etc/foomatic/hashes.d/hashes.new at every boot (systemd's
    ConditionDirectoryNotEmpty ignores *.new): a new mtime alone is
    expected.  Its bytes, its mode and the rest of hashes.d stay held."""

    MARKER = "etc/foomatic/hashes.d/hashes.new"
    OTHER = "etc/foomatic/hashes.d/local_hashes"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, self.MARKER)
        put(self.root, self.OTHER, "0123abcd\n")

    def compare(self, change):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def touch(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def test_a_boot(self):
        rc, out = self.compare(lambda: self.touch(self.MARKER))
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 0, of which unexpected: 0", out)

    def test_other_bytes(self):
        rc, out = self.compare(lambda: self.touch(self.MARKER, "0123abcd\n"))
        self.assertNotEqual(rc, 0, out)
        self.assertIn(f"changed: {self.MARKER}", out)

    def test_another_mode(self):
        rc, out = self.compare(lambda: os.chmod(self.root / self.MARKER, 0o600))
        self.assertNotEqual(rc, 0, out)
        self.assertIn(f"changed: {self.MARKER}", out)

    def test_the_admins_hashes_are_held(self):
        rc, out = self.compare(lambda: self.touch(self.OTHER))
        self.assertNotEqual(rc, 0, out)
        self.assertIn(f"changed: {self.OTHER}", out)


class SlackwareChurn(unittest.TestCase):
    """Slackware's boot: rc.M's caches and rc.udev's hwdb the same bytes
    again (new mtimes), adjtime and resolv.conf.bak other bytes, and
    ntp.conf other bytes where dhcpcd's ntp hook writes it; only on a
    Slackware baseline (the Thinkpad's -current, 2026-11-22: a reboot, 952
    paths apart; 2026-11-23: the lease's NTP server changed)."""

    REMADE = ["usr/share/mime/aliases", "usr/share/mime/application/pdf.xml", "usr/share/glib-2.0/schemas/gschemas.compiled",
              "usr/share/applications/intent.cache", "usr/lib64/gdk-pixbuf-2.0/2.10.0/loaders.cache", "etc/udev/hwdb.bin"]
    NTP_HOOK = "lib/dhcpcd/dhcpcd-hooks/50-ntp.conf"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/slackware-version", "Slackware 15.0+\n")
        for rel in self.REMADE + ["etc/resolv.conf.bak", "etc/rc.d/rc.local", "etc/ntp.conf", self.NTP_HOOK]:
            put(self.root, rel, f"{rel}\n")

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def touch(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def boot(self):
        for rel in self.REMADE:
            self.touch(rel)
        self.touch("etc/resolv.conf.bak", "nameserver 192.168.68.1\n")
        put(self.root, "etc/adjtime", "0.0 1795332742 0.0\n")

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("Slackware: written again at every boot", out)

    def test_ntp_conf_with_dhcpcd_hook(self):
        rc, out = self.compare(lambda: self.touch("etc/ntp.conf", "server 172.232.44.156\n"))
        self.assertEqual(rc, 0, out)
        self.assertIn("other bytes expected: etc/adjtime etc/resolv.conf.bak boot/initrd.gz etc/ntp.conf", out)

    def test_ntp_conf_without_the_hook_is_held(self):
        (self.root / self.NTP_HOOK).unlink()
        rc, out = self.compare(lambda: self.touch("etc/ntp.conf", "server 172.232.44.156\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/ntp.conf", out)

    def test_remade_must_keep_its_bytes(self):
        rc, out = self.compare(lambda: self.touch("usr/share/mime/aliases", "other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: usr/share/mime/aliases", out)

    def test_the_rest_is_held(self):
        rc, out = self.compare(lambda: self.touch("etc/rc.d/rc.local"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/rc.d/rc.local", out)

    def test_not_slackware(self):
        (self.root / "etc/slackware-version").unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("Slackware", out)
        self.assertIn("changed: usr/share/mime/aliases", out)
        self.assertIn("added: etc/adjtime", out)


class MageiaChurn(unittest.TestCase):
    """Mageia's boot (the restored mageia10 guest and a plain reboot of it,
    2026-12-01): mandriva-everytime's etc/issue and issue.net and harddrake's
    stamps written again with the same bytes, its previous_hw with other
    bytes; msec.service's perms.conf and security.conf too (the A100,
    mageia-10-20261201-102000); only on a Mageia baseline
    (etc/mageia-release)."""

    REMADE = ["etc/issue", "etc/issue.net", "etc/sysconfig/harddrake2/kernel", "etc/sysconfig/harddrake2/xorg",
              "etc/security/msec/perms.conf", "etc/security/msec/security.conf"]
    HW = "etc/sysconfig/harddrake2/previous_hw"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/mageia-release", "Mageia release 10 (Official) for x86_64\n")
        for rel in self.REMADE + [self.HW, "etc/sysconfig/harddrake2/service.conf"]:
            put(self.root, rel, f"{rel}\n")

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def boot(self):
        for rel in self.REMADE:
            self.touch(rel)
        self.touch(self.HW, "$VAR1 = { other hardware };\n")

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("Mageia: written again at every boot", out)

    def test_remade_must_keep_its_bytes(self):
        rc, out = self.compare(lambda: self.touch("etc/issue", "other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/issue", out)

    def test_msec_same_bytes(self):
        rc, out = self.compare(lambda: [self.touch("etc/security/msec/perms.conf"),
                                        self.touch("etc/security/msec/security.conf")])
        self.assertEqual(rc, 0, out)
        self.assertIn("Mageia: written again at every boot", out)

    def test_msec_security_conf_must_keep_its_bytes(self):
        rc, out = self.compare(lambda: self.touch("etc/security/msec/security.conf", "BASE_LEVEL=secure\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/security/msec/security.conf", out)

    def test_the_rest_is_held(self):
        rc, out = self.compare(lambda: self.touch("etc/sysconfig/harddrake2/service.conf", "AUTORECONFIGURE_RIGHT_XORG_DRIVER=no\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/sysconfig/harddrake2/service.conf", out)

    def test_not_mageia(self):
        (self.root / "etc/mageia-release").unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("Mageia", out)
        self.assertIn("changed: etc/sysconfig/harddrake2/previous_hw", out)


class RunitServicesChurn(unittest.TestCase):
    """runit-services' boot (Peppermint OS on Devuan 6's runit-init, the
    A100's BackShot1 verify, 2026-12-13): each started service's
    .meta/wtime with a new start time, and cups.pkgrunit touched; only on a
    baseline with usr/share/runit/sv.now entries."""

    SVCS = ["avahi-daemon", "bluetooth", "cron", "cups", "dbus", "elogind", "lightdm", "network-manager",
            "smartmontools", "uuidd"]
    PKGRUNIT = "etc/runit/override-sysv.d/cups.pkgrunit"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for s in self.SVCS:
            put(self.root, self.wtime(s), "1797130000\n")
            put(self.root, f"usr/share/runit/sv.now/{s}/run", "#!/usr/bin/env /lib/runit/invoke-run\n")
        put(self.root, self.PKGRUNIT)
        put(self.root, "etc/runit/runsvdir/default/.keep")

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    @staticmethod
    def wtime(s):
        return f"usr/share/runit/sv.now/{s}/.meta/wtime"

    def boot(self):
        for s in self.SVCS:
            self.touch(self.wtime(s), "1797134716\n")
        self.touch(self.PKGRUNIT)

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("runit-services: other bytes expected", out)
        self.assertIn("changed: 11, of which unexpected: 0", out)

    def test_pkgrunit_first_made_at_a_boot(self):
        rc, out = self.compare(lambda: put(self.root, "etc/runit/override-sysv.d/bluetooth.pkgrunit"))
        self.assertEqual(rc, 0, out)
        self.assertIn("added: 1, of which unexpected: 0", out)

    def test_another_mode_is_a_change(self):
        def change():
            self.touch(self.wtime("cron"), "1797134716\n")
            os.chmod(self.root / self.wtime("cron"), 0o600)
            os.chmod(self.root / self.PKGRUNIT, 0o600)
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.wtime('cron')}", out)
        self.assertIn(f"changed: {self.PKGRUNIT}", out)

    def test_the_rest_is_held(self):
        # The run script, a deeper wtime, a new wtime and a new file beside
        # the .pkgrunits that isn't one.
        def change():
            self.touch("usr/share/runit/sv.now/cron/run", "#!/bin/sh\n")
            put(self.root, "usr/share/runit/sv.now/cron/log/.meta/wtime", "1797134716\n")
            put(self.root, self.wtime("ssh"), "1797134716\n")
            put(self.root, "etc/runit/override-sysv.d/cups.other", "")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: usr/share/runit/sv.now/cron/run", out)
        self.assertIn("added: usr/share/runit/sv.now/cron/log/.meta/wtime", out)
        self.assertIn(f"added: {self.wtime('ssh')}", out)
        self.assertIn("added: etc/runit/override-sysv.d/cups.other", out)

    def test_not_runit_services(self):
        # Void's runit: the same tree elsewhere, no sv.now.
        shutil.move(str(self.root / "usr/share/runit/sv.now"), str(self.root / "usr/share/runit/sv"))
        rc, out = self.compare(lambda: [self.touch("usr/share/runit/sv/cron/.meta/wtime", "1797134716\n"),
                                        self.touch(self.PKGRUNIT, "x")])
        self.assertEqual(rc, 1, out)
        self.assertNotIn("runit-services", out)
        self.assertIn("changed: usr/share/runit/sv/cron/.meta/wtime", out)
        self.assertIn(f"changed: {self.PKGRUNIT}", out)


class VoidAdjtime(unittest.TestCase):
    """Void's runit: each shutdown's 40-hwclock.sh writes etc/adjtime
    (stick-stacks Q40 void-zbm-enc, 20261214og1); only its times, only with
    that script in the baseline."""

    BEFORE = "0.000000 1794820556 0.000000\n1794820556\nUTC\n"
    AFTER = "0.000000 1797279285 0.000000\n1797279285\nUTC\n"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, M.VOID_HWCLOCK, "hwclock --systohc\n")
        put(self.root, "etc/adjtime", self.BEFORE)
        put(self.root, "etc/rc.conf", 'HARDWARECLOCK="UTC"\n')

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def shutdown(self):
        self.touch("etc/adjtime", self.AFTER)

    def held(self, change, *lines):
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.split("files compared: ")[1].splitlines()[1:], list(lines), out)

    def test_a_shutdown(self):
        rc, out = self.compare(self.shutdown)
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 1, of which unexpected: 0", out)
        self.assertIn("Void: other bytes expected, same size, mode and owner: etc/adjtime", out)

    def test_another_mode(self):
        self.held(lambda: (self.shutdown(), os.chmod(self.root / "etc/adjtime", 0o600)), "changed: etc/adjtime (mode 0o100644 -> 0o100600)")

    def test_another_owner(self):
        rc, out = self.compare(self.shutdown)
        self.assertEqual(rc, 0, out)
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        rows = [ln.split("\t") for ln in b.read_text().splitlines()]
        for col, what in ((2, "uid"), (3, "gid")):
            with self.subTest(col=col):
                b.write_text("".join("\t".join([*r[:col], "12345", *r[col + 1:]] if r[0] == "etc/adjtime" else r) + "\n" for r in rows))
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    self.assertEqual(M.compare(str(a), str(b)), 1)
                self.assertRegex(buf.getvalue(), rf"\nchanged: etc/adjtime \({what} [0-9]+ -> 12345\)\n")

    def test_another_label(self):
        label = [b"system_u:object_r:adjtime_t:s0\x00"]

        def field(p):
            return "security.selinux=" + base64.b64encode(label[0]).decode() if str(p).endswith("/etc/adjtime") else "-"
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", field):
            M.write(str(self.root), str(a))
            self.shutdown()
            label[0] = b"system_u:object_r:etc_t:s0\x00"
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            self.assertEqual(M.compare(str(a), str(b)), 1)
        self.assertIn("\nxattrs: etc/adjtime (", buf.getvalue())
        self.assertNotIn("\nchanged: etc/adjtime", buf.getvalue())

    def test_another_size(self):
        self.held(lambda: self.touch("etc/adjtime", ""), "changed: etc/adjtime")

    def test_a_link_in_its_place(self):
        def change():
            (self.root / "etc/adjtime").unlink()
            (self.root / "etc/adjtime").symlink_to("x" * len(self.BEFORE))
        self.held(change, "changed: etc/adjtime")

    def test_gone(self):
        self.held((self.root / "etc/adjtime").unlink, "missing: etc/adjtime")

    def test_new(self):
        (self.root / "etc/adjtime").unlink()
        self.held(lambda: put(self.root, "etc/adjtime", self.AFTER), "added: etc/adjtime")

    def test_the_rest_is_held(self):
        self.held(lambda: (self.shutdown(), self.touch(M.VOID_HWCLOCK, "hwclock --hctosys\n"),
                           self.touch("etc/rc.conf", 'HARDWARECLOCK="XYZ"\n')),
                  "changed: etc/rc.conf", f"changed: {M.VOID_HWCLOCK}")

    def test_without_the_script(self):
        (self.root / M.VOID_HWCLOCK).unlink()
        self.held(self.shutdown, "changed: etc/adjtime")


class MxRunlevel(unittest.TestCase):
    """MX's lightdm-shutdown, run by lightdm at every greeter, touches
    /etc/current_run_level and writes the runlevel in it at a shutdown: 0 or
    6 and a newline (the rehearsal of 2026-12-24, whose verify failed on that
    path alone).  Only that, and only with that script in the baseline."""

    REL = "etc/current_run_level"
    BY = "usr/bin/lightdm-shutdown"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, self.BY, "#!/bin/bash\ntouch /etc/current_run_level\n")
        put(self.root, self.REL).chmod(0o644)
        put(self.root, "etc/hostname", "mx\n")

    touch = SlackwareChurn.touch

    def write(self, name, owner=("0", "0"), attrs="-"):
        """The tree's manifest, every file root's but for REL's OWNER, and
        with REL's ATTRS."""
        out = self.t / name
        with mock.patch.object(M, "xattrs", lambda p: attrs if str(p).endswith("/" + self.REL) else "-"):
            M.write(str(self.root), str(out))
        rows = [ln.split("\t") for ln in out.read_text().splitlines()]
        out.write_text("".join("\t".join([*r[:2], *(owner if r[0] == self.REL else ("0", "0")), *r[4:]]) + "\n" for r in rows))
        return str(out)

    def compare(self, change, **after):
        a = self.write("a.tsv")
        change()
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(a, self.write("b.tsv", **after))
        return rc, buf.getvalue()

    def fine(self, change, count):
        rc, out = self.compare(change)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"{count}, of which unexpected: 0", out)
        self.assertIn(f"MX Linux: {self.REL} is {self.BY}'s", out)

    def held(self, change, *lines, **after):
        rc, out = self.compare(change, **after)
        self.assertEqual(rc, 1, out)
        self.assertEqual(out.split("files compared: ")[1].splitlines()[1:], list(lines), out)

    def test_a_boot(self):
        self.fine(lambda: self.touch(self.REL), "changed: 1")

    def test_a_shutdown_or_a_reboot(self):
        for before, after in (("", "0\n"), ("", "6\n"), ("6\n", "0\n"), ("0\n", "6\n"), ("6\n", "6\n"), ("5\n", "6\n")):
            with self.subTest(before=before, after=after):
                put(self.root, self.REL, before)
                self.fine(lambda: self.touch(self.REL, after), "changed: 1")

    def test_other_bytes(self):
        # The script never empties it, and writes no other runlevel.
        for before, after in (("6\n", ""), ("", "5\n"), ("", "6"), ("", "60\n"), ("", "PATH=/tmp\n")):
            with self.subTest(before=before, after=after):
                put(self.root, self.REL, before)
                self.held(lambda: self.touch(self.REL, after), f"changed: {self.REL}")

    def test_another_mode(self):
        for content in (None, "6\n"):
            with self.subTest(content=content):
                put(self.root, self.REL).chmod(0o644)
                self.held(lambda: (self.touch(self.REL, content), (self.root / self.REL).chmod(0o664)),
                          f"changed: {self.REL} (mode 0o100644 -> 0o100664)")

    def test_another_owner(self):
        self.held(lambda: self.touch(self.REL), f"changed: {self.REL} (uid 0 -> 1000)", owner=("1000", "0"))
        self.held(lambda: self.touch(self.REL), f"changed: {self.REL} (gid 0 -> 1000)", owner=("0", "1000"))

    def test_another_attribute(self):
        attrs = "user.x=" + base64.b64encode(b"y").decode()
        self.held(lambda: self.touch(self.REL), f"xattrs: {self.REL} (user.x: (none) -> b'y')", attrs=attrs)

    def test_another_type(self):
        def change():
            (self.root / self.REL).unlink()
            (self.root / self.REL).symlink_to("/run/runlevel")
        self.held(change, f"changed: {self.REL}")

    def test_gone(self):
        self.held((self.root / self.REL).unlink, f"missing: {self.REL}")

    def test_made_at_the_first_greeter(self):
        # Not in the image: a baseline from before one lacks it (25.3's).
        for content in ("", "0\n", "6\n"):
            with self.subTest(content=content):
                (self.root / self.REL).unlink()
                self.fine(lambda: put(self.root, self.REL, content).chmod(0o644), "added: 1")

    def test_made_otherwise(self):
        for content, mode in (("5\n", 0o644), ("x", 0o644), ("", 0o600), ("6\n", 0o755)):
            with self.subTest(content=content, mode=oct(mode)):
                (self.root / self.REL).unlink()
                self.held(lambda: put(self.root, self.REL, content).chmod(mode), f"added: {self.REL}")
        for after in ({"owner": ("1000", "0")}, {"owner": ("0", "1000")}, {"attrs": "user.x=" + base64.b64encode(b"y").decode()}):
            with self.subTest(after=after):
                (self.root / self.REL).unlink()
                self.held(lambda: put(self.root, self.REL).chmod(0o644), f"added: {self.REL}", **after)
        for make, unmake in ((lambda p: p.symlink_to("/run/runlevel"), Path.unlink), (Path.mkdir, Path.rmdir)):
            (self.root / self.REL).unlink(missing_ok=True)
            self.held(lambda: make(self.root / self.REL), f"added: {self.REL}")
            unmake(self.root / self.REL)

    def test_without_the_script(self):
        # Another system, or one where it came with the restore.
        (self.root / self.BY).unlink()
        self.held(lambda: self.touch(self.REL), f"changed: {self.REL}")
        self.held(lambda: (self.touch(self.REL, "6\n"), put(self.root, self.BY, "#!/bin/bash\n")),
                  f"added: {self.BY}", f"changed: {self.REL}")
        for rel in (self.BY, self.REL):
            (self.root / rel).unlink()
        self.held(lambda: put(self.root, self.REL).chmod(0o644), f"added: {self.REL}")

    def test_the_rest_is_held(self):
        self.held(lambda: (self.touch(self.REL), self.touch("etc/hostname"), self.touch(self.BY)),
                  "changed: etc/hostname", f"changed: {self.BY}")


class Boot66Churn(unittest.TestCase):
    """66's boot@system (Obarun 0.9.2.0, g3 obarun-20261215-175515): its
    local-sethostname writes etc/hostname and its local-time links
    etc/localtime again at every boot, the same bytes and target with a new
    mtime; each only with its writer in the baseline."""

    SETHOSTNAME = "usr/share/66/service/boot/frontend/local/local-sethostname"
    LOCALTIME = "usr/share/66/service/boot/frontend/local/local-time"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, self.SETHOSTNAME, "[Main]\nType = oneshot\n")
        put(self.root, self.LOCALTIME, "[Main]\nType = oneshot\n")
        put(self.root, "etc/hostname", "g3\n")
        put(self.root, "usr/share/zoneinfo/UTC", "TZif2")
        os.symlink("/usr/share/zoneinfo/UTC", self.root / "etc/localtime")
        os.utime(self.root / "etc/localtime", (1, 1), follow_symlinks=False)

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def relink(self, target="/usr/share/zoneinfo/UTC"):
        link = self.root / "etc/localtime"
        link.unlink()
        os.symlink(target, link)
        t = time.time() + 100
        os.utime(link, (t, t), follow_symlinks=False)

    def boot(self):
        self.touch("etc/hostname", "g3\n")
        self.relink()

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("66 boot@system: written again at every boot, so with new mtimes, but the same otherwise: "
                      "etc/hostname etc/localtime", out)
        self.assertIn("changed: 0, of which unexpected: 0", out)

    def test_other_bytes_or_target_are_held(self):
        rc, out = self.compare(lambda: (self.touch("etc/hostname", "g4\n"), self.relink("/usr/share/zoneinfo/Etc/UTC")))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: etc/hostname\n", out)
        self.assertIn("\nchanged: etc/localtime\n", out)

    def test_another_mode_is_held(self):
        rc, out = self.compare(lambda: (self.boot(), os.chmod(self.root / "etc/hostname", 0o600)))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: etc/hostname (mode 0o100644 -> 0o100600)\n", out)
        self.assertNotIn("changed: etc/localtime", out)

    def test_gone_or_new_is_held(self):
        rc, out = self.compare(lambda: (self.root / "etc/hostname").unlink())
        self.assertEqual(rc, 1, out)
        self.assertIn("\nmissing: etc/hostname\n", out)
        rc, out = self.compare(lambda: put(self.root, "etc/hostname", "g3\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nadded: etc/hostname\n", out)

    def test_each_by_its_writer(self):
        (self.root / self.SETHOSTNAME).unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: etc/hostname\n", out)
        self.assertNotIn("changed: etc/localtime", out)
        put(self.root, self.SETHOSTNAME, "[Main]\nType = oneshot\n")
        (self.root / self.LOCALTIME).unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("changed: etc/hostname", out)
        self.assertIn("\nchanged: etc/localtime\n", out)

    def test_not_66(self):
        for rel in (self.SETHOSTNAME, self.LOCALTIME):
            (self.root / rel).unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("66 boot@system", out)
        self.assertIn("\nchanged: etc/hostname\n", out)
        self.assertIn("\nchanged: etc/localtime\n", out)


class LinuxLiteChurn(unittest.TestCase):
    """Linux Lite 8.2 (g3, ubuntu-26.04-20261219-194009): prettypatchll's
    sed -i writes usr/lib/os-release anew with the same bytes at every boot,
    and the hourly logo job removes and links the hicolor
    ubuntu-logo-icon.png again with the same target; new mtimes only, each
    only with its writer, and only on a Linux Lite baseline (etc/llver)."""

    PRETTY = "usr/lib/systemd/system/prettypatchll.service"
    LOGO = "etc/cron.hourly/logo"
    OS_RELEASE = "usr/lib/os-release"
    ICON = "usr/share/icons/hicolor/256x256/apps/ubuntu-logo-icon.png"
    TARGET = "/usr/share/icons/ubuntu-logo-icon.png"
    TEXT = 'NAME="Ubuntu"\nPRETTY_NAME="Linux Lite 8.2"\n'

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/llver", "Linux Lite 8.2\n")
        put(self.root, self.PRETTY, "[Service]\nExecStart=/etc/llpretty/patchpretty\n")
        put(self.root, self.LOGO, "#!/bin/sh\n")
        put(self.root, self.OS_RELEASE, self.TEXT)
        put(self.root, self.TARGET.lstrip("/"), "PNG").chmod(0o777)
        (self.root / self.ICON).parent.mkdir(parents=True)
        os.symlink(self.TARGET, self.root / self.ICON)
        os.utime(self.root / self.ICON, (1, 1), follow_symlinks=False)

    compare = SlackwareChurn.compare

    def sed(self, text=None):
        """sed -i: a new file with the (edited) bytes over the old one."""
        p = self.root / self.OS_RELEASE
        tmp = p.with_name("sedXYZ")
        tmp.write_text(self.TEXT if text is None else text)
        tmp.chmod(0o644)
        t = time.time() + 100
        os.utime(tmp, (t, t))
        os.replace(tmp, p)

    def relink(self, target=TARGET):
        link = self.root / self.ICON
        link.unlink()
        os.symlink(target, link)
        t = time.time() + 100
        os.utime(link, (t, t), follow_symlinks=False)
        (self.root / self.TARGET.lstrip("/")).chmod(0o777)

    def boot(self):
        self.sed()
        self.relink()

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("Linux Lite: written again at every boot or hour, so with new mtimes, but the same otherwise: "
                      f"{self.OS_RELEASE} {self.ICON}", out)
        self.assertIn("changed: 0, of which unexpected: 0", out)

    def test_other_bytes_are_held(self):
        rc, out = self.compare(lambda: self.sed(self.TEXT.replace("8.2", "8.4")))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\nchanged: {self.OS_RELEASE}\n", out)

    def test_another_target_is_held(self):
        rc, out = self.compare(lambda: self.relink("/usr/share/icons/other-logo.png"))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\nchanged: {self.ICON}\n", out)

    def test_another_mode_is_held(self):
        rc, out = self.compare(lambda: (self.boot(), os.chmod(self.root / self.OS_RELEASE, 0o600)))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\nchanged: {self.OS_RELEASE} (mode 0o100644 -> 0o100600)\n", out)
        self.assertNotIn(f"changed: {self.ICON}", out)

    def test_each_by_its_writer(self):
        (self.root / self.PRETTY).unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\nchanged: {self.OS_RELEASE}\n", out)
        self.assertNotIn(f"changed: {self.ICON}", out)

    def test_not_linux_lite(self):
        (self.root / "etc/llver").unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("Linux Lite", out)
        self.assertIn(f"\nchanged: {self.OS_RELEASE}\n", out)
        self.assertIn(f"\nchanged: {self.ICON}\n", out)


class PearosChurn(unittest.TestCase):
    """pearOS NiceC0re 2026.11's restored boot (the A100, 2026-12-11 and -12):
    its first-login setup cp's usr/local/bin/post_setup again (a new mtime
    alone) and its Electron app's npm adds a debug log at each login;
    reflector.service, left enabled, rewrites the mirrorlist.  Only on a
    pearOS baseline (post_setup), the mirrorlist only with reflector's unit
    enabled."""

    POST = "usr/local/bin/post_setup"
    LOGS = "home/default/.npm/_logs"
    MIRRORS = "etc/pacman.d/mirrorlist"
    REFLECTOR = "etc/systemd/system/multi-user.target.wants/reflector.service"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, self.POST, "#!/bin/bash\n")
        put(self.root, f"{self.LOGS}/2026-12-11T05_40_01_123Z-debug-0.log", "0 verbose cli\n")
        put(self.root, self.MIRRORS, "Server = https://geo.mirror.pkgbuild.com/$repo/os/$arch\n")
        (self.root / self.REFLECTOR).parent.mkdir(parents=True)
        os.symlink("/usr/lib/systemd/system/reflector.service", self.root / self.REFLECTOR)

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def login(self):
        put(self.root, f"{self.LOGS}/2026-12-12T06_10_42_456Z-debug-0.log", "0 verbose cli\n")
        self.touch(self.MIRRORS, "Server = https://mirror.example.org/archlinux/$repo/os/$arch\n")

    def test_a_boot(self):
        rc, out = self.compare(lambda: [self.touch(self.POST), self.login()])
        self.assertEqual(rc, 0, out)
        self.assertIn("pearOS: written again at each login", out)
        self.assertIn(f"changed, made or gone: home/*/.npm/_logs/*-debug-0.log {self.MIRRORS}", out)

    def test_old_logs_go(self):
        rc, out = self.compare(lambda: (self.root / self.LOGS / "2026-12-11T05_40_01_123Z-debug-0.log").unlink())
        self.assertEqual(rc, 0, out)

    def test_post_setup_must_keep_its_bytes(self):
        rc, out = self.compare(lambda: self.touch(self.POST, "#!/bin/bash\necho other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.POST}", out)

    def test_other_npm_files_are_held(self):
        rc, out = self.compare(lambda: put(self.root, f"{self.LOGS}/eresolve-report.txt", "x\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {self.LOGS}/eresolve-report.txt", out)

    def test_mirrorlist_without_reflector_is_held(self):
        (self.root / self.REFLECTOR).unlink()
        rc, out = self.compare(self.login)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.MIRRORS}", out)
        self.assertNotIn(f"added: {self.LOGS}", out)

    def test_not_pearos(self):
        (self.root / self.POST).unlink()
        rc, out = self.compare(self.login)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("pearOS", out)
        self.assertIn(f"changed: {self.MIRRORS}", out)
        self.assertIn(f"added: {self.LOGS}/2026-12-12T06_10_42_456Z-debug-0.log", out)


class OpenkylinChurn(unittest.TestCase):
    """openKylin 3.0 SP1's restored boot (the A100, BackShot1
    openkylin-3.0-20261220-183353): the default deployment's /etc and
    /var/lib overlay uppers matched as etc/ and var/, data/root as root/, the
    overlays' work/work scratch; ostree-maintain's system-ovl.conf, kaiming's
    files and a few /etc ones the same bytes again; kare-copy-config.sh's cups
    links made again with the same target; a few with other bytes, the same
    mode and owner.  The usr upper, the lower layers and the rollback
    deployment's overlay directory are held, and nothing of it applies
    without system-ovl.conf.  The uppers are those of system-ovl.conf's
    Mode (here maintain, the A100's), recorded in the manifest; the other
    mode's are held, and with no mode known on both sides none is mapped."""

    C = "ad3fdfa781884d9f210df086aec21e8e16ce20f0b719307d07f2745b536ea85b"
    DEP = f"ostree/deploy/openkylin/deploy/{C}.1"
    OVL = f"ostree/pkgs/ovl-{C}.1"
    ROLLBACK = f"ostree/pkgs/ovl-{C}.0"
    MODE, OTHER = "maintain", "normal"
    ETC = f"{OVL}/etc-ovl/etc-tmpupper"
    VAR = f"{OVL}/var-ovl/var-tmpupper/lib"
    OTHER_ETC = f"{OVL}/etc-ovl/etc-upper"
    OTHER_VAR = f"{OVL}/var-ovl/var-upper/lib"
    CUPS = "var/opt/system/lib/cups/backend/beh"
    BOOT_ID = "var/opt/kaiming/info/last_deferred_cleanup_boot_id"
    AUDIO = "data/root/.log/ukui-volume-control/log/2026-12-20_audio-service.log"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, f"{self.DEP}/usr/lib/os-release", "ID=openkylin\n")
        put(self.root, f"{self.DEP}/invaild path", "test")
        put(self.root, f"{self.DEP}/.log/ukui-biometric-uniauth.log", "start\n")
        put(self.root, "ostree/pkgs/system-ovl.conf", f"[Info]\nMode=x\n\n[General]\nMode={self.MODE}\nNextMode={self.MODE}\n")
        put(self.root, f"{self.ETC}/resolv.dnsmasq.conf", "nameserver 127.0.0.1\n")
        put(self.root, f"{self.ETC}/kylin-config/user.db", "db1")
        put(self.root, f"{self.ETC}/passwd", "root:x:0:0::/root:/bin/bash\n")
        put(self.root, f"{self.OTHER_ETC}/hostname", "a100\n")
        put(self.root, f"{self.OTHER_ETC}/cups/printers.conf", "p1\n")
        put(self.root, f"{self.OTHER_VAR}/dpkg/status", "Package: a\n")
        put(self.root, f"{self.OVL}/etc-ovl/etc-work/work/#d9")
        put(self.root, f"{self.VAR}/lightdm/.cache/ukui-greeter.conf", "a\n")
        (self.root / f"{self.OVL}/var-ovl/var-work/lib/work").mkdir(parents=True)
        put(self.root, f"{self.OVL}/usr-ovl/usr-tmpupper/share/x", "x\n")
        put(self.root, f"{self.ROLLBACK}/etc-ovl/etc-tmpupper/resolv.dnsmasq.conf", "nameserver 127.0.0.1\n")
        put(self.root, "var/opt/kaiming/packages", "pkgs\n")
        put(self.root, self.BOOT_ID, "2c123eab-73f9-42ca-8a7d-c5e358f69e7b")
        put(self.root, self.AUDIO, "one\n")
        (self.root / "data/root/.config/pulse").mkdir(parents=True)
        (self.root / self.CUPS).parent.mkdir(parents=True)
        os.symlink("/usr/lib/cups/backend/beh", self.root / self.CUPS)
        os.utime(self.root / self.CUPS, (1, 1), follow_symlinks=False)

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def relink(self, target="/usr/lib/cups/backend/beh"):
        link = self.root / self.CUPS
        link.unlink()
        os.symlink(target, link)
        t = time.time() + 100
        os.utime(link, (t, t), follow_symlinks=False)

    def boot(self):
        if (self.root / "ostree/pkgs/system-ovl.conf").exists():
            self.touch("ostree/pkgs/system-ovl.conf")
        self.touch(f"{self.DEP}/invaild path")
        self.touch(f"{self.DEP}/.log/ukui-biometric-uniauth.log", "start\nstart\n")
        self.touch(f"{self.ETC}/resolv.dnsmasq.conf")
        self.touch(f"{self.ETC}/kylin-config/user.db", "db2")
        (self.root / f"{self.OVL}/etc-ovl/etc-work/work/#d9").unlink()
        self.touch(f"{self.VAR}/lightdm/.cache/ukui-greeter.conf", "b\n")
        put(self.root, f"{self.VAR}/smartmontools/state~", "s\n")
        put(self.root, "data/root/.config/pulse/cookie", "c\n")
        self.touch("var/opt/kaiming/packages")
        self.touch(self.BOOT_ID, "13887524-e3e8-4e96-b1bf-195e239c25f7")
        self.touch(self.AUDIO, "one\ntwo\n")
        put(self.root, "data/root/.log/ukui-volume-control/log/2026-12-21_audio-service.log", "three\n")
        self.relink()

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"openKylin: the default deployment's {self.MODE} mode overlay uppers ({self.ETC} {os.path.dirname(self.VAR)}) "
                      "matched as etc/ and var/", out)
        for label in ("missing", "added", "changed"):
            self.assertRegex(out, rf"\n{label}: [1-9][0-9]*, of which unexpected: 0\n")

    def held(self, change, line):
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\n{line}\n", out)
        return out

    def test_same_bytes_only(self):
        self.held(lambda: self.touch(f"{self.ETC}/resolv.dnsmasq.conf", "nameserver 1.1.1.1\n"),
                  f"changed: {self.ETC}/resolv.dnsmasq.conf")
        self.held(lambda: self.touch("ostree/pkgs/system-ovl.conf", "[General]\nMode=normal\n"),
                  "changed: ostree/pkgs/system-ovl.conf")
        self.held(lambda: self.touch(f"{self.DEP}/invaild path", "other"), f"changed: {self.DEP}/invaild path")

    def test_cups_links_keep_their_target_and_type(self):
        self.held(lambda: self.relink("/usr/lib/cups/backend/other"), f"changed: {self.CUPS}")

        def as_file():
            (self.root / self.CUPS).unlink()
            put(self.root, self.CUPS, "/usr/lib/cups/backend/beh")
        self.held(as_file, f"changed: {self.CUPS}")

    def test_changed_ones_keep_mode_and_owner(self):
        self.held(lambda: (self.touch(self.BOOT_ID, "x"), os.chmod(self.root / self.BOOT_ID, 0o600)), f"changed: {self.BOOT_ID} (mode 0o100644 -> 0o100600)")
        self.held(lambda: os.chmod(self.root / self.ETC / "kylin-config/user.db", 0o600), f"changed: {self.ETC}/kylin-config/user.db (mode 0o100644 -> 0o100600)")

    def test_own_lists_dont_excuse_loss(self):
        self.held(lambda: (self.root / self.BOOT_ID).unlink(), f"missing: {self.BOOT_ID}")
        self.held(lambda: (self.root / self.CUPS).unlink(), f"missing: {self.CUPS}")

    def test_etc_upper_takes_the_lists_for_etc_only(self):
        self.held(lambda: self.touch(f"{self.ETC}/passwd", "root:x:0:0::/root:/bin/sh\n"), f"changed: {self.ETC}/passwd")

    def test_other_layers_are_held(self):
        self.held(lambda: self.touch(f"{self.OVL}/usr-ovl/usr-tmpupper/share/x", "y\n"), f"changed: {self.OVL}/usr-ovl/usr-tmpupper/share/x")
        self.held(lambda: self.touch(f"{self.OTHER_ETC}/hostname", "b100\n"), f"changed: {self.OTHER_ETC}/hostname")
        self.held(lambda: self.touch(f"{self.ROLLBACK}/etc-ovl/etc-tmpupper/resolv.dnsmasq.conf"),
                  f"changed: {self.ROLLBACK}/etc-ovl/etc-tmpupper/resolv.dnsmasq.conf")
        self.held(lambda: put(self.root, f"{self.ROLLBACK}/etc-ovl/etc-work/work/#e1"), f"added: {self.ROLLBACK}/etc-ovl/etc-work/work/#e1")

    def test_mode_row(self):
        a = self.t / "a.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
        self.assertEqual(M.read_openkylin_mode(str(a)), self.MODE)
        rows, _ = M.read(str(a))
        self.assertNotIn(M.OPENKYLIN_MODE, rows)
        self.assertIn("ostree/pkgs/system-ovl.conf", rows)

    def test_other_modes_uppers_are_held(self):
        # The other mode's upper: pending data (a failed switch's tmpupper)
        # or the user's saved state, never a boot's churn.
        self.held(lambda: (self.boot(), (self.root / self.OTHER_VAR / "dpkg/status").unlink()),
                  f"missing: {self.OTHER_VAR}/dpkg/status")
        self.held(lambda: self.touch(f"{self.OTHER_ETC}/cups/printers.conf", "p2\n"), f"changed: {self.OTHER_ETC}/cups/printers.conf")

    def set_mode(self, mode):
        self.touch("ostree/pkgs/system-ovl.conf", f"[General]\nMode={mode}\nNextMode={mode}\n")

    def test_a_mode_switch_maps_no_upper(self):
        out = self.held(lambda: (self.boot(), self.set_mode(self.OTHER)), f"changed: {self.ETC}/kylin-config/user.db")
        self.assertIn(f"openKylin: the overlays' mode (system-ovl.conf's Mode) {self.MODE} before, {self.OTHER} after, "
                      "so no upper matched as etc/ or var/", out)
        self.assertIn(f"\nadded: {self.VAR}/smartmontools/state~\n", out)

    def compare_rows(self, change, old_row=False, new_row=True):
        """compare, with the baseline's or the restored side's mode row
        taken out (a manifest written before it)."""
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        for path, keep in ((a, old_row), (b, new_row)):
            if not keep:
                lines = path.read_text().splitlines(keepends=True)
                path.write_text("".join(ln for ln in lines if not ln.startswith(M.OPENKYLIN_MODE + "\t")))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def test_a_baseline_without_the_row(self):
        # The restored side's row stands for the baseline's where
        # system-ovl.conf has the baseline's bytes (the A100's run).
        rc, out = self.compare_rows(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"the default deployment's {self.MODE} mode overlay uppers", out)

    def test_a_baseline_without_the_row_and_other_bytes(self):
        # No mode is known for the baseline, and no upper is mapped.
        rc, out = self.compare_rows(lambda: (self.boot(), self.touch("ostree/pkgs/system-ovl.conf",
                                                                       f"[General]\nMode={self.MODE}\n# other\n")))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"\nchanged: {self.ETC}/kylin-config/user.db\n", out)
        self.assertIn(f"mode (system-ovl.conf's Mode) unknown before, {self.MODE} after", out)

    def test_no_row_on_either_side(self):
        rc, out = self.compare_rows(self.boot, new_row=False)
        self.assertEqual(rc, 1, out)
        self.assertIn("mode (system-ovl.conf's Mode) unknown before, unknown after", out)
        self.assertIn(f"\nchanged: {self.ETC}/kylin-config/user.db\n", out)

    def test_not_openkylin(self):
        (self.root / "ostree/pkgs/system-ovl.conf").unlink()
        out = self.held(self.boot, f"changed: {self.CUPS}")
        self.assertNotIn("openKylin", out)
        self.assertIn(f"\nchanged: {self.ETC}/resolv.dnsmasq.conf\n", out)
        self.assertIn(f"\nmissing: {self.OVL}/etc-ovl/etc-work/work/#d9\n", out)
        self.assertIn(f"\nchanged: {self.AUDIO}\n", out)


class OpenkylinUserModeChurn(OpenkylinChurn):
    """OpenkylinChurn on an install past its preinstall stage, booted in
    user mode (system-ovl.conf Mode=normal: system-layer's [etc-N] and
    [var.lib-N]): the live uppers are etc-ovl/etc-upper and
    var-ovl/var-upper/lib; the tmpupper, emptied when maintain mode was
    left, or holding what a failed switch didn't save, is held."""

    MODE, OTHER = "normal", "maintain"
    ETC = f"{OpenkylinChurn.OVL}/etc-ovl/etc-upper"
    VAR = f"{OpenkylinChurn.OVL}/var-ovl/var-upper/lib"
    OTHER_ETC = f"{OpenkylinChurn.OVL}/etc-ovl/etc-tmpupper"
    OTHER_VAR = f"{OpenkylinChurn.OVL}/var-ovl/var-tmpupper/lib"


class PclinuxosChurn(unittest.TestCase):
    """PCLinuxOS's boot (a plain reboot of the pclinuxos guest in runlevel 5,
    2026-12-03): mandrake_everytime's etc/issue, issue.net and boot/config
    link, .autofsck and the greeter's dconf file written again with the same
    bytes; adjtime, dbus-launch's file under / and the on-disk /var/run with
    other bytes; only on a PCLinuxOS baseline (etc/pclinuxos-release)."""

    REMADE = ["etc/issue", "etc/issue.net", ".autofsck", ".cache/dconf/user"]
    OTHER = ["etc/adjtime", ".dbus/session-bus/0123456789abcdef0123456789abcdef-0", "var/run/sshd.pid", "var/run/ConsoleKit/database"]
    RULE = "etc/udev/rules.d/70-persistent-net.rules"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/pclinuxos-release", "PCLinuxOS release 2026 (PCLinuxOS) for x86_64\n")
        for rel in self.REMADE + self.OTHER + [self.RULE, "etc/sysconfig/network", "etc/rc.d/rc.local"]:
            put(self.root, rel, f"{rel}\n")
        put(self.root, "boot/config-6.18.66-pclos1", "#\n")
        os.symlink("config-6.18.66-pclos1", self.root / "boot/config")

    compare = SlackwareChurn.compare
    touch = SlackwareChurn.touch

    def boot(self):
        for rel in self.REMADE:
            self.touch(rel)
        for rel in self.OTHER:
            self.touch(rel, "other\n")
        put(self.root, "var/run/ConsoleKit/inhibit/inhibit.0S2SZ3.pipe", "")
        link = self.root / "boot/config"
        link.unlink()
        os.symlink("config-6.18.66-pclos1", link)
        os.utime(link, (1, 1), follow_symlinks=False)

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("PCLinuxOS: written again at every boot", out)

    def test_remade_must_keep_their_bytes(self):
        for rel in self.REMADE:
            rc, out = self.compare(lambda: self.touch(rel, "other\n"))
            self.assertEqual(rc, 1, out)
            self.assertIn(f"changed: {rel}", out)
            put(self.root, rel, f"{rel}\n")

    def test_var_runs_directories_are_held(self):
        d, user = self.root / "var/run/ConsoleKit", self.root / "var/run/user/0/gnupg"
        user.mkdir(parents=True)
        for what, why in ((lambda: shutil.rmtree(d), "missing: var/run/ConsoleKit"),
                          (lambda: d.chmod(0o700), "changed: var/run/ConsoleKit"),
                          (lambda: (shutil.rmtree(d), put(self.root, "var/run/ConsoleKit", "")), "changed: var/run/ConsoleKit")):
            rc, out = self.compare(what)
            self.assertEqual(rc, 1, out)
            self.assertIn(why, out)
            self.assertNotIn("missing: var/run/ConsoleKit/database", out)
            if d.is_file():
                d.unlink()
            put(self.root, "var/run/ConsoleKit/database", "")
            d.chmod(0o755)
        rc, out = self.compare(lambda: (shutil.rmtree(user), (self.root / "var/run/new/d").mkdir(parents=True), (d / "database").unlink(),
                                        self.touch("var/run/sshd.pid", "4711\n")))
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(lambda: (self.touch("var/run/sshd.pid", "4712\n"), (self.root / "var/run/sshd.pid").chmod(0o600)))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: var/run/sshd.pid (mode 0o100644 -> 0o100600)\n", out)

    def test_the_config_link_must_lead_where_it_did(self):
        def elsewhere():
            (self.root / "boot/config").unlink()
            os.symlink("config-6.18.64-pclos1", self.root / "boot/config")
        rc, out = self.compare(elsewhere)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: boot/config", out)

    def test_the_rest_is_held(self):
        for rel in (self.RULE, "etc/sysconfig/network", "etc/rc.d/rc.local"):
            rc, out = self.compare(lambda: self.touch(rel, "other\n"))
            self.assertEqual(rc, 1, out)
            self.assertIn(f"changed: {rel}", out)
            put(self.root, rel, f"{rel}\n")

    def test_not_pclinuxos(self):
        (self.root / "etc/pclinuxos-release").unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("PCLinuxOS", out)
        self.assertIn("changed: etc/adjtime", out)
        self.assertIn("changed: var/run/sshd.pid", out)


class FreeBsdChurn(unittest.TestCase):
    """FreeBSD's boot (docs/design/freebsd-bs1.md): /var/run on the root file
    system, the saved entropy, dhclient's leases, root's sh history; only on
    a FreeBSD baseline (boot/kernel/kernel).  And its attributes column: a
    changed file flag, extended attribute or ACL is reported as an xattrs
    difference, with what changed."""

    BOOT = ["var/run/dmesg.boot", "var/run/ld-elf.so.hints", "boot/entropy", "var/db/entropy/saved-entropy.1",
            "var/db/dhclient.leases.vtnet0", "root/.sh_history", "entropy", "var/db/pkg/local.sqlite-shm",
            # GhostBSD's (F13): ntpd's PID file, pkg_triggers' writes to the package database.
            "var/db/ntp/ntpd.pid", "var/db/pkg/local.sqlite", "var/db/pkg/local.sqlite-wal",
            # FreeBSD 15's ntpd drift file (the stock-ESP A100 run, 2026-12-18).
            "var/db/ntp/ntpd.drift"]

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in ["boot/kernel/kernel", "etc/rc.conf", "bin/sh"] + self.BOOT:
            put(self.root, rel, f"{rel}\n")
        self.attrs = {}

    def compare(self, change):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        attrs = lambda p: self.attrs.get(os.path.relpath(p, self.root), "-")  # noqa: E731
        with mock.patch.object(M, "xattrs", attrs):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def boot(self):
        for rel in self.BOOT:
            put(self.root, rel, "written at this boot\n")
        put(self.root, "var/run/sshd.pid", "812\n")
        (self.root / "var/db/entropy/saved-entropy.1").unlink()

    def test_a_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("FreeBSD: changed, made or gone at a boot", out)

    def test_the_rest_is_held(self):
        rc, out = self.compare(lambda: put(self.root, "etc/rc.conf", "other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/rc.conf", out)

    def test_ntp_drift_alone_in_its_dir(self):
        rc, out = self.compare(lambda: put(self.root, "var/db/ntp/ntpd.drift", "-12.345\n"))
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(lambda: put(self.root, "var/db/ntp/other", "x\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("var/db/ntp/other", out)

    def test_zfs_exports_new_mtime_alone(self):
        put(self.root, "etc/zfs/exports", "/d\n")
        rc, out = self.compare(lambda: os.utime(self.root / "etc/zfs/exports", (1, 1)))
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(lambda: put(self.root, "etc/zfs/exports", "/other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/zfs/exports", out)

    def test_ufs_sujournal_at_each_mount(self):
        # F7: the restored ufs layout's root .sujournal (newfs -j) differed;
        # a separate UFS mount's (home/) too.  Elsewhere a file of that name
        # is held.
        for rel in (".sujournal", "home/.sujournal", "etc/.sujournal"):
            put(self.root, rel, "journal\n")

        def mount():
            put(self.root, ".sujournal", "replayed\n")
            put(self.root, "home/.sujournal", "replayed\n")
        rc, out = self.compare(mount)
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(lambda: put(self.root, "etc/x/.sujournalx", "x\n"))
        self.assertEqual(rc, 1, out)

    def test_the_boot_pool_layout(self):
        # zfs-bootpool-geli (F11): /boot links into the boot pool, so the
        # kernel, the saved entropy and the pool cache are under bootpool/;
        # and load writes /boot/PROV.eli again for the new provider.
        shutil.rmtree(self.root / "boot")
        for rel in ("kernel/kernel", "entropy", "zfs/zpool.cache", "nda0p4.eli", "loader.conf"):
            put(self.root, f"bootpool/boot/{rel}", f"{rel}\n")
        (self.root / "boot").symlink_to("bootpool/boot")

        def boot():
            for rel in self.BOOT:
                if not rel.startswith("boot/"):
                    put(self.root, rel, "written at this boot\n")
            for rel in ("entropy", "zfs/zpool.cache", "nda0p4.eli"):
                put(self.root, f"bootpool/boot/{rel}", "written again\n")
        rc, out = self.compare(boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("FreeBSD: changed, made or gone at a boot", out)
        self.assertIn("bootpool/boot/*.eli", out)
        rc, out = self.compare(lambda: put(self.root, "bootpool/boot/loader.conf", "other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: bootpool/boot/loader.conf", out)

    def test_eli_backups_held_without_a_boot_pool(self):
        # Outside the boot-pool layout a /boot/*.eli is held.
        put(self.root, "boot/nda0p3.eli", "metadata\n")
        rc, out = self.compare(lambda: put(self.root, "boot/nda0p3.eli", "other\n"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: boot/nda0p3.eli", out)

    def test_not_freebsd(self):
        (self.root / "boot/kernel/kernel").unlink()
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("FreeBSD", out)
        self.assertIn("changed: var/run/dmesg.boot", out)

    def flags(self, value):
        return "bsd.flags=" + base64.b64encode(value.encode()).decode()

    def test_a_lost_flag_is_reported(self):
        self.attrs["bin/sh"] = self.flags("0x20800")
        rc, out = self.compare(lambda: self.attrs.update({"bin/sh": self.flags("0x800")}))
        self.assertEqual(rc, 1, out)
        self.assertIn("xattrs: bin/sh (bsd.flags: b'0x20800' -> b'0x800')", out)

    def test_same_attributes_pass(self):
        self.attrs["bin/sh"] = self.flags("0x800") + ",user.x=" + base64.b64encode(b"v").decode()
        rc, out = self.compare(lambda: None)
        self.assertEqual(rc, 0, out)

    def test_bsd_attrs_off_freebsd(self):
        # Only FreeBSD's python3 takes that branch: elsewhere xattrs() is Linux's.
        self.assertEqual(M.FREEBSD, sys.platform.startswith("freebsd"))


class GcovChurn(unittest.TestCase):
    """gcov's counter files, written at every run of a coverage-built
    program to its build tree's absolute path (PikaOS 4's
    fwupd-detect-cet at each boot, pika-4-20261127-070909): changed or
    added as regular files, expected on any system; gone, or with another
    mode or type, still unexpected."""

    DIR = "workspace/repo-tools/run-upstream-build/fwupd-2.1.6/obj-x86_64-linux-gnu/plugins/cpu/fwupd-detect-cet.p"
    GCDA = f"{DIR}/fu-cpu-helper-cet.c.gcda"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, self.GCDA, "adcg\x01")
        put(self.root, f"{self.DIR}/fu-cpu-helper-cet.c.gcno", "oncg")
        put(self.root, "usr/libexec/fwupd/fwupd-detect-cet", "\x7fELF")

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content):
        p = self.root / rel
        p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def test_counters_rewritten_at_a_boot(self):
        rc, out = self.compare(lambda: self.rewrite(self.GCDA, "adcg\x02 more counters"))
        self.assertEqual(rc, 0, out)
        self.assertIn("gcov: 1 counter files", out)
        self.assertIn("changed: 1, of which unexpected: 0", out)

    def test_new_counters_in_a_tree_already_there(self):
        rc, out = self.compare(lambda: put(self.root, f"{self.DIR}/fu-cpu.c.gcda", "adcg"))
        self.assertEqual(rc, 0, out)
        self.assertIn("added: 1, of which unexpected: 0", out)

    def test_new_counter_tree_is_still_added(self):
        # The counter file is expected; the directories made for it aren't.
        rc, out = self.compare(lambda: put(self.root, "build/obj/x.c.gcda", "adcg"))
        self.assertEqual(rc, 1, out)
        self.assertIn("added: build/obj", out)
        self.assertNotIn("added: build/obj/x.c.gcda", out)

    def test_gone_counters_are_a_loss(self):
        rc, out = self.compare(lambda: (self.root / self.GCDA).unlink())
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {self.GCDA}", out)

    def test_another_mode_is_a_change(self):
        def change():
            self.rewrite(self.GCDA, "adcg\x02")
            os.chmod(self.root / self.GCDA, 0o600)
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.GCDA}", out)

    def test_a_link_in_its_place_is_a_change(self):
        def change():
            (self.root / self.GCDA).unlink()
            os.symlink("elsewhere", self.root / self.GCDA)
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.GCDA}", out)

    def test_only_gcda(self):
        # The compile-time notes beside them and the program itself are held.
        def change():
            self.rewrite(f"{self.DIR}/fu-cpu-helper-cet.c.gcno", "other")
            self.rewrite("usr/libexec/fwupd/fwupd-detect-cet", "other")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.DIR}/fu-cpu-helper-cet.c.gcno", out)
        self.assertIn("changed: usr/libexec/fwupd/fwupd-detect-cet", out)
        self.assertNotIn("gcov:", out)


class FwupdConfMode(unittest.TestCase):
    """fwupd makes its config 0640 at its first start, which
    fwupd-refresh.timer, overdue, brought on at the restored system's boot
    (Xubuntu 26.04.1 on x13, ubuntu-26.04-20261219-073928, R4): that mode
    change alone is expected; any other change of the file is not."""

    CONF = "etc/fwupd/fwupd.conf"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        p = put(self.root, self.CONF, "# use 'man 5 fwupd.conf' for documentation\n[fwupd]\n")
        os.chmod(p, 0o644)
        put(self.root, "etc/fwupd/remotes.d/lvfs.conf", "[fwupd Remote]\n")

    def compare(self, change, xattrs=lambda p: "-"):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
        with mock.patch.object(M, "xattrs", xattrs):
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def chmod(self, mode, rel=None):
        return lambda: os.chmod(self.root / (rel or self.CONF), mode)

    def test_0640_at_fwupds_start(self):
        rc, out = self.compare(self.chmod(0o640))
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 1, of which unexpected: 0", out)
        self.assertIn("fwupd: its start made etc/fwupd/fwupd.conf 0640", out)

    def test_another_mode_is_a_change(self):
        for mode in (0o600, 0o644 | 0o002, 0o440, 0o4640):
            with self.subTest(mode=oct(mode)):
                rc, out = self.compare(self.chmod(mode))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {self.CONF}", out)
                self.assertNotIn("fwupd:", out)
                os.chmod(self.root / self.CONF, 0o644)

    def test_from_another_mode_is_a_change(self):
        os.chmod(self.root / self.CONF, 0o664)
        rc, out = self.compare(self.chmod(0o640))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.CONF}", out)

    def test_other_bytes_too_is_a_change(self):
        def change():
            p = self.root / self.CONF
            st = p.stat()
            p.write_text("# use 'man 5 fwupd.conf' for documentation\n[fwupd]\nX\n")
            os.chmod(p, 0o640)
            os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.CONF}", out)

    def test_a_new_mtime_too_is_a_change(self):
        def change():
            p = self.root / self.CONF
            os.chmod(p, 0o640)
            t = time.time() + 100
            os.utime(p, (t, t))
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.CONF}", out)

    def test_another_xattr_too_is_unexpected(self):
        label = "security.selinux=" + base64.b64encode(b"system_u:object_r:etc_t:s0\x00").decode()
        rc, out = self.compare(self.chmod(0o640), xattrs=lambda p: label if p.endswith("fwupd.conf") else "-")
        self.assertEqual(rc, 1, out)
        self.assertIn(f"xattrs: {self.CONF}", out)

    def test_only_fwupd_conf(self):
        rc, out = self.compare(self.chmod(0o640, "etc/fwupd/remotes.d/lvfs.conf"))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/fwupd/remotes.d/lvfs.conf", out)

    def test_rows(self):
        a = ["0o100644", "0", "0", "51", "1773310113000000000", "a25bd457", "-"]
        ok = lambda b: M.fwupd_conf_ok("changed", self.CONF, {self.CONF: a}, {self.CONF: b})
        self.assertTrue(ok(["0o100640", *a[1:]]))
        self.assertFalse(ok(["0o100640", "0", "1", *a[3:]]))
        self.assertFalse(ok(["0o120777", *a[1:]]))
        self.assertFalse(M.fwupd_conf_ok("added", self.CONF, {self.CONF: a}, {self.CONF: ["0o100640", *a[1:]]}))


class AptListchangesTimer(unittest.TestCase):
    """apt-listchanges.timer, hourly, ran apt-listchanges.service at the
    restored system's boot, which populates its database and disables the
    timer (SparkyLinux 8.4 on a100, sparky-8.4-20261220-050955): the link
    gone and new bytecode of the package's modules are expected, only with
    a sign that the service ran."""

    LINK = "etc/systemd/system/timers.target.wants/apt-listchanges.timer"
    PKG = "usr/lib/python3/dist-packages/apt_listchanges"
    PYC = f"{PKG}/__pycache__/populate_database.cpython-313.pyc"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "usr/lib/systemd/system/apt-listchanges.service", "[Service]\nType=oneshot\n")
        put(self.root, "usr/lib/systemd/system/apt-listchanges.timer", "[Timer]\nOnCalendar=hourly\n")
        for m in ("populate_database", "ALCConfig", "ALCSeenDb"):
            put(self.root, f"{self.PKG}/{m}.py", "#\n")
        put(self.root, f"{self.PKG}/__pycache__/ALCConfig.cpython-313.pyc", "pyc")
        (self.root / self.LINK).parent.mkdir(parents=True)
        os.symlink("/usr/lib/systemd/system/apt-listchanges.timer", self.root / self.LINK)
        put(self.root, "etc/systemd/system/timers.target.wants/fstrim.timer", "")
        (self.root / "var/lib/apt").mkdir(parents=True)

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def fired(self, *pycs, db=False, unlink=True):
        def change():
            if unlink:
                (self.root / self.LINK).unlink()
            for p in pycs:
                put(self.root, p, "pyc")
            if db:
                put(self.root, "var/lib/apt/listchanges", "db")
        return change

    def test_sparky(self):
        rc, out = self.compare(self.fired(self.PYC))
        self.assertEqual(rc, 0, out)
        self.assertIn("missing: 1, of which unexpected: 0", out)
        self.assertIn("added: 1, of which unexpected: 0", out)
        self.assertIn("apt-listchanges: its hourly timer ran apt-listchanges.service since the backup "
                      f"({self.PYC} is new), which disabled the timer: {self.LINK} gone and 1 new bytecode files in "
                      f"{self.PKG}/__pycache__ (their .py in the baseline): expected", out)

    def test_by_its_database(self):
        other = f"{self.PKG}/__pycache__/ALCSeenDb.cpython-313.pyc"
        rc, out = self.compare(self.fired(other, db=True))
        self.assertEqual(rc, 0, out)
        self.assertIn("(its database var/lib/apt/listchanges was written)", out)

    def test_link_gone_with_no_sign_of_the_run(self):
        rc, out = self.compare(self.fired())
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {self.LINK}", out)
        self.assertNotIn("apt-listchanges:", out)

    def test_pyc_with_the_link_still_there(self):
        rc, out = self.compare(self.fired(self.PYC, unlink=False))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {self.PYC}", out)

    def test_pyc_with_no_source(self):
        stray = f"{self.PKG}/__pycache__/other.cpython-313.pyc"
        rc, out = self.compare(self.fired(self.PYC, stray))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {stray}", out)
        self.assertNotIn(f"added: {self.PYC}", out)

    def test_a_changed_pyc(self):
        def change():
            self.fired(self.PYC)()
            put(self.root, f"{self.PKG}/__pycache__/ALCConfig.cpython-313.pyc", "other")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.PKG}/__pycache__/ALCConfig.cpython-313.pyc", out)

    def test_another_timer_gone(self):
        def change():
            self.fired(self.PYC)()
            (self.root / "etc/systemd/system/timers.target.wants/fstrim.timer").unlink()
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("missing: etc/systemd/system/timers.target.wants/fstrim.timer", out)
        self.assertNotIn(f"missing: {self.LINK}", out)

    def test_no_service_in_the_baseline(self):
        (self.root / "usr/lib/systemd/system/apt-listchanges.service").unlink()
        rc, out = self.compare(self.fired(self.PYC))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {self.LINK}", out)

    def test_a_pyc_directory_made(self):
        shutil.rmtree(self.root / self.PKG / "__pycache__")
        rc, out = self.compare(self.fired(self.PYC))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {self.PKG}/__pycache__", out)
        self.assertNotIn(f"added: {self.PYC}", out)


class CachyosMirrors(unittest.TestCase):
    """cachyos-rate-mirrors.timer, overdue in an older backup, rates the
    mirrors at the restored system's first boot (x13, cachyos-20261116-163026
    on 2027-01-02): its `install --backup` renames each list to LIST-backup,
    which so proves what was restored.  Only with that proof is a changed
    list expected, and nothing else in etc/pacman.d."""

    D = "etc/pacman.d"
    LISTS = ("mirrorlist", "cachyos-mirrorlist", "cachyos-v3-mirrorlist", "cachyos-v4-mirrorlist")
    LINK = "etc/systemd/system/timers.target.wants/cachyos-rate-mirrors.timer"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "usr/bin/cachyos-rate-mirrors", "#!/usr/bin/env bash\n")
        put(self.root, f"{self.D}/gnupg/trustdb.gpg", "trust")
        for i, n in enumerate(self.LISTS):
            p = put(self.root, f"{self.D}/{n}", f"Server = https://old/{n}\n")
            os.utime(p, ns=(0, 1794845330900473817 + i))
        (self.root / self.LINK).parent.mkdir(parents=True)
        os.symlink("/usr/lib/systemd/system/cachyos-rate-mirrors.timer", self.root / self.LINK)

    def rate(self, *names):
        for n in names or self.LISTS:
            p = self.root / self.D / n
            p.rename(f"{p}-backup")
            put(self.root, f"{self.D}/{n}", f"Server = https://new/{n}\n")

    def compare(self, change):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def refused(self, change, *lines):
        """CHANGE fails the comparison, for LINES and nothing else."""
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        found = [ln for ln in out.splitlines() if re.match(r"(missing|added|changed): \D", ln)]
        self.assertEqual(sorted(found), sorted(lines), out)

    def test_rated(self):
        rc, out = self.compare(self.rate)
        self.assertEqual(rc, 0, out)
        self.assertIn("CachyOS: cachyos-rate-mirrors wrote " + " ".join(f"{self.D}/{n}" for n in self.LISTS), out)
        self.assertIn("added: 4, of which unexpected: 0", out)
        self.assertIn("changed: 4, of which unexpected: 0", out)

    def test_rated_in_part(self):
        """The script stops at the first rating that fails."""
        rc, out = self.compare(lambda: self.rate("mirrorlist"))
        self.assertEqual(rc, 0, out)

    def test_rated_before_the_backup_too(self):
        for n in self.LISTS:
            put(self.root, f"{self.D}/{n}-backup", "older\n")
        rc, out = self.compare(self.rate)
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 8, of which unexpected: 0", out)

    def test_changed_with_no_backup(self):
        m = f"{self.D}/mirrorlist"
        self.refused(lambda: put(self.root, m, "other\n"), f"changed: {m}")

    def test_a_backup_that_is_not_the_baselines(self):
        """Other bytes, or another mtime alone: a restore's fault, or a second run."""
        m = f"{self.D}/mirrorlist"

        def bytes_(): put(self.root, f"{m}-backup", "damaged\n")
        def mtime(): os.utime(self.root / f"{m}-backup", ns=(0, 1))
        for spoil in (bytes_, mtime):
            with self.subTest(spoil=spoil.__name__):
                def change():
                    self.rate()
                    spoil()
                self.refused(change, f"changed: {m}", f"added: {m}-backup")
            shutil.rmtree(self.t / "root")
            self.setUp()

    def test_a_list_with_another_mode(self):
        def change():
            self.rate()
            (self.root / self.D / "mirrorlist").chmod(0o600)
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.D}/mirrorlist (mode", out)

    def test_a_list_gone(self):
        m = f"{self.D}/mirrorlist"

        def change():
            self.rate()
            (self.root / m).unlink()
        self.refused(change, f"missing: {m}", f"added: {m}-backup")

    def test_nothing_else_there(self):
        """The same run's boot changed gnupg/trustdb.gpg: not this script's."""
        def change():
            self.rate()
            put(self.root, f"{self.D}/gnupg/trustdb.gpg", "trusT")
            put(self.root, f"{self.D}/other-backup")
        self.refused(change, f"changed: {self.D}/gnupg/trustdb.gpg", f"added: {self.D}/other-backup")

    def test_without_the_script_or_its_timer(self):
        for gone in ("usr/bin/cachyos-rate-mirrors", self.LINK):
            with self.subTest(gone=gone):
                (self.root / gone).unlink()
                self.refused(lambda: self.rate("mirrorlist"), f"changed: {self.D}/mirrorlist", f"added: {self.D}/mirrorlist-backup")
            shutil.rmtree(self.t / "root")
            self.setUp()


class XfsScrubAll(unittest.TestCase):
    """Debian 13's xfs_scrub_all.timer, overdue since the backup, fired at the
    restored system's first boot, and Python wrote the bytecode of what the
    script imports (lib-debian13, debian-13-20261116-151543: 62 files on g3,
    2026-12-17; x13, 2027-01-02): expected (user, 2027-01-02), and nothing
    wider."""

    SITE = "usr/lib/python3.13/__pycache__/sitecustomize.cpython-313.pyc"
    SIGNAL = "usr/lib/python3.13/__pycache__/signal.cpython-313.pyc"
    DBUS = "usr/lib/python3/dist-packages/dbus/__pycache__/bus.cpython-313.pyc"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for p in M.SCRUB_NEEDS:
            put(self.root, p, "#\n")
        self.link(M.SCRUB_TIMER_LINK, f"/usr/lib/systemd/system/{M.SCRUB_TIMER}")
        put(self.root, M.SCRUB_STAMP)
        self.touch(1794841566)
        for pyc, py in M.SCRUB_PYC.items():
            (self.root / pyc).parent.mkdir(parents=True, exist_ok=True)
            if pyc != self.SITE:
                put(self.root, py, f"# {py}\n")
        self.link(M.SCRUB_PYC[self.SITE], "/etc/python3.13/sitecustomize.py")
        put(self.root, "usr/lib/python3.13/ftplib.py", "#\n")

    def link(self, rel, target):
        (self.root / rel).parent.mkdir(parents=True, exist_ok=True)
        os.symlink(target, self.root / rel)

    def touch(self, when):
        os.utime(self.root / M.SCRUB_STAMP, (when, when))

    def compare(self, change, os_id="debian", dumps=True):
        """M.compare before and after CHANGE; the rows' owner made root's."""
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        layout = self.t / "layout.json"
        layout.write_text(json.dumps({"os": {"id": os_id}, "storage": {}}))
        for out, step in ((a, lambda: None), (b, change)):
            step()
            with mock.patch.object(M, "xattrs", lambda p: "-"):
                M.write(str(self.root), str(out))
            rows = [l.split("\t") for l in out.read_text().splitlines()]
            out.write_text("".join("\t".join(r if r[0].startswith("/") else [*r[:2], "0", "0", *r[4:]]) + "\n" for r in rows))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b), lvm=(str(layout), str(layout)) if dumps else None)
        return rc, buf.getvalue()

    def fired(self, *more, stamp=True, pycs=None):
        """The boot: the timer's stamp, the bytecode, and MORE's changes."""
        def change():
            if stamp:
                self.touch(1797517179)
            for p in M.SCRUB_PYC if pycs is None else pycs:
                put(self.root, p, "pyc")
            for f in more:
                f()
        return change

    def fails(self, change, *lines, **kw):
        rc, out = self.compare(change, **kw)
        self.assertEqual(rc, 1, out)
        for l in lines:
            self.assertIn(l, out)
        return out

    def test_the_modules(self):
        self.assertEqual(len(M.SCRUB_PYC), 62)
        self.assertEqual(M.SCRUB_PYC[self.DBUS], "usr/lib/python3/dist-packages/dbus/bus.py")

    def test_debian(self):
        rc, out = self.compare(self.fired())
        self.assertEqual(rc, 0, out)
        self.assertIn("added: 62, of which unexpected: 0\n", out)
        self.assertIn("xfs_scrub_all: its timer fired since the backup", out)
        self.assertIn("their .py the baseline's: 62\n", out)

    def test_timer_not_fired(self):
        out = self.fails(self.fired(stamp=False), f"added: {self.SIGNAL}\n", "added: 62, of which unexpected: 62\n")
        self.assertNotIn("xfs_scrub_all:", out)

    def test_stamp_older_or_gone(self):
        self.fails(self.fired(lambda: self.touch(1794841000)), f"added: {self.SIGNAL}\n")
        self.touch(1794841566)
        for p in M.SCRUB_PYC:
            (self.root / p).unlink()
        self.fails(self.fired((self.root / M.SCRUB_STAMP).unlink), f"added: {self.SIGNAL}\n")

    def test_another_os(self):
        for os_id in ("ubuntu", "sparky", None):
            with self.subTest(os_id):
                self.fails(self.fired(), f"added: {self.SIGNAL}\n", os_id=os_id)
                for p in M.SCRUB_PYC:
                    (self.root / p).unlink()
                self.touch(1794841566)

    def test_no_dumps(self):
        """bs1-d7's round trip compares without them: strict, as it was."""
        self.fails(self.fired(), f"added: {self.SIGNAL}\n", dumps=False)

    def test_no_such_job(self):
        for p in (*M.SCRUB_NEEDS, M.SCRUB_TIMER_LINK):
            with self.subTest(p):
                self.doCleanups()
                self.setUp()
                (self.root / p).unlink()
                self.fails(self.fired(), f"added: {self.SIGNAL}\n")

    def test_another_module(self):
        """A .pyc of a module the job doesn't import, its .py there or not, or
        another Python's or an -O one."""
        others = ["usr/lib/python3.13/__pycache__/ftplib.cpython-313.pyc", "usr/lib/python3.13/__pycache__/stray.cpython-313.pyc",
                  "usr/lib/python3.13/__pycache__/signal.cpython-312.pyc", "usr/lib/python3.13/__pycache__/signal.cpython-313.opt-1.pyc",
                  "usr/lib/python3.13/signal.pyc", "opt/app/__pycache__/main.cpython-313.pyc"]
        (self.root / "opt/app/__pycache__").mkdir(parents=True)
        out = self.fails(self.fired(pycs=[*M.SCRUB_PYC, *others]), *(f"added: {p}\n" for p in others),
                         "added: 68, of which unexpected: 6\n")
        self.assertNotIn(f"added: {self.SIGNAL}\n", out)

    def test_another_new_file(self):
        self.fails(self.fired(lambda: put(self.root, "usr/lib/python3.13/evil.py")), "added: usr/lib/python3.13/evil.py\n",
                   "added: 63, of which unexpected: 1\n")

    def test_source_changed(self):
        src = M.SCRUB_PYC[self.SIGNAL]
        self.fails(self.fired(lambda: put(self.root, src, "other\n")), f"changed: {src}\n", f"added: {self.SIGNAL}\n",
                   "added: 62, of which unexpected: 1\n")

    def test_source_gone(self):
        src = M.SCRUB_PYC[self.SIGNAL]
        self.fails(self.fired((self.root / src).unlink), f"missing: {src}\n", f"added: {self.SIGNAL}\n")

    def test_source_not_in_the_baseline(self):
        src = self.root / M.SCRUB_PYC[self.SIGNAL]
        src.unlink()
        self.fails(self.fired(), f"added: {self.SIGNAL}\n", "added: 62, of which unexpected: 1\n")

    def test_symlinked_source_moved(self):
        src = M.SCRUB_PYC[self.SITE]

        def move():
            (self.root / src).unlink()
            self.link(src, "/tmp/sitecustomize.py")
        self.fails(self.fired(move), f"changed: {src}\n", f"added: {self.SITE}\n")

    def test_existing_pyc_changed_or_gone(self):
        put(self.root, self.SIGNAL, "old")
        self.fails(self.fired(), f"changed: {self.SIGNAL}\n")
        put(self.root, self.SIGNAL, "old")
        self.fails(self.fired((self.root / self.SIGNAL).unlink, pycs=[]), f"missing: {self.SIGNAL}\n")

    def test_another_file_changed_or_gone(self):
        for p in (M.SCRUB_NEEDS[0], "usr/lib/python3.13/ftplib.py"):
            put(self.root, p, "#\n")
            self.fails(self.fired(lambda: put(self.root, p, "other\n")), f"changed: {p}\n")
            self.fails(self.fired((self.root / p).unlink), f"missing: {p}\n")

    def test_not_a_plain_root_file(self):
        def chmod():
            (self.root / self.SIGNAL).chmod(0o666)
        self.fails(self.fired(chmod), f"added: {self.SIGNAL}\n")
        (self.root / self.SIGNAL).unlink()

        def symlink():
            self.link(self.SIGNAL, "/tmp/x")
        self.fails(self.fired(symlink, pycs=[]), f"added: {self.SIGNAL}\n")
        row = lambda uid: {self.SIGNAL: ["0o100644", uid, "0", "3", "1", "ab", "-"], M.SCRUB_PYC[self.SIGNAL]: ["0o100644", "0", "0", "3", "1", "cd", "-"]}
        self.assertTrue(M.scrub_ok("added", self.SIGNAL, row("0"), row("0")))
        self.assertFalse(M.scrub_ok("added", self.SIGNAL, row("0"), row("1000")))

    def test_a_pycache_directory_made(self):
        d = str(Path(self.DBUS).parent)
        shutil.rmtree(self.root / d)
        self.fails(self.fired(), f"added: {d}\n", "added: 63, of which unexpected: 1\n")


def acl(uid, user=7, named=5, group=5, mask=5, other=0, *more):
    """A system.posix_acl_access value: USER_OBJ, USER uid, GROUP_OBJ, MASK,
    OTHER (and MORE (tag, perm, id))."""
    u = 0xFFFFFFFF
    ents = [(0x01, user, u), (0x02, named, uid), (0x04, group, u), (0x10, mask, u), (0x20, other, u), *more]
    return struct.pack("<I", 2) + b"".join(struct.pack("<HHI", *e) for e in sorted(ents))


class UdisksMedia(unittest.TestCase):
    """udisksd's automount left /media/root, empty, root's, drwxr-x---+ with
    an ACL granting uid 0 r-x (SparkyLinux 8.4 on a100,
    sparky-8.4-20261220-050955): a new media/USER like that is expected for
    a user of the restored passwd, or root."""

    # The restored SparkyLinux 8.4's media/root, its manifest row's ACL:
    # user::rwx, user:0:r-x, group::r-x, mask::r-x, other::---.
    SPARKY_ACL = "AgAAAAEABwD/////AgAFAAAAAAAEAAUA/////xAABQD/////IAAAAP////8="

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/passwd", "root:x:0:0:root:/root:/bin/bash\nm:x:1000:1000:m:/home/m:/bin/bash\n")
        (self.root / "media").mkdir()
        self.acls = {}

    def xattrs(self, p):
        rel = os.path.relpath(p, self.root)
        v = self.acls.get(rel)
        return "-" if v is None else f"system.posix_acl_access={base64.b64encode(v).decode()}"

    def compare(self, change, owner="0\t0", passwd=True):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", self.xattrs):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        # Made by root, as udisksd makes it: the tests run as a user.
        lines = b.read_text().splitlines(keepends=True)
        out = []
        for ln in lines:
            f = ln.split("\t")
            if f[0].startswith("media/") and len(f) > 3:
                f[2:4] = owner.split("\t")
            if f[0] == M.PASSWD_USERS and not passwd:
                continue
            out.append("\t".join(f))
        b.write_text("".join(out))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def made(self, name, uid, mode=0o750, value=None):
        def change():
            d = self.root / "media" / name
            d.mkdir()
            os.chmod(d, mode)
            self.acls[f"media/{name}"] = acl(uid) if value is None else value
        return change

    def test_sparky_root(self):
        rc, out = self.compare(self.made("root", 0))
        self.assertEqual(rc, 0, out)
        self.assertIn("added: 1, of which unexpected: 0", out)
        self.assertIn("udisks: media/root, empty, root's, 0750 with an ACL granting uid 0 r-x, is the directory "
                      "udisksd made for root's automounts: expected", out)

    def test_sparky_bytes(self):
        v = base64.b64decode(self.SPARKY_ACL, validate=True)
        self.assertEqual(M.acl_entries(v), [(0x01, 7, 0xFFFFFFFF), (0x02, 5, 0), (0x04, 5, 0xFFFFFFFF),
                                            (0x10, 5, 0xFFFFFFFF), (0x20, 0, 0xFFFFFFFF)])
        self.assertEqual(v, acl(0))
        row = ["0o40750", "0", "0", "4096", "1797748208209194670", "-", f"system.posix_acl_access={self.SPARKY_ACL}"]
        self.assertEqual(M.udisks_media("media/root", {"media/root": row}, {}), ("root", 0))
        rc, out = self.compare(self.made("root", 0, value=v))
        self.assertEqual(rc, 0, out)
        self.assertIn("udisks: media/root, empty, root's, 0750 with an ACL granting uid 0 r-x", out)

    def test_a_user_of_the_passwd(self):
        rc, out = self.compare(self.made("m", 1000))
        self.assertEqual(rc, 0, out)
        self.assertIn("udisks: media/m, empty, root's, 0750 with an ACL granting uid 1000 r-x", out)

    def test_root_with_no_passwd_row(self):
        rc, out = self.compare(self.made("root", 0), passwd=False)
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(self.made("m", 1000), passwd=False)
        self.assertEqual(rc, 1, out)
        self.assertIn("added: media/m", out)

    def test_not_a_user_or_not_theirs(self):
        for name, uid in (("x", 1000), ("m", 1001), ("root", 1000), ("m", 0)):
            with self.subTest(name=name, uid=uid):
                rc, out = self.compare(self.made(name, uid))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"added: media/{name}", out)
                self.assertNotIn("udisks:", out)
                (self.root / "media" / name).rmdir()

    def test_with_contents(self):
        def change():
            self.made("root", 0)()
            (self.root / "media/root/ESP").mkdir()
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("added: media/root", out)
        self.assertNotIn("udisks:", out)

    def test_in_the_baseline(self):
        self.made("root", 0)()
        rc, out = self.compare(lambda: os.chmod(self.root / "media/root", 0o755), owner="0\t0")
        self.assertNotIn("udisks:", out)

    def test_other_mode_owner_or_acl(self):
        cases = [("mode", {"mode": 0o700}, "0\t0"), ("owner", {}, "1000\t0"), ("group", {}, "0\t1000"),
                 ("rwx", {"value": acl(0, 7, 7, 0, 7)}, "0\t0"), ("group ---", {"value": acl(0, 7, 5, 0)}, "0\t0"),
                 ("group rwx", {"value": acl(0, 7, 5, 7, 7)}, "0\t0"), ("mask rwx", {"value": acl(0, 7, 5, 5, 7)}, "0\t0"),
                 ("other r-x", {"value": acl(0, 7, 5, 5, 5, 5)}, "0\t0"), ("named rwx", {"value": acl(0, 7, 7)}, "0\t0"),
                 ("two users", {"value": acl(0, 7, 5, 5, 5, 0, (0x02, 5, 1000))}, "0\t0"),
                 ("bad value", {"value": b"\x02\x00\x00\x00\x01"}, "0\t0"), ("no acl", {"value": b""}, "0\t0")]
        for why, kw, owner in cases:
            with self.subTest(why=why):
                rc, out = self.compare(self.made("root", 0, **kw), owner=owner)
                self.assertEqual(rc, 1, out)
                self.assertIn("added: media/root", out)
                (self.root / "media/root").rmdir()

    def test_not_under_media(self):
        rows = {"mnt/root": ["0o40750", "0", "0", "4096", "1", "-", "system.posix_acl_access=" + base64.b64encode(acl(0)).decode()]}
        self.assertIsNone(M.udisks_media("mnt/root", rows, {}))
        rows = {"media/a/root": rows["mnt/root"]}
        self.assertIsNone(M.udisks_media("media/a/root", rows, {}))

    def test_passwd_row(self):
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(b))
        self.assertEqual(M.read_passwd(str(b)), {"root": 0, "m": 1000})
        rows, _ = M.read(str(b))
        self.assertNotIn(M.PASSWD_USERS, rows)
        self.assertIn("etc/passwd", rows)


class ParrotGreeter(unittest.TestCase):
    """LightDM removes var/lib/lightdm-data/lightdm as it starts and makes it
    when a greeter session runs, and on g3 Parrot's greeter didn't start at
    the restored system's 2 boots of 2 (parrot-7.5-20261227-112214), nor at
    the one second boot tried of a Parrot never restored: that empty
    directory gone is expected on Parrot; anything else about it is not."""

    PARENT = "var/lib/lightdm-data"
    DIR = f"{PARENT}/lightdm"
    ORIGIN = "etc/dpkg/origins/parrot"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/passwd", "root:x:0:0:root:/root:/bin/bash\nlightdm:x:108:113::/var/lib/lightdm:/bin/false\n")
        put(self.root, "etc/dpkg/origins/debian", "Vendor: Debian\n")
        put(self.root, self.ORIGIN, "Vendor: Parrot\n")
        self.make(self.DIR)

    def make(self, rel, mode=0o770):
        d = self.root / rel
        d.mkdir(parents=True)
        os.chmod(d, mode)

    def compare(self, change, owner=("108", "113"), after=("108", "113"), xattrs=lambda p: "-", passwd=True):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", xattrs):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        # Made by LightDM, as its user's: the tests run as another.
        for tsv, ids in ((a, owner), (b, after)):
            out = []
            for ln in tsv.read_text().splitlines(keepends=True):
                f = ln.split("\t")
                if f[0] == self.DIR:
                    f[2:4] = ids
                if f[0] == M.PASSWD_USERS and not passwd:
                    continue
                out.append("\t".join(f))
            tsv.write_text("".join(out))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def gone(self):
        shutil.rmtree(self.root / self.DIR)

    def refused(self, change=None, line=None, **kw):
        rc, out = self.compare(change or self.gone, **kw)
        self.assertEqual(rc, 1, out)
        self.assertIn(line or f"missing: {self.DIR}\n", out)
        self.assertNotIn("Parrot:", out)
        return out

    def test_parrot_on_g3(self):
        rc, out = self.compare(self.gone)
        self.assertEqual(rc, 0, out)
        self.assertIn("missing: 1, of which unexpected: 0", out)
        self.assertIn(f"Parrot: {self.DIR}, empty in the baseline, which LightDM makes anew for each greeter, is gone: expected", out)

    def test_still_there(self):
        rc, out = self.compare(lambda: None)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("Parrot:", out)

    def test_another_system(self):
        (self.root / self.ORIGIN).unlink()
        self.refused()

    def test_the_origin_only_in_the_restored_system(self):
        (self.root / self.ORIGIN).unlink()

        def change():
            self.gone()
            put(self.root, self.ORIGIN, "Vendor: Parrot\n")
        self.refused(change)

    def test_the_parent_gone_too(self):
        out = self.refused(lambda: shutil.rmtree(self.root / self.PARENT))
        self.assertIn(f"missing: {self.PARENT}\n", out)

    def test_the_parent_not_a_directory(self):
        def change():
            shutil.rmtree(self.root / self.PARENT)
            put(self.root, self.PARENT)
        self.refused(change)
        (self.root / self.PARENT).unlink()
        self.make(self.DIR)

        def link():
            shutil.rmtree(self.root / self.PARENT)
            os.symlink("lightdm", self.root / self.PARENT)
        self.refused(link)

    def test_another_path(self):
        for rel in (f"{self.PARENT}/tester", "var/lib/lightdm", f"srv/{self.DIR}"):
            with self.subTest(rel=rel):
                self.make(rel)
                rc, out = self.compare(lambda: shutil.rmtree(self.root / rel))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"missing: {rel}\n", out)
                self.assertNotIn("Parrot:", out)

    def test_another_path_gone_with_it(self):
        self.make(f"{self.PARENT}/tester")

        def change():
            self.gone()
            shutil.rmtree(self.root / self.PARENT / "tester")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {self.PARENT}/tester\n", out)
        self.assertNotIn(f"missing: {self.DIR}\n", out)

    def test_there_with_another_mode_or_owner(self):
        self.refused(lambda: os.chmod(self.root / self.DIR, 0o755), line=f"changed: {self.DIR} (")
        os.chmod(self.root / self.DIR, 0o770)
        self.refused(lambda: None, after=("0", "0"), line=f"changed: {self.DIR} (")

    def test_not_as_lightdm_makes_it_in_the_baseline(self):
        for mode in (0o750, 0o777, 0o1770, 0o2770):
            with self.subTest(mode=oct(mode)):
                os.chmod(self.root / self.DIR, mode)
                self.refused()
                self.make(self.DIR)
        with self.subTest(owner="root"):
            self.refused(owner=("0", "113"))

    def test_xattrs_in_the_baseline(self):
        value = "user.note=" + base64.b64encode(b"x").decode()
        self.refused(xattrs=lambda p: value if p.endswith(self.DIR) else "-")

    def test_no_lightdm_user_known(self):
        self.refused(passwd=False)
        self.make(self.DIR)
        put(self.root, "etc/passwd", "root:x:0:0:root:/root:/bin/bash\n")
        self.refused()

    def test_the_uid_is_the_baselines(self):
        def change():
            self.gone()
            p = self.root / "etc/passwd"
            p.write_text(p.read_text().replace(":108:", ":109:"))
        rc, out = self.compare(change)
        self.assertIn("Parrot:", out)
        self.assertNotIn(f"missing: {self.DIR}\n", out)
        put(self.root, "etc/passwd", "root:x:0:0:root:/root:/bin/bash\nlightdm:x:108:113::/var/lib/lightdm:/bin/false\n")
        self.make(self.DIR)
        self.refused(change, owner=("109", "113"))

    def test_a_file_or_directory_beneath_it_lost(self):
        put(self.root, f"{self.DIR}/state", "x")
        out = self.refused()
        self.assertIn(f"missing: {self.DIR}/state\n", out)
        self.make(f"{self.DIR}/sub")
        out = self.refused()
        self.assertIn(f"missing: {self.DIR}/sub\n", out)

    def test_a_file_beneath_it_lost_alone(self):
        put(self.root, f"{self.DIR}/state", "x")
        self.refused((self.root / self.DIR / "state").unlink, line=f"missing: {self.DIR}/state\n")

    def test_held(self):
        with mock.patch.object(M, "KEPT", [*M.KEPT, "var/lib/lightdm-data/*"]):
            self.refused()

    def test_rows(self):
        d = ["0o40770", "108", "113", "0", "1798370405919783322", "-", "-"]
        parent = ["0o40755", "0", "0", "14", "1798370405919783322", "-", "-"]
        old, new = {self.ORIGIN: ["0o100644"], self.PARENT: parent, self.DIR: d}, {self.PARENT: parent}
        ok = lambda row, label="missing": M.parrot_greeter_ok(label, self.DIR, {**old, self.DIR: row}, new, {"lightdm": 108})
        self.assertTrue(ok(d))
        self.assertFalse(ok(["0o100770", *d[1:]]))
        self.assertFalse(ok(d[:6]))     # a manifest with no xattrs: not known
        self.assertFalse(ok(d, "changed"))


class SnapperFilelist(unittest.TestCase):
    """snapper's comparison of a snapshot pair, kept in the later snapshot's
    directory beside its info.xml: written whenever snapper compares the
    pair, so a boot of the restored system may add it (stick-stacks Q40
    leap16, 20261210b: added .snapshots/3/filelist-2.txt.gz, both snapshots
    in the baseline).  Only that file, only there."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for n in (2, 3):
            put(self.root, f".snapshots/{n}/info.xml", f"<snapshot><num>{n}</num></snapshot>")
            (self.root / f".snapshots/{n}/snapshot").mkdir()
        put(self.root, "etc/hostname", "leap16\n")

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content):
        p = self.root / rel
        p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def test_added_by_a_comparison(self):
        for name in ("filelist-2.txt.gz", "filelist-2.txt"):
            with self.subTest(name=name):
                rc, out = self.compare(lambda: put(self.root, f".snapshots/3/{name}", "x"))
                self.assertEqual(rc, 0, out)
                self.assertIn("added: 1, of which unexpected: 0", out)
                (self.root / ".snapshots/3" / name).unlink()

    def test_another_config_s_snapshots(self):
        put(self.root, "home/.snapshots/7/info.xml", "<snapshot/>")
        rc, out = self.compare(lambda: put(self.root, "home/.snapshots/7/filelist-6.txt.gz", "x"))
        self.assertEqual(rc, 0, out)

    def test_written_again(self):
        put(self.root, ".snapshots/3/filelist-2.txt.gz", "x")
        rc, out = self.compare(lambda: self.rewrite(".snapshots/3/filelist-2.txt.gz", "other"))
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 1, of which unexpected: 0", out)

    def test_gone_is_a_loss(self):
        put(self.root, ".snapshots/3/filelist-2.txt.gz", "x")
        rc, out = self.compare(lambda: (self.root / ".snapshots/3/filelist-2.txt.gz").unlink())
        self.assertEqual(rc, 1, out)
        self.assertIn("missing: .snapshots/3/filelist-2.txt.gz", out)

    def test_only_there(self):
        def change():
            put(self.root, ".snapshots/3/info.xml.bak", "x")
            put(self.root, "etc/filelist-2.txt.gz", "x")
            put(self.root, ".snapshots/3/snapshot/filelist-2.txt.gz", "x")
            put(self.root, ".snapshots/3/filelist-x.txt.gz", "x")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        for p in (".snapshots/3/info.xml.bak", "etc/filelist-2.txt.gz", ".snapshots/3/snapshot/filelist-2.txt.gz",
                  ".snapshots/3/filelist-x.txt.gz"):
            self.assertIn(f"added: {p}", out)


class AlpineMkinitfs(unittest.TestCase):
    """Alpine restored onto NVMe: load adds nvme to mkinitfs.conf's features
    (2026-12-14).  Only that word (or mmc), there, and nothing else of the
    file but its mtime."""

    WAS = 'features="ata base ide scsi usb virtio ext4 lvm"\n'

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, M.MKINITFS_CONF, self.WAS)
        put(self.root, "etc/alpine-release", "3.24.3\n")
        self.disks = {"nvme0n1p3", "mmcblk0p2"}
        if not hasattr(os, "listxattr"):
            # macOS: no os.listxattr (Linux's and FreeBSD's rescue reads them); the
            # word in mkinitfs.conf is what this class checks, not the xattrs column.
            # (Before root_disks' cleanup: test_root_disks_through_the_stack reads it last.)
            p = mock.patch.object(M, "xattrs", lambda p: "-")
            p.start()
            self.addCleanup(p.stop)
        self.addCleanup(setattr, M, "root_disks", M.root_disks)
        M.root_disks = lambda root: self.disks

    def compare(self, text, also=lambda: None):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        p = self.root / M.MKINITFS_CONF
        M.write(str(self.root), str(a))
        p.write_text(text)
        t = time.time() + 100
        os.utime(p, (t, t))
        also()
        M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def test_the_added_word(self):
        for words in ("nvme", "mmc", "nvme mmc"):
            put(self.root, M.MKINITFS_CONF, self.WAS)
            rc, out = self.compare(self.WAS.replace('lvm"', f'lvm {words}"'))
            self.assertEqual(rc, 0, out)
            self.assertIn("changed: 1, of which unexpected: 0", out)
            self.assertIn(f"load added {words!r} to etc/mkinitfs/mkinitfs.conf's features", out)

    def test_the_lines_load_edits(self):
        for was in ("features='ata lvm'\n", "\texport features=\"ata lvm\" # mine\n"):
            put(self.root, M.MKINITFS_CONF, was)
            rc, out = self.compare(was.replace("lvm", "lvm nvme"))
            self.assertEqual(rc, 0, out)

    def test_only_the_word_of_the_roots_disks(self):
        # load adds nvme for an NVMe target alone: on another disk it is a change.
        for disks, words, rc in (({"vda3"}, "nvme", 1), (set(), "nvme", 1), ({"nvme0n1p3"}, "mmc", 1),
                                 ({"nvme0n1p3"}, "nvme mmc", 1), ({"mmcblk0p2"}, "mmc", 0), ({"sda1", "nvme1n1"}, "nvme", 0)):
            with self.subTest(disks=disks, words=words):
                self.disks = disks
                put(self.root, M.MKINITFS_CONF, self.WAS)
                got, out = self.compare(self.WAS.replace('lvm"', f'lvm {words}"'))
                self.assertEqual(got, rc, out)

    def test_root_disks_through_the_stack(self):
        # ROOT on LVM on LUKS on two disks' partitions, as /sys has them.
        sysd = self.t / "sys"
        st = os.stat(self.root).st_dev
        for d in ("dm-1/slaves", "dm-0/slaves", "nvme0n1/nvme0n1p3", "sda/sda2", "by"):
            (sysd / d).mkdir(parents=True)
        (sysd / "dm-1/slaves/dm-0").symlink_to(sysd / "dm-0")
        (sysd / "dm-0/slaves/nvme0n1p3").symlink_to(sysd / "nvme0n1/nvme0n1p3")
        (sysd / "dm-0/slaves/sda2").symlink_to(sysd / "sda/sda2")
        (sysd / "by" / f"{os.major(st)}:{os.minor(st)}").symlink_to(sysd / "dm-1")
        real = self._cleanups[-1][1][2]
        self.assertEqual(real(str(self.root), str(sysd / "by")), {"nvme0n1p3", "sda2"})

    def test_anything_else_is_unexpected(self):
        for text in (self.WAS,                                       # only its mtime
                     self.WAS.replace('lvm"', 'lvm raid"'),          # another word
                     self.WAS.replace('"ata', '"nvme ata'),          # not where load adds it
                     self.WAS.replace(' lvm"', ' nvme"'),            # a word lost
                     self.WAS.replace('lvm"', 'lvm nvme"') + "#\n",  # more than the word
                     self.WAS.replace('lvm"', "lvm  nvme\"")):
            with self.subTest(text=text):
                put(self.root, M.MKINITFS_CONF, self.WAS)
                rc, out = self.compare(text)
                self.assertEqual(rc, 1, out)
                self.assertIn("\nchanged: etc/mkinitfs/mkinitfs.conf", out)
                self.assertNotIn("load added", out)

    def test_mode_and_attributes_are_held(self):
        new = self.WAS.replace('lvm"', 'lvm nvme"')
        rc, out = self.compare(new, lambda: (self.root / M.MKINITFS_CONF).chmod(0o600))
        self.assertEqual(rc, 1, out)
        self.assertIn("\nchanged: etc/mkinitfs/mkinitfs.conf", out)
        # A word the baseline had already isn't an addition of load's.
        put(self.root, M.MKINITFS_CONF, new)
        rc, out = self.compare(new)
        self.assertEqual(rc, 1, out)

    def test_a_list_without_the_row(self):
        # An older list of the restored system: nothing is excused.
        (self.t / "old.tsv").write_text("etc\t0o40755\t0\t0\t0\t0\t-\t-\n")
        self.assertEqual(M.read_mkinitfs(str(self.t / "old.tsv")), {})


class SystemdFirstBoot(unittest.TestCase):
    """A system backed up before it ever finished a boot (no .updated stamp):
    the restored copy's first boot compiles etc/udev/hwdb.bin again and gives
    /tmp the policy's SELinux label (stick-stacks Q40 rocky10-raid5,
    20261210b).  Only those, only that, only then."""

    ROOT_T = b"system_u:object_r:root_t:s0\x00"
    TMP_T = b"system_u:object_r:tmp_t:s0\x00"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, M.HWDB_UPDATE_UNIT, "[Service]\n")
        put(self.root, M.TMPFILES_TMP, "q /tmp 1777 root root 10d\n")
        put(self.root, "etc/udev/hwdb.bin", "KSLPHHRH compiled")
        for d in ("tmp", "var/tmp", "srv"):
            (self.root / d).mkdir(parents=True)
        (self.root / "tmp").chmod(0o1777)
        self.labels = {"tmp": {"security.selinux": self.ROOT_T}}

    def compare(self, change):
        def field(p):
            x = self.labels.get(os.path.relpath(p, self.root), {"security.selinux": b"system_u:object_r:etc_t:s0\x00"})
            return ",".join(f"{k}={base64.b64encode(v).decode()}" for k, v in sorted(x.items())) or "-"
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", field):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content=None):
        p = self.root / rel
        if content is not None:
            p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def boot(self):
        for stamp in M.UPDATE_STAMPS:
            put(self.root, stamp, "# This file was created by systemd-update-done.\n")
        self.rewrite("etc/udev/hwdb.bin")
        self.labels["tmp"] = {"security.selinux": self.TMP_T}

    def fails(self, also, *lines):
        def change():
            self.boot()
            also()
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        bad = out.split("files compared: ")[1].splitlines()[1:]
        self.assertEqual([ln.split(" (")[0] for ln in bad], list(lines), out)

    def test_a_first_boot(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("xattrs: 1, of which unexpected: 0", out)
        self.assertIn("systemd-hwdb-update's first run is expected", out)
        self.assertIn("systemd-tmpfiles' label on /tmp is expected", out)

    def test_hwdb_other_bytes(self):
        self.fails(lambda: self.rewrite("etc/udev/hwdb.bin", "KSLPHHRH other..."), "changed: etc/udev/hwdb.bin")

    def test_hwdb_other_mode(self):
        self.fails(lambda: (self.root / "etc/udev/hwdb.bin").chmod(0o600), "changed: etc/udev/hwdb.bin")

    def test_hwdb_other_label(self):
        self.fails(lambda: self.labels.update({"etc/udev/hwdb.bin": {"security.selinux": self.TMP_T}}), "xattrs: etc/udev/hwdb.bin")

    def test_hwdb_gone(self):
        self.fails((self.root / "etc/udev/hwdb.bin").unlink, "missing: etc/udev/hwdb.bin")

    def test_tmp_other_mode(self):
        self.fails(lambda: (self.root / "tmp").chmod(0o755), "changed: tmp")

    def test_tmp_other_owner(self):
        root = self.t / "b.tsv"
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        rows = root.read_text().splitlines()
        for col in (2, 3):
            with self.subTest(col=col):
                def owned(ln):
                    f = ln.split("\t")
                    if f[0] == "tmp":
                        f[col] = "12345"
                    return "\t".join(f)
                root.write_text("".join(owned(ln) + "\n" for ln in rows))
                buf = io.StringIO()
                with contextlib.redirect_stdout(buf):
                    self.assertEqual(M.compare(str(self.t / "a.tsv"), str(root)), 1)
                self.assertIn("\nchanged: tmp (", buf.getvalue())

    def test_tmp_other_labels(self):
        for label in (b"system_u:object_r:unlabeled_t:s0\x00", b"unconfined_u:object_r:tmp_t:s0\x00", b"system_u:object_r:tmp_t:s0:c1\x00"):
            with self.subTest(label=label):
                self.setUp()
                self.fails(lambda: self.labels.update(tmp={"security.selinux": label}), "xattrs: tmp")

    def test_tmp_label_lost(self):
        self.fails(lambda: self.labels.update(tmp={}), "xattrs: tmp")

    def test_tmp_another_attribute_too(self):
        self.fails(lambda: self.labels["tmp"].update({"system.posix_acl_default": b"x"}), "xattrs: tmp")

    def test_tmp_from_another_label(self):
        self.labels["tmp"] = {"security.selinux": b"system_u:object_r:default_t:s0\x00"}
        self.fails(lambda: None, "xattrs: tmp")

    def test_only_tmp(self):
        self.labels["srv"] = self.labels["var/tmp"] = {"security.selinux": self.ROOT_T}
        self.fails(lambda: self.labels.update({d: {"security.selinux": self.TMP_T} for d in ("srv", "var/tmp")}), "xattrs: srv", "xattrs: var/tmp")

    def test_booted_before_the_backup(self):
        # Either stamp in the baseline: no first boot, both are held.
        for stamp in M.UPDATE_STAMPS:
            with self.subTest(stamp=stamp):
                self.setUp()
                put(self.root, stamp, "x")
                self.fails(lambda: None, "changed: etc/udev/hwdb.bin", "xattrs: tmp")

    def test_not_booted_since(self):
        # No stamp after either: the restore's own doing.
        self.fails(lambda: [(self.root / s).unlink() for s in M.UPDATE_STAMPS], "changed: etc/udev/hwdb.bin", "xattrs: tmp")

    def test_each_by_its_writer(self):
        (self.root / M.HWDB_UPDATE_UNIT).unlink()
        (self.root / M.TMPFILES_TMP).unlink()
        self.fails(lambda: None, "changed: etc/udev/hwdb.bin", "xattrs: tmp")


class BootLabelGained(unittest.TestCase):
    """What the baseline had in /boot or /etc/kernel without a SELinux label
    (Qubes OS's dom0) has none after a restore, also where load's boot stage
    made it again: one gained is a fault, unless a boot relabelled every file
    since (/.autorelabel in the baseline, gone after).  A stale label that
    became the policy's goes on being expected."""

    GRUBENV, KERNEL, MAP, TOKEN = "boot/grub2/grubenv", "boot/vmlinuz-6.12", "boot/System.map-6.12", "etc/kernel/entry-token"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in (self.GRUBENV, self.KERNEL, self.MAP, self.TOKEN):
            put(self.root, rel, "x")
        self.labels = {}

    def label(self, typ, *rels):
        self.labels.update({rel: f"system_u:object_r:{typ}:s0\x00".encode() for rel in rels})

    def compare(self, change, mark=False):
        def field(p):
            x = self.labels.get(os.path.relpath(p, self.root))
            return "-" if x is None else "security.selinux=" + base64.b64encode(x).decode()
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", field):
            if mark:
                put(self.root, M.RELABEL_MARK)
            M.write(str(self.root), str(a))
            if mark:
                (self.root / M.RELABEL_MARK).unlink()
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        out = buf.getvalue()
        return rc, [ln.split(" (")[0] for ln in out.split("files compared: ")[1].splitlines()[1:]], out

    def fails(self, change, *lines):
        rc, bad, out = self.compare(change)
        self.assertEqual((rc, bad), (1, list(lines)), out)

    def passes(self, change, mark=False):
        rc, bad, out = self.compare(change, mark)
        self.assertEqual((rc, bad), (0, []), out)
        return out

    def test_gained(self):
        for typ, rel in (("boot_t", "boot"), ("boot_t", self.KERNEL), ("boot_t", self.GRUBENV), ("system_map_t", self.MAP), ("unlabeled_t", self.KERNEL),
                         ("etc_t", "etc/kernel"), ("etc_t", self.TOKEN), ("boot_t", self.TOKEN)):
            with self.subTest(rel=rel, typ=typ):
                self.setUp()
                self.fails(lambda: self.label(typ, rel), f"xattrs: {rel}")

    def test_gained_by_a_relabelling_boot(self):
        def change():
            self.label("boot_t", "boot", self.KERNEL, self.GRUBENV)
            self.label("system_map_t", self.MAP)
            self.label("etc_t", "etc/kernel", self.TOKEN)
        self.assertIn("xattrs: 6, of which unexpected: 0\n", self.passes(change, mark=True))

    def test_the_policys_for_a_stale_one(self):
        # unlabeled_t is a label too, where it is stored.
        self.label("usr_t", self.KERNEL)
        self.label("modules_object_t", self.MAP)
        self.label("unlabeled_t", self.GRUBENV)
        def change():
            self.label("boot_t", self.KERNEL, self.GRUBENV)
            self.label("system_map_t", self.MAP)
        self.assertIn("xattrs: 3, of which unexpected: 0\n", self.passes(change))

    def test_gained_with_other_bytes(self):
        # The boot stage and a boot write grubenv and entry-token again: no
        # list of their paths excuses the label they came back with.
        def write(rel):
            (self.root / rel).write_text("other bytes")
        self.passes(lambda: write(self.GRUBENV))
        self.setUp()
        self.fails(lambda: (write(self.GRUBENV), self.label("boot_t", self.GRUBENV)), f"xattrs: {self.GRUBENV}")
        self.setUp()
        self.fails(lambda: (write(self.TOKEN), self.label("etc_t", self.TOKEN)), f"changed: {self.TOKEN}", f"xattrs: {self.TOKEN}")

    def test_none_isnt_an_empty_or_a_broken_label(self):
        # As load's no-label and judge.py's label_gained: by the attribute's
        # being there, whatever it says.
        def x(*v):
            return ["0o100644", "0", "0", "1", "1", "aa", *("security.selinux=" + base64.b64encode(b).decode() for b in v)] if v else \
                ["0o100644", "0", "0", "1", "1", "aa", "-"]
        boot = b"system_u:object_r:boot_t:s0\x00"
        self.assertFalse(M.relabeled_boot(self.KERNEL, x(), x(boot)))
        self.assertTrue(M.relabeled_all(self.KERNEL, x(), x(boot)))
        for was in (b"", b"boot_t", b"system_u:object_r:unlabeled_t:s0\x00"):
            with self.subTest(was=was):
                self.assertTrue(M.relabeled_boot(self.KERNEL, x(was), x(boot)))
                self.assertFalse(M.relabeled_boot(self.KERNEL, x(boot), x(was)))


SELINUX = {"security.selinux": b"system_u:object_r:usr_t:s0\x00"}


class CompressProperty(unittest.TestCase):
    """mkfs.btrfs --rootdir --compress leaves files with the compress flag
    (0x4) and no btrfs.compression property; restoring the flag makes the
    kernel write the property.  Expected only so: a regular file, the flag
    before and after, that one attribute gained, an algorithm's name.  The
    flags and attributes are faked per path, so this runs anywhere."""

    FILES = ["usr/bin/a", "usr/bin/b", "usr/lib/c", "etc/d"]

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in self.FILES:
            put(self.root, rel, f"{rel}\n")

    def manifest(self, name, flags=None, xattrs=None):
        """The tree's manifest, with FLAGS ({rel: "0x.."}, else "0x0") and
        XATTRS ({rel: {name: bytes}}, else the SELinux label) as its files'."""
        flags, xattrs = flags or {}, xattrs or {}
        rel = lambda p: os.path.relpath(p, self.root)

        def digest(p, want=False):
            return hashlib.sha256(Path(p).read_bytes()).hexdigest(), flags.get(rel(p), "0x0") if want else None

        def field(p):
            x = {**SELINUX, **xattrs.get(rel(p), {})}
            return ",".join(f"{k}={base64.b64encode(v).decode()}" for k, v in sorted(x.items()))

        out = self.t / name
        with mock.patch.object(M, "digest", digest), mock.patch.object(M, "xattrs", field):
            M.write(str(self.root), str(out))
        return out

    def compare(self, a, b):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rows(self, path):
        return {ln.split("\t")[0]: ln.split("\t") for ln in path.read_text().splitlines()}

    def old_format(self, path):
        """As written before the flags were recorded outside ostree/."""
        path.write_text("".join("\t".join(ln.split("\t")[:8]) + "\n" for ln in path.read_text().splitlines()))
        return path

    def test_flags_recorded_for_every_regular_file(self):
        rows = self.rows(self.manifest("a.tsv", flags={"usr/bin/a": "0x4"}))
        self.assertEqual(rows["usr/bin/a"][8:], ["-", "0x4"])
        self.assertEqual(rows["etc/d"][8:], ["-", "0x0"])
        self.assertEqual(len(rows["usr/bin"]), 8)              # a directory

    def test_real_flags_or_none(self):
        # The real ioctl: a number on Linux, "-" where there are no flags to
        # read (macOS, vfat), never a crash.
        out = self.t / "real.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(out))
        for rel in self.FILES:
            link, fl = self.rows(out)[rel][8:]
            self.assertEqual(link, "-")
            self.assertTrue(fl == "-" or int(fl, 16) >= 0, fl)

    def test_unreadable_file_has_no_flags(self):
        def digest(p, want=False):
            raise PermissionError(13, "Permission denied")
        out = self.t / "a.tsv"
        with mock.patch.object(M, "digest", digest), mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(out))
        self.assertEqual(self.rows(out)["etc/d"][6:], ["unreadable:13", "-", "-", "-"])

    def test_flag_kept_and_property_gained(self):
        flagged = {"usr/bin/a": "0x4", "usr/bin/b": "0x4", "usr/lib/c": "0x4"}
        a = self.manifest("a.tsv", flags=flagged)
        b = self.manifest("b.tsv", flags=flagged, xattrs={
            "usr/bin/a": {"btrfs.compression": b"zstd"}, "usr/bin/b": {"btrfs.compression": b"zlib"},
            "usr/lib/c": {"btrfs.compression": b"lzo"}})
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 0, out)
        self.assertIn("btrfs: 3 regular files with the compress flag and no btrfs.compression property came back with the flag and the property", out)
        self.assertIn("xattrs: 3, of which unexpected: 0", out)
        self.assertNotIn("ostree:", out)

    def test_other_flag_bits_beside_the_compress_flag(self):
        # btrfs's own FS_NOCOMP_FL beside it, after: still the flag, both sides.
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"})
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x404"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 0, out)
        self.assertIn("btrfs: 1 regular files", out)

    def rejected(self, a, b, rel="usr/bin/a"):
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"xattrs: {rel} (", out)
        self.assertIn("xattrs: 1, of which unexpected: 1", out)
        self.assertNotIn("btrfs:", out)
        return out

    def test_no_flag_in_the_baseline(self):
        # A file that inherited compression it never had.
        a = self.manifest("a.tsv")
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x4"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        out = self.rejected(a, b)
        self.assertIn("btrfs.compression: (none) -> b'zstd'", out)

    def test_no_flag_after(self):
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"})
        b = self.manifest("b.tsv", xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        self.rejected(a, b)

    def test_no_flags_to_read(self):
        a = self.manifest("a.tsv", flags={"usr/bin/a": "-"})
        b = self.manifest("b.tsv", flags={"usr/bin/a": "-"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        self.rejected(a, b)

    def test_another_attribute_differs_too(self):
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"})
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x4"}, xattrs={
            "usr/bin/a": {"btrfs.compression": b"zstd", "security.selinux": b"system_u:object_r:unlabeled_t:s0\x00"}})
        self.rejected(a, b)
        b = self.manifest("c.tsv", flags={"usr/bin/a": "0x4"}, xattrs={
            "usr/bin/a": {"btrfs.compression": b"zstd", "user.new": b"1"}})
        self.rejected(a, b)

    def test_value_is_no_algorithm(self):
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"})
        for i, value in enumerate((b"none", b"", b"zstd:3", b"ZSTD")):
            b = self.manifest(f"b{i}.tsv", flags={"usr/bin/a": "0x4"}, xattrs={"usr/bin/a": {"btrfs.compression": value}})
            self.rejected(a, b)

    def test_property_was_there_before(self):
        # Changed, not gained: another algorithm than the source's.
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zlib"}})
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x4"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        self.rejected(a, b)
        # And lost.
        self.rejected(b, self.manifest("c.tsv", flags={"usr/bin/a": "0x4"}))

    def test_directory(self):
        # A directory has no flags in the manifest, so nothing vouches for it.
        a = self.manifest("a.tsv")
        b = self.manifest("b.tsv", xattrs={"usr/bin": {"btrfs.compression": b"zstd"}})
        self.rejected(a, b, "usr/bin")
        # Nor would a row that had them.
        d = ["0o40755", "0", "0", "0", "1", "-", "-", "-", "0x4"]
        f = ["0o100644"] + d[1:]
        gained = f"btrfs.compression={base64.b64encode(b'zstd').decode()}"
        self.assertTrue(M.compress_property(f, f[:6] + [gained] + f[7:]))
        self.assertFalse(M.compress_property(d, d[:6] + [gained] + d[7:]))
        self.assertFalse(M.compress_property(d, f[:6] + [gained] + f[7:]))

    def test_old_format_baseline(self):
        # No flags column in the baseline: the difference stays unexpected,
        # against an after in the new format, and nothing crashes.
        flagged = {"usr/bin/a": "0x4"}
        a = self.old_format(self.manifest("a.tsv", flags=flagged))
        b = self.manifest("b.tsv", flags=flagged, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        self.rejected(a, b)
        # Both old: as before.
        self.rejected(a, self.old_format(b))
        # Nothing else differs between an old baseline and a new after.
        rc, out = self.compare(a, self.manifest("c.tsv", flags={rel: "0x80000" for rel in self.FILES}))
        self.assertEqual(rc, 0, out)
        self.assertNotIn("ostree:", out)

    def test_flag_differences_alone_are_not_reported(self):
        # Outside ostree/ the flags are the filesystem's: gained, lost,
        # unreadable, none of it is a change.
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4", "usr/bin/b": "0x80000", "usr/lib/c": "0x0", "etc/d": "0x10"})
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x0", "usr/bin/b": "0x0", "usr/lib/c": "0x10000004", "etc/d": "-"})
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 0, out)
        self.assertIn("changed: 0, of which unexpected: 0", out)
        self.assertIn("xattrs: 0, of which unexpected: 0", out)
        # No link counts here to have compared.
        self.assertNotIn("ostree:", out)
        self.assertNotIn("btrfs:", out)

    def test_held_path_gets_no_exception(self):
        # rEFInd's files are held as the ESP brought them back.
        put(self.root, "boot/efi/EFI/refind/refind.conf", "timeout 5\n")
        rel = "boot/efi/EFI/refind/refind.conf"
        a = self.manifest("a.tsv", flags={rel: "0x4"})
        b = self.manifest("b.tsv", flags={rel: "0x4"}, xattrs={rel: {"btrfs.compression": b"zstd"}})
        self.rejected(a, b, rel)

    def test_a_changed_file_is_still_a_change(self):
        # The exception is the attribute's alone.
        a = self.manifest("a.tsv", flags={"usr/bin/a": "0x4"})
        (self.root / "usr/bin/a").write_text("other\n")
        b = self.manifest("b.tsv", flags={"usr/bin/a": "0x4"}, xattrs={"usr/bin/a": {"btrfs.compression": b"zstd"}})
        rc, out = self.compare(a, b)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: usr/bin/a", out)
        self.assertIn("xattrs: 1, of which unexpected: 0", out)


class FirstBoot(unittest.TestCase):
    """A system backed up before its first boot (stick-stacks HN4, Q40
    20261210b: the farm's guests run only from overlays or with --snapshot)
    does its first boot's work after the restore.  Ubuntu's (cloud-init's
    first instance, snapd's seeding, multipathd's first start: ubuntu26-luks,
    48 added and 8 changed) only when the baseline has no cloud-init instance
    and the restored system has one; sshd's first host keys (arch-gptauto:
    ed25519 and mldsa44_ed25519) only when the baseline has none; openSUSE's
    sysconfig backups (leap16) as Debian's var/backups."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in ("etc/shadow", "etc/shadow-", "etc/locale.gen", "etc/localtime", "root/.ssh/authorized_keys",
                    "etc/ssh/sshd_config", "etc/hostname", "usr/lib/python3.14/pkgutil.py"):
            put(self.root, rel, f"{rel}\n")
        # What a real system already has, so only the first boot's own paths are new.
        for d in ("etc/lvm", "etc/cloud", "etc/ssh/sshd_config.d", "etc/systemd/system/sockets.target.wants",
                  "home/tester", "usr/lib/locale", "usr/lib/python3.14/email/mime", "var/lib",
                  "var/adm/backup/sysconfig"):
            (self.root / d).mkdir(parents=True)

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content):
        p = self.root / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def ubuntu_first_boot(self, instance=True):
        if instance:
            put(self.root, "var/lib/cloud/instances/iid-datasource-none/sem/config_ssh", "")
        for rel in ("etc/cloud/cloud-init.disabled", "etc/ssh/sshd_config.d/50-cloud-init.conf", "etc/timezone",
                    "etc/multipath/bindings", "home/tester/.ssh/authorized_keys", "usr/lib/locale/locale-archive",
                    "usr/lib/python3.14/__pycache__/pkgutil.cpython-314.pyc",
                    "usr/lib/python3.14/email/mime/__pycache__/base.cpython-314.pyc",
                    "etc/systemd/system/sockets.target.wants/snap.hwctl.hwctl-daemon.hwctl-socket.socket",
                    "root/snap/hwctl/common/x"):
            put(self.root, rel, "new\n")
        for d in ("etc/lvm/archive", "etc/lvm/backup", "root/.cache"):
            (self.root / d).mkdir(parents=True, exist_ok=True)
        for rel in ("etc/shadow", "etc/shadow-", "etc/locale.gen", "etc/localtime", "root/.ssh/authorized_keys",
                    "etc/ssh/ssh_host_ed25519_key", "etc/ssh/ssh_host_ed25519_key.pub"):
            self.rewrite(rel, "other\n")

    def test_ubuntu_first_boot(self):
        put(self.root, "etc/ssh/ssh_host_ed25519_key", "installer's\n")
        put(self.root, "etc/ssh/ssh_host_ed25519_key.pub", "installer's\n")
        rc, out = self.compare(self.ubuntu_first_boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("first boot: cloud-init's first instance", out)

    def test_cloud_init_ran_before_the_backup(self):
        put(self.root, "etc/ssh/ssh_host_ed25519_key", "installer's\n")
        put(self.root, "var/lib/cloud/instances/iid-datasource-none/sem/config_ssh", "")
        rc, out = self.compare(self.ubuntu_first_boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("first boot", out)
        for p in ("etc/shadow", "etc/ssh/ssh_host_ed25519_key", "root/.ssh/authorized_keys"):
            self.assertIn(f"changed: {p}", out)
        self.assertIn("added: etc/cloud/cloud-init.disabled", out)

    def test_no_cloud_init_instance_after(self):
        put(self.root, "etc/ssh/ssh_host_ed25519_key", "installer's\n")
        rc, out = self.compare(lambda: self.ubuntu_first_boot(instance=False))
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/shadow", out)
        self.assertIn("added: usr/lib/python3.14/__pycache__/pkgutil.cpython-314.pyc", out)

    def test_first_boot_holds_the_rest(self):
        def change():
            self.ubuntu_first_boot()
            self.rewrite("etc/hostname", "other\n")
            self.rewrite("etc/ssh/sshd_config", "other\n")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/hostname", out)
        self.assertIn("changed: etc/ssh/sshd_config", out)
        self.assertIn("changed: 7, of which unexpected: 2", out)
        self.assertRegex(out, r"added: \d+, of which unexpected: 0\n")

    def test_sshd_first_host_keys(self):
        def change():
            for k in ("ed25519", "mldsa44_ed25519"):
                put(self.root, f"etc/ssh/ssh_host_{k}_key", "k\n")
                put(self.root, f"etc/ssh/ssh_host_{k}_key.pub", "k\n")
        rc, out = self.compare(change)
        self.assertEqual(rc, 0, out)
        self.assertIn("first boot: the baseline has no SSH host key", out)

    def test_a_kept_host_key_is_held(self):
        put(self.root, "etc/ssh/ssh_host_ed25519_key", "k\n")
        def change():
            self.rewrite("etc/ssh/ssh_host_ed25519_key", "other\n")
            put(self.root, "etc/ssh/ssh_host_mldsa44_ed25519_key", "k\n")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/ssh/ssh_host_ed25519_key", out)
        self.assertIn("added: etc/ssh/ssh_host_mldsa44_ed25519_key", out)

    def test_opensuse_sysconfig_backup(self):
        def change():
            put(self.root, "var/adm/backup/sysconfig/sysconfig-20261210.tar.gz", "x")
            put(self.root, "var/adm/backup/sysconfig/sysconfig_recent_md5", "x")
        rc, out = self.compare(change)
        self.assertEqual(rc, 0, out)



class LvmBackup(unittest.TestCase):
    """LVM's metadata backup and archive (lvm_ok, lvm_groups).  bko-holt before
    fix/lvm-pv-used restored every group one above the source's seqno, and
    the first LVM command at boot archived /etc/lvm/backup/VG and wrote it
    anew (Xubuntu 26.04 on x13, ubuntu-26.04-20261219-073928: "added:
    etc/lvm/archive"; AlmaLinux, Gentoo, Tumbleweed and Rocky on the A100
    the same, hidden by EXPECTED's etc/lvm/archive/* and etc/lvm/backup/*).
    Now a group's files may differ only where the baseline has no backup of
    it, or the dumps (--lvm) name it: a thin pool, a fit (--fitted: sizes that
    changed where load fitted nothing are the restore's fault), a seqno too
    small."""

    ARCHIVED = ("etc/lvm/archive/vg0_00000-1611826341.vg", "etc/lvm/archive/vg0_00001-2042281237.vg")

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, "etc/lvm/lvm.conf", "config {}\n")
        put(self.root, "etc/hostname", "x13\n")

    def rewrite(self, rel, content="seqno = 4\n"):
        p = put(self.root, rel, content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def drift(self, vg="vg0"):
        """What LVM's check_current_backup does to a group at another seqno."""
        for rel in self.ARCHIVED:
            put(self.root, rel.replace("vg0", vg), "archived\n")
        self.rewrite(f"etc/lvm/backup/{vg}")

    @staticmethod
    def group(name, seqno, thin=False, pv=21474836480, ro=False):
        lvs = [{"name": "root", "size_bytes": pv // 2, "status": ["READ", "VISIBLE"] if ro else ["READ", "WRITE", "VISIBLE"],
                "segments": [{"type": "striped", "extent_count": 10}]}]
        if thin:
            lvs.append({"name": "pool", "size_bytes": pv // 4, "segments": [{"type": "thin-pool", "metadata": "pool_tmeta"}]})
        return {"name": name, "seqno": seqno, "physical_volumes": [{"id": f"pv-{name}", "dev_size_bytes": pv, "pe_count": pv // 4194304}],
                "logical_volumes": lvs}

    def dumps(self, src, dst):
        paths = []
        for n, groups in (("layout.json", src), ("after.json", dst)):
            p = self.t / n
            p.write_text(json.dumps({"storage": {"lvm": {"volume_groups": groups}}}))
            paths.append(str(p))
        return tuple(paths)

    def compare(self, change, lvm=None, **kw):
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b), lvm=lvm, **kw)
        return rc, buf.getvalue()

    def test_drift_fails(self):
        """main's bko-holt on x13: the backup the source had, archived and written anew."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(self.drift, self.dumps([self.group("vg0", 3)], [self.group("vg0", 4)]))
        self.assertEqual(rc, 1, out)
        for line in ("added: etc/lvm/archive", "changed: etc/lvm/backup/vg0", *(f"added: {p}" for p in self.ARCHIVED)):
            self.assertIn(line + "\n", out)
        self.assertIn("LVM: vg0: seqno 3 in the source's dump, 4 restored\n", out)

    def test_drift_fails_without_dumps(self):
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(self.drift)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/lvm/backup/vg0\n", out)

    def test_kept_seqno_passes(self):
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(lambda: None, self.dumps([self.group("vg0", 3)], [self.group("vg0", 3)]))
        self.assertEqual(rc, 0, out)

    def test_backup_gone_fails(self):
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(lambda: (self.root / "etc/lvm/backup/vg0").unlink(),
                               self.dumps([self.group("vg0", 3, thin=True)], [self.group("vg0", 9, thin=True)]))
        self.assertEqual(rc, 1, out)
        self.assertIn("missing: etc/lvm/backup/vg0\n", out)

    def test_thin_group(self):
        """vanilla3's vos-root: lvcreate's commits leave it above the source's (10 -> 18)."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 10\n")
        put(self.root, "etc/lvm/archive/vg0_00000-1.vg", "old\n")
        rc, out = self.compare(lambda: (self.drift(), (self.root / "etc/lvm/archive/vg0_00000-1.vg").unlink()),
                               self.dumps([self.group("vg0", 10, thin=True)], [self.group("vg0", 18, thin=True)]))
        self.assertEqual(rc, 0, out)
        self.assertIn("LVM: vg0: seqno 10 in the source's dump, 18 restored; a thin pool, so LVM may write", out)

    def test_fitted_group_and_a_held_one(self):
        """--fit-largest grew vg0's PV: its backup may be written anew; data's may not."""
        for vg in ("vg0", "data"):
            put(self.root, f"etc/lvm/backup/{vg}", "seqno = 3\n")
        lvm = self.dumps([self.group("vg0", 3), self.group("data", 5)], [self.group("vg0", 4, pv=22548578304), self.group("data", 6)])
        rc, out = self.compare(self.drift, lvm, fitted=True)
        self.assertEqual(rc, 0, out)
        self.assertIn("LVM: vg0: seqno 3 in the source's dump, 4 restored; fitted", out)
        self.assertNotIn("fitted nothing", out)
        rc, out = self.compare(lambda: self.drift("data"), lvm, fitted=True)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: etc/lvm/backup/data\n", out)
        self.assertNotIn("etc/lvm/backup/vg0\n", out)

    def test_other_sizes_without_a_fit_excuse_nothing(self):
        """A PV of another size, and an LV, where the restore fitted nothing:
        the group came back wrong, and its line says which it is."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        lv = self.group("vg0", 4)
        lv["logical_volumes"][0]["size_bytes"] -= 4194304
        for other in (self.group("vg0", 4, pv=22548578304), lv):
            rc, out = self.compare(self.drift, self.dumps([self.group("vg0", 3)], [other]))
            self.assertEqual(rc, 1, out)
            self.assertIn("changed: etc/lvm/backup/vg0\n", out)
            self.assertIn("LVM: vg0: seqno 3 in the source's dump, 4 restored; its PV's or LVs' sizes aren't the source's, "
                          "and the restore fitted nothing\n", out)
            for rel in (*self.ARCHIVED, "etc/lvm/archive"):
                p = self.root / rel
                p.rmdir() if p.is_dir() else p.unlink()
            put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")

    def test_command_line_fitted(self):
        """--fitted, bs1-verify's where load's plan says it fitted the layout."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        lvm = self.dumps([self.group("vg0", 3)], [self.group("vg0", 4, pv=22548578304)])
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            self.drift()
            M.write(str(self.root), str(b))
        for args, want in ((["--lvm", *lvm], 1), (["--lvm", *lvm, "--fitted"], 0), (["--fitted"], 1)):
            with mock.patch.object(sys, "argv", ["bs1-manifest", "--compare", str(a), str(b), *args]), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(M.main(), want, args)

    def test_small_seqno(self):
        """A read-only LV's lvchange and vgcfgrestore's commit: seqno 1 lands at 2."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 1\n")
        rc, out = self.compare(self.drift, self.dumps([self.group("vg0", 1, ro=True)], [self.group("vg0", 2, ro=True)]))
        self.assertEqual(rc, 0, out)
        self.assertIn("seqno 1 below load's 2", out)

    def test_no_backup_in_the_baseline(self):
        """An installer's disk whose system never wrote a backup: LVM's first is its own."""
        rc, out = self.compare(lambda: (put(self.root, "etc/lvm/backup/vg0", "seqno = 4\n"), self.drift()))
        self.assertEqual(rc, 0, out)

    def test_one_group_without_a_backup(self):
        """vg0's backup in the baseline, data's not: data's first backup is expected, vg0's rewrite isn't."""
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(lambda: (put(self.root, "etc/lvm/backup/data", "seqno = 2\n"),
                                        put(self.root, "etc/lvm/archive/data_00000-7.vg", "x\n")))
        self.assertEqual(rc, 0, out)
        rc, out = self.compare(self.drift)
        self.assertEqual(rc, 1, out)

    def test_unreadable_dumps_excuse_nothing(self):
        put(self.root, "etc/lvm/backup/vg0", "seqno = 3\n")
        rc, out = self.compare(self.drift, (str(self.t / "nope.json"), str(self.t / "nope2.json")))
        self.assertEqual(rc, 1, out)
        self.assertIn("unreadable, so no group is excused", out)

    def test_command_line(self):
        put(self.root, "etc/lvm/backup/vg0", "seqno = 10\n")
        a, b = self.t / "a.tsv", self.t / "b.tsv"
        lvm = self.dumps([self.group("vg0", 10, thin=True)], [self.group("vg0", 18, thin=True)])
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            self.drift()
            M.write(str(self.root), str(b))
        for args, want in (([], 1), (["--lvm", *lvm], 0), (["--reformatted", "--lvm", *lvm], 0), (["--lvm", *lvm, "--reformatted"], 0)):
            with mock.patch.object(sys, "argv", ["bs1-manifest", "--compare", str(a), str(b), *args]), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(M.main(), want, args)
        with mock.patch.object(sys, "argv", ["bs1-manifest", "--compare", str(a), str(b), "--lvm", lvm[0]]), \
                self.assertRaises(SystemExit):
            M.main()


class KaosLimine(unittest.TestCase):
    """KaOS (docs/design/kaos.md): its ESP is /boot, and the restore
    installs no Limine, so boot/limine/limine.conf (the kernel command line)
    and Limine's binary are held to the baseline's bytes and mtimes (load
    mounts the ESP with the source's tz=, so vfat's stamps come back the
    same); a baseline without them fails; the initramfs images may be
    remade.  Only on a KaOS baseline (linux's 99-linux.hook and its
    dracut-install)."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        for rel in M.KAOS_SOURCE:
            put(self.root, rel, f"{rel}\n")
        put(self.root, "boot/limine/limine.conf", "    cmdline: quiet root=/dev/mapper/luks-U rw\n")
        put(self.root, "boot/limine/BOOTX64.EFI", "MZ limine\n")
        put(self.root, "boot/initramfs-linux.img", "old\n")
        put(self.root, "boot/initramfs-linux-fallback.img", "old\n")

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content):
        p = self.root / rel
        p.write_text(content)
        t = time.time() + 100
        os.utime(p, (t, t))

    def remade(self):
        self.rewrite("boot/initramfs-linux.img", "new\n")
        self.rewrite("boot/initramfs-linux-fallback.img", "new\n")

    def test_restore_remakes_only_the_images(self):
        rc, out = self.compare(self.remade)
        self.assertEqual(rc, 0, out)
        self.assertIn("KaOS: Limine's binary and limine.conf on the ESP at /boot held to the baseline's bytes and mtimes: "
                      "boot/limine/BOOTX64.EFI boot/limine/limine.conf", out)

    def test_mtime_is_compared(self):
        # The same bytes, written again: nothing should write them.
        def change():
            self.remade()
            self.rewrite("boot/limine/limine.conf", "    cmdline: quiet root=/dev/mapper/luks-U rw\n")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: boot/limine/limine.conf", out)

    def test_names_without_regard_to_case(self):
        efi = self.root / "boot/limine/BOOTX64.EFI"
        efi.rename(efi.with_name("bootx64.efi"))
        rc, out = self.compare(self.remade)
        self.assertEqual(rc, 0, out)
        self.assertIn("boot/limine/bootx64.efi", out)

    def test_baseline_without_limine_fails(self):
        # Its ESP not mounted at /boot at the baseline (or no Limine): the
        # cycle would hold nothing, so it fails rather than pass.
        for rel in M.KAOS_KEPT:
            with self.subTest(rel=rel):
                saved = (self.root / rel).read_text()
                (self.root / rel).unlink()
                rc, out = self.compare(self.remade)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"KaOS: the baseline lacks {rel}", out)
                put(self.root, rel, saved)

    def test_command_line_is_compared(self):
        def change():
            self.remade()
            self.rewrite("boot/limine/limine.conf", "    cmdline: quiet rw\n")
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertIn("changed: boot/limine/limine.conf", out)

    def test_limine_gone_is_unexpected(self):
        rc, out = self.compare(lambda: (self.root / "boot/limine/BOOTX64.EFI").unlink())
        self.assertEqual(rc, 1, out)
        self.assertIn("boot/limine/BOOTX64.EFI", out)

    def test_not_kaos(self):
        (self.root / M.KAOS_SOURCE[1]).unlink()
        rc, out = self.compare(self.remade)
        self.assertEqual(rc, 0, out)
        self.assertNotIn("KaOS", out)


class PuppyChurn(unittest.TestCase):
    """Puppy Linux (docs/design/puppy.md, item 8): the tree is the frugal
    install's ext4 at initrd/mnt/dev_save and the ESP at run/puppy/esp.  Its
    boot's own churn is expected (fsckme.flg; in the save folder's upper the
    machine-ids, tmp, initrd/, the pid files in run/ and var/run/,
    run/backshot1.boot; the save folder's work/, which load restores empty;
    and, from the first real run (Thinkpad, 2026-12-12), all of the upper's
    run/ and the files Puppy's boot writes again: PUPPY_BOOT) and load's log
    beside the install's directory, added or written again; nothing else,
    and only on a baseline with a save folder's upper."""

    SAVE = "initrd/mnt/dev_save"
    PUP = "initrd/mnt/dev_save/trixiepup64w"
    UP = "initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/upper"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, f"{self.PUP}/vmlinuz", "kernel\n")
        put(self.root, f"{self.PUP}/puppy_dpupt64w_10.0.12.sfs", "sfs\n")
        put(self.root, f"{self.PUP}/SAVESPEC", "SS_ID=x\n")
        put(self.root, f"{self.SAVE}/fsckme.flg", "")
        put(self.root, "run/puppy/esp/EFI/BOOT/BOOTX64.EFI", "MZ\n")
        put(self.root, f"{self.PUP}/dpupt64wsave/work/work/x", "")
        for rel in ("etc/machine-id", "var/lib/dbus/machine-id", "etc/hosts", "tmp/a", "initrd/x",
                    "run/sshd.pid", "run/avahi-daemon/pid", "run/backshot1-fw.pid", "run/backshot1.boot", "var/run/dbus/pid"):
            put(self.root, f"{self.UP}/{rel}", f"{rel} old\n")
        put(self.root, f"{self.UP}/etc/hostname", "thinkpad\n")

    def compare(self, change):
        a = self.t / "a.tsv"
        b = self.t / "b.tsv"
        with mock.patch.object(M, "xattrs", lambda p: "-"):
            M.write(str(self.root), str(a))
            change()
            M.write(str(self.root), str(b))
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = M.compare(str(a), str(b))
        return rc, buf.getvalue()

    def rewrite(self, rel, content="new\n"):
        put(self.root, rel, content)
        t = time.time() + 100
        os.utime(self.root / rel, (t, t))

    def boot(self):
        for rel in ("etc/machine-id", "var/lib/dbus/machine-id", "initrd/x", "run/sshd.pid", "run/avahi-daemon/pid",
                    "run/backshot1-fw.pid", "run/backshot1.boot", "var/run/dbus/pid"):
            self.rewrite(f"{self.UP}/{rel}")
        (self.root / self.UP / "tmp/a").unlink()
        put(self.root, f"{self.UP}/tmp/.X0-lock", "")
        (self.root / self.SAVE / "fsckme.flg").unlink()
        put(self.root, f"{self.PUP}/fsckme.flg", "")
        shutil.rmtree(self.root / self.PUP / "dpupt64wsave/work/work")
        put(self.root, f"{self.SAVE}/bko-holt/load.log", "log\n")

    def test_a_boot_is_expected(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"Puppy: the save folder's upper ({self.UP}) matched as /", out)

    def test_anything_else_is_not(self):
        for rel in (f"{self.UP}/etc/hosts", f"{self.UP}/etc/hostname", f"{self.PUP}/puppy_dpupt64w_10.0.12.sfs", f"{self.PUP}/vmlinuz",
                    f"{self.PUP}/SAVESPEC", "run/puppy/esp/EFI/BOOT/BOOTX64.EFI"):
            with self.subTest(rel=rel):
                saved = (self.root / rel).read_text()

                def change():
                    self.boot()
                    self.rewrite(rel)
                rc, out = self.compare(change)
                self.assertEqual(rc, 1, out)
                self.assertIn(rel, out)
                self.setUp()
                self.assertEqual((self.root / rel).read_text(), saved)

    def test_no_broader_than_the_list(self):
        # A file in the upper's var/run that isn't a pid file (only run/ is
        # whole), a log in the save folder rather than beside the install,
        # a pid file outside the upper, and neighbours of PUPPY_BOOT's
        # paths: another desktop file, another device, another rc.d file,
        # another cache beside gdk-pixbuf's, another directory in mnt/.
        for rel in (f"{self.UP}/var/run/other.txt", f"{self.PUP}/dpupt64wsave/bko-holt/load.log", f"{self.PUP}/x.pid",
                    f"{self.UP}/root/Desktop/notes.desktop", f"{self.UP}/dev/sda", f"{self.UP}/etc/rc.d/rc.local",
                    f"{self.UP}/usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/2.10.0/other.cache", f"{self.UP}/mnt/data/x",
                    f"{self.PUP}/run/udev/data/b8:0", f"{self.PUP}/etc/rc.d/PUPSTATE"):
            with self.subTest(rel=rel):
                rc, out = self.compare(lambda: (self.boot(), put(self.root, rel, "x\n")))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"added: {rel}", out)
                self.setUp()

    # The first real run's churn (Thinkpad, TrixiePup64 2606, 2026-12-12:
    # puppy-2606-20261212-123716's verify1/compare.txt), by its own paths.
    A100_CHANGED = ["etc/rc.d/PUPSTATE", "etc/rc.d/BOOTCONFIG", "etc/clock", "etc/issue", "etc/keymap", "etc/mousedevice",
                    "etc/modprobe.d/blacklist.conf", "root/Desktop/particon-nvme0n1p1.desktop", "root/Desktop/particon-sda1.desktop",
                    "root/.Xauthority", "dev/null", "run/connman/resolv.conf", "run/cups/certs/0", "run/pipewire/pipewire-0",
                    "run/udev/data/b259:0", "run/udev/tags/systemd/+block:nvme0n1",
                    "usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0/2.10.0/loaders.cache"]

    def a100_baseline(self):
        for rel in self.A100_CHANGED + ["run/udev/watch/1", "root/Desktop/particon-sdb4.desktop"]:
            put(self.root, f"{self.UP}/{rel}", "" if rel == "dev/null" else f"{rel} old\n")
        (self.root / self.UP / "var/run/dbus").mkdir(parents=True, exist_ok=True)
        os.symlink("/var/run/dbus", self.root / self.UP / "run/dbus")
        (self.root / self.UP / "mnt").mkdir()
        os.symlink("/initrd/mnt/dev_save", self.root / self.UP / "mnt/home")

    def a100_boot(self):
        self.boot()
        for rel in self.A100_CHANGED:
            self.rewrite(f"{self.UP}/{rel}", "" if rel == "dev/null" else "new\n")
        put(self.root, f"{self.UP}/etc/DISTRO_SPECS", "DISTRO_VERSION=2606\n")
        put(self.root, f"{self.UP}/run/udev/watch.old/1", "")
        (self.root / self.UP / "run/udev/watch/1").unlink()
        (self.root / self.UP / "root/Desktop/particon-sdb4.desktop").unlink()
        put(self.root, f"{self.UP}/root/Desktop/particon-sdc1.desktop", "")
        for rel, target in (("run/dbus", "var/run/dbus"), ("mnt/home", "/initrd/mnt/dev_save/")):
            (self.root / self.UP / rel).unlink()
            os.symlink(target, self.root / self.UP / rel)

    def test_the_first_real_runs_churn_is_expected(self):
        def counts(out):
            return {k: (int(n), int(u)) for k, n, u in re.findall(r"^(missing|added|changed): (\d+), of which unexpected: (\d+)$", out, re.M)}
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        plain = counts(out)
        self.setUp()
        self.a100_baseline()
        rc, out = self.compare(self.a100_boot)
        self.assertEqual(rc, 0, out)
        # Seen as differences, each of them, and all expected: watch/1 and
        # an icon gone; watch.old/, watch.old/1, an icon and DISTRO_SPECS
        # added; A100_CHANGED and the two links changed.
        self.assertEqual(counts(out), {k: (plain[k][0] + n, 0) for k, n in (("missing", 2), ("added", 4), ("changed", 19))})

    def test_the_first_real_runs_rules_are_the_uppers_own(self):
        # The same churn beside the upper (in the install's directory, not
        # the save folder's upper) is still a difference.
        for rel in ("etc/rc.d/PUPSTATE", "run/udev/data/b259:0", "root/.Xauthority"):
            with self.subTest(rel=rel):
                put(self.root, f"{self.PUP}/{rel}", "old\n")

                def change():
                    self.boot()
                    self.rewrite(f"{self.PUP}/{rel}")
                rc, out = self.compare(change)
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {self.PUP}/{rel}", out)
                self.setUp()

    # A backup of a Puppy an earlier restore made has load's log already,
    # and the next restore writes it again (Thinkpad, 2026-12-12,
    # puppy-2606-20261212-132806: changed initrd/mnt/dev_save/bko-holt/load.log).
    def restored_baseline(self):
        put(self.root, f"{self.SAVE}/bko-holt/load.log", "earlier restore's log\n")

    def reload(self):
        # load writes its log anew (by a rename here).
        self.boot()
        new = put(self.root, f"{self.SAVE}/bko-holt/load.log.new", "this restore's log\n")
        os.replace(new, self.root / self.SAVE / "bko-holt/load.log")
        t = time.time() + 100
        os.utime(self.root / self.SAVE / "bko-holt/load.log", (t, t))

    def test_loads_log_rewritten_is_expected(self):
        self.restored_baseline()
        rc, out = self.compare(self.reload)
        self.assertEqual(rc, 0, out)
        # Seen as a change, which the rule allows.
        self.setUp()
        self.restored_baseline()
        with mock.patch.object(M, "PUPPY_ADDED", []):
            rc, out = self.compare(self.reload)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.SAVE}/bko-holt/load.log", out)

    def test_loads_log_rewritten_only(self):
        # Beside it, the save partition is still held: a changed SAVESPEC
        # is a difference; and load's log gone is a loss.
        self.restored_baseline()

        def savespec():
            self.reload()
            self.rewrite(f"{self.PUP}/SAVESPEC")
        rc, out = self.compare(savespec)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"changed: {self.PUP}/SAVESPEC", out)
        self.assertNotIn(f"changed: {self.SAVE}/bko-holt", out)
        self.setUp()
        self.restored_baseline()

        def gone():
            self.boot()
            (self.root / self.SAVE / "bko-holt/load.log").unlink()
        rc, out = self.compare(gone)
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {self.SAVE}/bko-holt/load.log", out)

    def test_not_without_an_upper(self):
        shutil.rmtree(self.root / self.PUP / "dpupt64wsave")

        def change():
            (self.root / self.SAVE / "fsckme.flg").unlink()
        rc, out = self.compare(change)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("Puppy", out)

    def test_rules(self):
        self.assertEqual(M.puppy_uppers({f"{self.UP}": ["40755"], "initrd/mnt/dev_save/x/upper": ["40755"],
                                         "initrd/mnt/dev_save/a/b/c/dpupt64wsave/upper": ["40755"],
                                         "initrd/mnt/dev_save/fooSave/upper": ["100644"]}), [self.UP])
        self.assertEqual(M.puppy_logical(f"{self.UP}/etc/machine-id", [self.UP]), "etc/machine-id")
        self.assertEqual(M.puppy_logical(f"{self.PUP}/vmlinuz", [self.UP]), f"{self.PUP}/vmlinuz")
        rules = M.puppy_rules(["initrd/mnt/dev_save/pup[1]/save/upper"])
        self.assertIn("initrd/mnt/dev_save/pup[[]1]/save/upper/etc/machine-id", rules)
        self.assertIn("initrd/mnt/dev_save/pup[[]1]/fsckme.flg", rules)
        self.assertIn("initrd/mnt/dev_save/pup[[]1]/save/work/*", rules)
        self.assertIn("initrd/mnt/dev_save/pup[[]1]/save/upper/run/*", rules)
        self.assertIn("initrd/mnt/dev_save/pup[[]1]/save/upper/etc/rc.d/PUPSTATE", rules)
        self.assertNotIn("initrd/mnt/dev_save/pup[[]1]/save/upper/var/run/*", rules)


class EasyosChurn(unittest.TestCase):
    """EasyOS (docs/design/easyos.md): the tree is the working partition at
    mnt/NAME and the FAT at run/easyos/esp.  The session's upper
    (easyos/.session/session1) is matched as /; its boot's own churn, as
    traced in 7.5.3's initrd and rc scripts, is expected (EASYOS_IN_UPPER,
    EASYOS_IN_WD: PUPSTATE, the links rc.sysinit makes again, run/, the
    machine-ids; .fsckme.flg, .easyos-bootcnt, sfs/settings/initrd/, the
    syslog, .session/tempwork, which load restores empty), and load's log
    beside the working directory, GnuPG's directory and releases/, added
    or changed; the boot's per-hardware copies (modprobe.d.PROFILE/,
    asound.*.CARD+pci+ID) with their sources' bytes; nothing else, and only on a baseline with such an upper and
    the FAT.  The partition's name is the baseline's, never assumed."""

    PART = "mnt/nvme0n1p2"
    WD = "mnt/nvme0n1p2/easyos"
    UP = "mnt/nvme0n1p2/easyos/.session/session1"

    def setUp(self):
        self.t = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.t)
        self.root = self.t / "root"
        put(self.root, f"{self.WD}/vmlinuz", "kernel\n")
        put(self.root, f"{self.WD}/initrd", "initrd\n")
        put(self.root, f"{self.WD}/easy.sfs", "sfs\n")
        put(self.root, f"{self.WD}/.zramtl.flg", "0")
        put(self.root, f"{self.WD}/.easyos-bootcnt", "1\n")
        put(self.root, f"{self.WD}/sfs/settings/initrd/CONFIG", "KEYMAP='us'\n")
        put(self.root, f"{self.WD}/sfs/settings/initrd/dmesg.early", "old\n")
        put(self.root, f"{self.WD}/.syslogd.log", "old\n")
        put(self.root, f"{self.WD}/.session/tempwork/work/x", "")
        put(self.root, f"{self.WD}/releases/easy-7.5.3/x", "release\n")
        put(self.root, "run/easyos/esp/EFI/BOOT/BOOTX64.EFI", "MZ\n")
        put(self.root, "run/easyos/esp/limine.conf", "wkg_uuid=x\n")
        for rel in ("etc/rc.d/PUPSTATE", "etc/machine-id", "var/lib/dbus/machine-id", "etc/hosts", "etc/pam.d/login",
                    "etc/clock", "etc/keymap", "run/sshd.pid", "root/.Xauthority"):
            put(self.root, f"{self.UP}/{rel}", f"{rel} old\n")
        put(self.root, f"{self.UP}/etc/hostname", "thinkpad")
        (self.root / self.UP / "var").mkdir(exist_ok=True)
        os.symlink("/tmp/var/cache", self.root / self.UP / "var/cache")
        os.symlink("/mnt/nvme0n1p2/easyos/files", self.root / self.UP / "files")

    compare = PuppyChurn.compare
    rewrite = PuppyChurn.rewrite

    def boot(self):
        for rel in ("etc/rc.d/PUPSTATE", "etc/machine-id", "var/lib/dbus/machine-id", "etc/pam.d/login", "etc/clock",
                    "etc/keymap", "run/sshd.pid", "root/.Xauthority"):
            self.rewrite(f"{self.UP}/{rel}")
        for rel in ("var/cache", "files"):
            target = os.readlink(self.root / self.UP / rel)
            (self.root / self.UP / rel).unlink()
            os.symlink(target, self.root / self.UP / rel)
        put(self.root, f"{self.UP}/run/udev/data/b259:0", "")
        for rel in (".easyos-bootcnt", "sfs/settings/initrd/CONFIG", "sfs/settings/initrd/dmesg.early", ".syslogd.log"):
            self.rewrite(f"{self.WD}/{rel}")
        put(self.root, f"{self.WD}/.syslogd.log.bak1", "rotated\n")
        put(self.root, f"{self.WD}/.fsckme.flg", "nvme0n1p2,ext4,")
        shutil.rmtree(self.root / self.WD / ".session/tempwork/work")
        put(self.root, f"{self.PART}/bko-holt/load.log", "log\n")

    def test_a_boot_is_expected(self):
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn(f"EasyOS: the session's upper ({self.UP}) matched as /", out)
        self.assertNotIn("Puppy:", out)

    def test_anything_else_is_not(self):
        for rel in (f"{self.UP}/etc/hosts", f"{self.UP}/etc/hostname", f"{self.WD}/easy.sfs", f"{self.WD}/vmlinuz",
                    f"{self.WD}/initrd", f"{self.WD}/.zramtl.flg", f"{self.WD}/releases/easy-7.5.3/x",
                    "run/easyos/esp/EFI/BOOT/BOOTX64.EFI", "run/easyos/esp/limine.conf"):
            with self.subTest(rel=rel):
                saved = (self.root / rel).read_text()

                def change():
                    self.boot()
                    self.rewrite(rel)
                rc, out = self.compare(change)
                if rel.endswith("releases/easy-7.5.3/x"):
                    # releases/ may change (a version change or a rollback
                    # writes it), but it may not go.
                    self.assertEqual(rc, 0, out)
                else:
                    self.assertEqual(rc, 1, out)
                    self.assertIn(rel, out)
                self.setUp()
                self.assertEqual((self.root / rel).read_text(), saved)

    def test_losses_are_still_losses(self):
        for rel in (f"{self.WD}/releases/easy-7.5.3/x", f"{self.UP}/etc/hosts", f"{self.WD}/sfs/settings/initrd/CONFIG"):
            with self.subTest(rel=rel):
                def change():
                    self.boot()
                    (self.root / rel).unlink()
                rc, out = self.compare(change)
                if rel.endswith("initrd/CONFIG"):
                    self.assertEqual(rc, 0, out)
                else:
                    self.assertEqual(rc, 1, out)
                    self.assertIn(f"missing: {rel}", out)
                self.setUp()

    def test_no_broader_than_the_list(self):
        # The same churn beside the upper or outside the working directory,
        # load's log in the working directory rather than beside it, and
        # neighbours of the lists' paths.
        for rel in (f"{self.WD}/etc/rc.d/PUPSTATE", f"{self.PART}/.fsckme.flg", f"{self.WD}/bko-holt/load.log",
                    f"{self.UP}/etc/rc.d/rc.local", f"{self.UP}/etc/pam.dx", f"{self.WD}/sfs/other/x",
                    f"{self.WD}/.session/session2/x", f"{self.UP}/root/.gnupgx", f"{self.PART}/lost+found/x"):
            with self.subTest(rel=rel):
                rc, out = self.compare(lambda: (self.boot(), put(self.root, rel, "x\n")))
                self.assertEqual(rc, 1, out)
                self.assertIn(f"added: {rel}", out)
                self.setUp()

    def test_added_only(self):
        # GnuPG's directory (made at a first boot) and a release, added.
        def change():
            self.boot()
            put(self.root, f"{self.UP}/root/.gnupg/pubring.kbx", "")
            put(self.root, f"{self.WD}/releases/easy-7.5.4/x", "")
        rc, out = self.compare(change)
        self.assertEqual(rc, 0, out)

    def test_not_without_the_fat(self):
        shutil.rmtree(self.root / "run/easyos")
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("EasyOS", out)

    def test_another_partition_name(self):
        # An offline dump's name for the working partition (the rescue's,
        # docs/design/easyos.md deviation 8): the rules follow the baseline.
        os.rename(self.root / self.PART, self.root / "mnt/sda2")
        self.PART, self.WD, self.UP = "mnt/sda2", "mnt/sda2/easyos", "mnt/sda2/easyos/.session/session1"
        rc, out = self.compare(self.boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("EasyOS: the session's upper (mnt/sda2/easyos/.session/session1)", out)

    MOD = "etc/modprobe.d.8086:54c8+8086:46d1+"
    SND = "0+pci+8086:54c8"

    def hardware(self):
        # The A100's session after its first boot: 11hardware-profiling's
        # profile and its copy of modprobe.d (made before rc.sysinit's
        # blacklist.conf), 10alsa's profile; no audio copies yet (the first
        # boot's "hardware changed" branch makes none).
        put(self.root, f"{self.UP}/etc/modprobe.d/ModprobeHardwareProfile", "ModprobeHardwareProfile='8086:54c8+8086:46d1+'\n")
        put(self.root, f"{self.UP}/etc/modprobe.d/blacklist.conf", "blacklist pcspkr\n")
        put(self.root, f"{self.UP}/{self.MOD}/ModprobeHardwareProfile", "ModprobeHardwareProfile='8086:54c8+8086:46d1+'\n")
        put(self.root, f"{self.UP}/etc/asound.profile", f"SND_HW_PROFILE='{self.SND}'\n")
        put(self.root, f"{self.UP}/etc/asound.conf", "")
        put(self.root, f"{self.UP}/etc/asound.state", "state\n")
        put(self.root, f"{self.UP}/etc/pulse/default.pa", "load-module x\n")
        put(self.root, f"{self.UP}/root/.config/pulse/cookie", "c")

    def hardware_boot(self, blacklist="blacklist pcspkr\n"):
        # The restored system's second boot on the same hardware.
        self.boot()
        up = self.root / self.UP
        self.rewrite(f"{self.UP}/etc/modprobe.d/ModprobeHardwareProfile", "ModprobeHardwareProfile='8086:54c8+8086:46d1+'\n")
        shutil.rmtree(up / self.MOD)
        shutil.copytree(up / "etc/modprobe.d", up / self.MOD, copy_function=shutil.copy2)
        self.rewrite(f"{self.UP}/etc/modprobe.d/blacklist.conf", blacklist)
        self.rewrite(f"{self.UP}/etc/asound.profile", f"SND_HW_PROFILE='{self.SND}'\n")
        for name in ("asound.conf", "asound.state", "pulse/default.pa"):
            shutil.copy2(up / "etc" / name, up / "etc" / f"{name}.{self.SND}")
        shutil.copytree(up / "root/.config/pulse", up / f"root/.config/pulse.{self.SND}", copy_function=shutil.copy2)

    def test_per_hardware_copies(self):
        # 11hardware-profiling's and 10alsa's copies, as on the A100
        # (2026-12-12): added or changed with their sources' bytes.
        self.hardware()
        rc, out = self.compare(self.hardware_boot)
        self.assertEqual(rc, 0, out)
        self.assertIn("a boot's per-hardware copies", out)
        # blacklist.conf written anew with other bytes: the copy has the
        # baseline's.
        self.setUp()
        self.hardware()
        rc, out = self.compare(lambda: self.hardware_boot("blacklist other\n"))
        self.assertEqual(rc, 0, out)

    def test_per_hardware_copies_counted(self):
        # A copy with other bytes than its source, one with no source, one
        # gone, a neighbour's name, and the same names outside the upper.
        up = self.UP
        cases = (
            (lambda: put(self.root, f"{up}/etc/asound.state.{self.SND}", "other\n"), f"added: {up}/etc/asound.state.{self.SND}"),
            (lambda: put(self.root, f"{up}/{self.MOD}/blacklist.conf", "other\n"), f"added: {up}/{self.MOD}/blacklist.conf"),
            (lambda: put(self.root, f"{up}/{self.MOD}/extra.conf", "x\n"), f"added: {up}/{self.MOD}/extra.conf"),
            (lambda: put(self.root, f"{up}/etc/asound.state.1+pci+8086:54c8", "x\n"), f"added: {up}/etc/asound.state.1+pci+8086:54c8"),
            (lambda: put(self.root, f"{up}/etc/asound.conf.bak", ""), f"added: {up}/etc/asound.conf.bak"),
            (lambda: put(self.root, f"{up}/etc/modprobe.d.custom/blacklist.conf", "blacklist pcspkr\n"),
             f"added: {up}/etc/modprobe.d.custom/blacklist.conf"),
            (lambda: put(self.root, f"{self.WD}/etc/asound.conf.{self.SND}", ""), f"added: {self.WD}/etc/asound.conf.{self.SND}"),
            (lambda: self.rewrite(f"{up}/etc/asound.profile", "SND_HW_PROFILE='0+pci+10de:0fb9'\n"), f"changed: {up}/etc/asound.profile"),
        )
        for i, (extra, want) in enumerate(cases):
            with self.subTest(i=i):
                self.hardware()
                rc, out = self.compare(lambda: (self.hardware_boot(), extra()))
                self.assertEqual(rc, 1, out)
                self.assertIn(want, out)
                self.setUp()
        # A copy the baseline had and the restore lacks.
        self.hardware()
        put(self.root, f"{up}/etc/asound.conf.{self.SND}", "")
        rc, out = self.compare(lambda: (self.hardware_boot(), (self.root / up / f"etc/asound.conf.{self.SND}").unlink()))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"missing: {up}/etc/asound.conf.{self.SND}", out)

    def desktop(self):
        # What the A100's source had from its one X start.
        put(self.root, f"{self.WD}/.XLOADED", "true")
        put(self.root, f"{self.UP}/root/.dbus/session-bus/ff2a-0", "DBUS_SESSION_BUS_ADDRESS=unix:abstract=/tmp/dbus-a\n")
        put(self.root, f"{self.UP}/root/.usb-drive-log-probedisk", "sdb\n")
        put(self.root, f"{self.UP}/root/.usb-drive-log-probepart", "sdb\n")
        put(self.root, f"{self.UP}/var/local/pup_event_frontend_scrn_x", "1920")
        put(self.root, f"{self.UP}/var/local/pup_event_frontend_scrn_y", "1080")
        put(self.root, f"{self.UP}/root/Choices/ROX-Filer/PuppyPin", "pin new\n")
        put(self.root, f"{self.UP}/root/Choices/ROX-Filer/PuppyPinBACKUP", "pin old\n")
        for rel in M.EASYOS_REMADE:
            put(self.root, f"{self.UP}/{rel}", f"{rel} old\n")

    def x_start(self):
        # The restored system's X start: xwin's flag, the session bus, the
        # probes and the screen size (USB drives and display then), the
        # desktop's same-bytes rewrites, .xinitrc's PuppyPin copy.
        self.boot()
        self.rewrite(f"{self.WD}/.XLOADED", "true")
        self.rewrite(f"{self.UP}/root/.dbus/session-bus/ff2a-0", "DBUS_SESSION_BUS_ADDRESS=unix:abstract=/tmp/dbus-b\n")
        self.rewrite(f"{self.UP}/root/.usb-drive-log-probedisk", "sda\nsdb\n")
        self.rewrite(f"{self.UP}/root/.usb-drive-log-probepart", "sda\nsdb\n")
        self.rewrite(f"{self.UP}/var/local/pup_event_frontend_scrn_x", "2560")
        self.rewrite(f"{self.UP}/var/local/pup_event_frontend_scrn_y", "1600")
        for rel in M.EASYOS_REMADE:
            self.rewrite(f"{self.UP}/{rel}", f"{rel} old\n")
        up = self.root / self.UP / "root/Choices/ROX-Filer"
        shutil.copy2(up / "PuppyPin", up / "PuppyPinBACKUP")

    def test_x_start(self):
        # The A100's second verify (2026-12-12), X up since the first.
        self.desktop()
        rc, out = self.compare(self.x_start)
        self.assertEqual(rc, 0, out)
        self.assertIn("root/Choices/ROX-Filer/PuppyPinBACKUP", out)

    def test_x_start_user_state_counted(self):
        # Osmo's preferences and quicksetup's choices with other bytes,
        # PuppyPinBACKUP with neither PuppyPin's bytes, and the probes gone.
        up = self.UP
        cases = (
            (lambda: self.rewrite(f"{up}/root/.osmo/config.xml", "other\n"), f"changed: {up}/root/.osmo/config.xml"),
            (lambda: self.rewrite(f"{up}/var/local/quicksetup-timezone-table-x", "other\n"),
             f"changed: {up}/var/local/quicksetup-timezone-table-x"),
            (lambda: self.rewrite(f"{up}/root/Choices/ROX-Filer/PuppyPinBACKUP", "other\n"),
             f"changed: {up}/root/Choices/ROX-Filer/PuppyPinBACKUP"),
            (lambda: (self.root / up / "root/.usb-drive-log-probedisk").unlink(), f"missing: {up}/root/.usb-drive-log-probedisk"),
            (lambda: put(self.root, f"{up}/root/.dbus/other", "x\n"), f"added: {up}/root/.dbus/other"),
            (lambda: put(self.root, f"{self.WD}/.XLOADEDx", "x"), f"added: {self.WD}/.XLOADEDx"),
        )
        for i, (extra, want) in enumerate(cases):
            with self.subTest(i=i):
                self.desktop()
                rc, out = self.compare(lambda: (self.x_start(), extra()))
                self.assertEqual(rc, 1, out)
                self.assertIn(want, out)
                self.setUp()

    def remade(self, rel, content=None):
        # Written again at a boot: the same bytes (or CONTENT), a new mtime.
        def change():
            self.boot()
            self.rewrite(f"{self.UP}/{rel}", content if content is not None else f"{rel} old\n")
        return self.compare(change)

    def test_boot_copies_with_new_times(self):
        # 15prepare-switch's copies from the initrd and rc.sysinit's and
        # 11hardware-profiling's files: the same bytes, new times.
        for rel in M.EASYOS_REMADE:
            put(self.root, f"{self.UP}/{rel}", f"{rel} old\n")
        rc, out = self.compare(lambda: (self.boot(), [self.rewrite(f"{self.UP}/{r}", f"{r} old\n") for r in M.EASYOS_REMADE]))
        self.assertEqual(rc, 0, out)
        self.setUp()
        for rel in ("usr/sbin/hwclock", "etc/issue"):
            with self.subTest(rel=rel):
                put(self.root, f"{self.UP}/{rel}", f"{rel} old\n")
                rc, out = self.remade(rel, "other bytes\n")
                self.assertEqual(rc, 1, out)
                self.assertIn(f"changed: {self.UP}/{rel}", out)
                self.setUp()
        # Outside the upper, the same names are held.
        put(self.root, f"{self.WD}/etc/issue", "old\n")
        rc, out = self.compare(lambda: (self.boot(), self.rewrite(f"{self.WD}/etc/issue", "old\n")))
        self.assertEqual(rc, 1, out)

    def test_xwin_log(self):
        put(self.root, f"{self.WD}/sfs/settings/xwin.log", "1\n")
        rc, out = self.compare(lambda: (self.boot(), self.rewrite(f"{self.WD}/sfs/settings/xwin.log", "2\nvirtio_gpu\n")))
        self.assertEqual(rc, 0, out)

    def test_lost_found_after_the_running_flag(self):
        # The snapshot held .fsckme.flg: e2fsck's lost+found at the restored
        # first boot is expected; anything in it is not.
        put(self.root, f"{self.WD}/.fsckme.flg", "nvme0n1p2,ext4,")
        rc, out = self.compare(lambda: (self.boot(), (self.root / self.PART / "lost+found").mkdir()))
        self.assertEqual(rc, 0, out)
        self.setUp()
        put(self.root, f"{self.WD}/.fsckme.flg", "nvme0n1p2,ext4,")
        rc, out = self.compare(lambda: (self.boot(), put(self.root, f"{self.PART}/lost+found/#12", "")))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {self.PART}/lost+found/#12", out)

    def test_lost_found_without_the_flag(self):
        rc, out = self.compare(lambda: (self.boot(), (self.root / self.PART / "lost+found").mkdir()))
        self.assertEqual(rc, 1, out)
        self.assertIn(f"added: {self.PART}/lost+found", out)

    def test_rules(self):
        rows = {self.UP: ["40755"], "run/easyos/esp": ["40755"], "mnt/x/.session/session1": ["40755"],
                "mnt/x/a/b/.session/session1": ["40755"], "mnt/y/easyos/.session/session1": ["100644"]}
        self.assertEqual(M.easyos_uppers(rows), [self.UP, "mnt/x/.session/session1"])
        self.assertEqual(M.easyos_uppers({self.UP: ["40755"]}), [])
        exp, added = M.easyos_rules(["mnt/vd[1]/easyos/.session/session1"])
        self.assertIn("mnt/vd[[]1]/easyos/.session/session1/etc/rc.d/PUPSTATE", exp)
        self.assertIn("mnt/vd[[]1]/easyos/.fsckme.flg", exp)
        self.assertIn("mnt/vd[[]1]/easyos/.session/tempwork/*", exp)
        self.assertIn("mnt/vd[[]1]/bko-holt/*", added)
        self.assertIn("mnt/vd[[]1]/easyos/releases/*", added)
        self.assertNotIn("mnt/vd[[]1]/easyos/releases/*", exp)
        exp, _ = M.easyos_rules(["mnt/x/.session/session1"])
        self.assertIn("mnt/x/.fsckme.flg", exp)


if __name__ == "__main__":
    unittest.main()
