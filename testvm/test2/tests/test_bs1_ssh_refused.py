"""backshot1 and a stick whose sshd drops the controller (README.md, "The
stick's sshd takes `backotter` alone").

On g3, 2026-12-27, a cycle stopped at phase2: the driver had looked for the
installed system as root under names the stick had too, the stick's sshd put
a penalty on each refused login (OpenSSH's PerSourcePenalties), and dropped
the next connection, resolve_run's: "Connection closed by 192.168.68.185
port 22", "can't choose a backup".  These check that no try as root goes to a
stick that is up, that what a dropped connection kept from starting is asked
again, and that a restore, an install, a wipe and a reboot are sent once.

No network, no machine: test_bs1_steps.py's fake ssh, and here a stick's sshd
in front of it.  A drop is said in ssh's own words, as OpenSSH 10.0 says it."""

import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_steps as ST  # noqa: E402  (its root guard, Case and fake ssh)
import test_bs1_testbeds as TB  # noqa: E402

A100, X13, RUN, exe = ST.A100, ST.X13, ST.RUN, ST.exe
STICK = "192.0.2.54"
WAIT = "refuses this controller for a while: again in 20 s"

# M/penalties: a stick's sshd.  It refuses root, each time a penalty; from the
# fourth on it drops every connection, the one after next first (the penalty
# counts once the refused login's process has ended), until a sleep.
# T/drop ("N PATTERN"): the next N connections whose command has PATTERN are
# dropped.  T/lost (PATTERN): such a command starts and takes some of its
# input, then its connection is reset, in words a refusal may have too.
# T/asked: every connection tried.
SSHD = r"""
drop() { echo "$who dropped" >>"$T/log"; echo "Connection closed by ${who#*@} port 22" >&3; exit 255; }
if [ -e "$M/penalties" ]; then
    [ ! -e "$T/penalty-on" ] || drop
    [ ! -e "$T/penalty" ] || [ "$(wc -l <"$T/penalty")" -lt 4 ] || touch "$T/penalty-on"
    case $who in root@*) echo x >>"$T/penalty"; echo "$who refused" >>"$T/log"
        echo "$who: Permission denied (publickey)." >&3; exit 255 ;; esac
fi
case $who in backotter@*)
    if [ -s "$T/drop" ]; then
        read -r n pat <"$T/drop"
        case $l in *"$pat"*) [ "$n" -eq 0 ] || { echo "$((n - 1)) $pat" >"$T/drop"; drop; } ;; esac
    fi
    if [ -s "$T/lost" ]; then
        case $l in *"$(cat "$T/lost")"*) printf '%s\n' "$who $l" >>"$T/log"
            says "Authenticated to ${who#*@} ([${who#*@}]:22) using \"publickey\"."
            says "debug1: Sending command: $l"
            head -c 5 >/dev/null
            echo "Connection reset by ${who#*@} port 22" >&3; exit 255 ;; esac
    fi ;;
esac
"""


def ssh_text():
    s = ST.ssh_text()
    at = "M=$T/m/${who#*@}\n"
    assert s.count(at) == 1
    s = s.replace(at, at + 'echo "$who" >>"$T/asked"\n')
    at = "[ ! -e \"$M/installed\" ] ||"
    assert s.count(at) == 1
    return s.replace(at, SSHD.lstrip("\n") + at)


class Case(ST.Case):
    def setUp(self):
        super().setUp()
        exe(self.t / "bin/ssh", ssh_text())
        # A LAN always has a neighbour, here no testbed's.  With none at all
        # arp_an, on a Mac, asks the real launchd for the Mac's own ARP table,
        # and its short sleeps for the answer would count as waits below.
        exe(self.t / "bin/arp", '#!/bin/sh\ncat "$T/arp" 2>/dev/null || echo "? (192.0.2.1) at 02:00:00:00:00:01 [ether] on eth0"\n')
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\nrm -f "$T/penalty" "$T/penalty-on"\n'
                                 '[ ! -x "$T/then" ] || "$T/then"\n')
        (self.t / "restored-as").write_text("gone")
        self.bsd = self.conf("bsd.conf", LANE_OS="freebsd", LANE_SERIAL="L", STICK_SERIAL="T", BACKUP_LABEL="BS1BSD")

    def stick(self, *names, serial=A100, drop=None, lost=None):
        """The stick up at STICK, known by find-rescue, and at NAMES too."""
        for m in (self.t / "m").iterdir():
            m.unlink() if m.is_symlink() else shutil.rmtree(m)
        for f in ("drop", "lost", "sleeps", "asked", "penalty", "penalty-on"):
            (self.t / f).unlink(missing_ok=True)
        self.machine(STICK, serial)
        (self.t / "m" / STICK / "penalties").touch()
        for n in names:
            (self.t / "m" / n).symlink_to(STICK)
        (self.state(A100) / "rescue-ip").write_text(STICK + "\n")
        for f in ("rescue-gone", "stick-last"):
            (self.state(A100) / f).unlink(missing_ok=True)
        if drop:
            (self.t / "drop").write_text("%d %s\n" % drop)
        if lost:
            (self.t / "lost").write_text(lost)

    def gone(self):
        """Which of the two files are there: rescue-gone, stick-last."""
        return [f for f in ("rescue-gone", "stick-last") if (self.state(A100) / f).exists()]

    def lines(self, name):
        p = self.t / name
        return p.read_text().splitlines() if p.exists() else []

    def on_drive(self, there=True):
        """RUN on the drive, or not."""
        d = self.t / "drive/backshot1/runs" / RUN
        shutil.rmtree(d, ignore_errors=True)
        if there:
            shutil.copytree(self.saved, d)

    def no_leftovers(self):
        self.assertEqual(list(self.state(A100).glob("ssh-said.*")), [])


class NoRootAtTheStick(Case):
    """The cause: a stick that is up isn't asked as root."""

    def test_the_lockout_of_2026_12_27(self):
        """The stick answers to the installed system's names."""
        self.saved = self.saved_copy()
        self.on_drive()
        for args, last in ((["phase2", RUN], "restore.out"), (["plan", RUN], "--plan-only"), (["list"], 'bs1-list"')):
            for conf in (None, self.bsd):
                with self.subTest(args=args, conf=conf):
                    self.stick("a100.local", "thinkpad.local")
                    r, log = self.go(*args, conf=conf, **({"BS1_HOST": STICK} if conf else {}))
                    self.assertEqual(r.returncode, 0, r.stderr)
                    self.assertNotIn("can't choose a backup", r.stderr)
                    self.assertIn(last, log[-1])
                    self.assertEqual([ln for ln in log if ln.startswith("root@") or ln.endswith(" dropped")], [])
                    self.assertNotIn(WAIT, r.stderr)

    def test_the_steps_that_look(self):
        for args, out in ((["where"], f"WHERE=rescue\nRESCUE={STICK}\n"), (["claim", "job"], "AT=rescue\n"), (["drive-check"], "")):
            with self.subTest(args=args):
                self.stick("a100.local", "thinkpad.local")
                r, log = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(r.stdout.startswith(out), r.stdout)
                self.assertEqual([ln for ln in log if ln.startswith("root@")], [])

    def test_a_refusal_is_waited_out_before_root_is_tried(self):
        self.stick("a100.local", "thinkpad.local", drop=(2, "exit 96"))
        r, log = self.go("list")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log[:3], [f"backotter@{STICK} dropped"] * 2 + [f"backotter@{STICK} check"])
        self.assertEqual([ln for ln in log if ln.startswith("root@")], [])
        self.assertEqual(len(self.lines("sleeps")), 2)


class StaleAddress(Case):
    """rescue-ip is only where to ask: what answers there is checked."""

    def installed(self):
        """The installed system at the stick's old address, and by name."""
        self.stick()
        m = self.t / "m" / STICK
        (m / "penalties").unlink()
        (m / "installed").touch()
        (self.t / "m/a100.local").symlink_to(STICK)

    def test_the_installed_system_has_the_address_now(self):
        """It refuses backotter: asked so once, by the first step that finds
        it, and by no step after (its sshd has penalties too)."""
        for args, env in ((["list"], {}), (["plan", RUN], {}), (["verify", RUN], {}), (["where"], {}),
                          (["list"], {"BS1_HOST": STICK}), (["release-drive"], {"BS1_HOST": STICK})):
            with self.subTest(args=args, env=env):
                self.installed()
                r, log = self.go(*args, **env)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [f"backotter@{STICK} denied"])
                self.assertTrue(log[-1].startswith("root@"), log[-1])
                self.assertEqual(self.gone(), ["stick-last"])
                for again in (["list"], ["plan", RUN], ["where"]):
                    r, log = self.go(*again, **env)
                    self.assertEqual(r.returncode, 0, r.stderr)
                    self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [])
                self.assertEqual(self.lines("sleeps"), [])

    def test_a_stick_that_is_up_is_never_hidden(self):
        """Booted by hand after that, with no find-rescue: still found, and
        asked first again from then on."""
        self.installed()
        self.go("list")
        self.assertEqual(self.gone(), ["stick-last"])
        self.stick("a100.local")
        for f in ("rescue-gone", "stick-last"):     # and a reboot before
            (self.state(A100) / f).touch()
        for n, args in enumerate((["list"], ["plan", RUN], ["phase2", RUN])):
            with self.subTest(args=args):
                r, log = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(log[-1].startswith(f"backotter@{STICK} "), log[-1])
                self.assertEqual(self.gone(), ["rescue-gone"])
                if n:
                    self.assertEqual([ln for ln in log if ln.startswith("root@")], [])
        # find-rescue clears both.
        (self.state(A100) / "stick-last").touch()
        (self.state(A100) / "net").write_text("192.0.2.7/24\n")
        (self.t / "arp").write_text(f"? ({STICK}) at {ST.A100_MAC} [ether] on eth0\n")
        self.assertEqual(self.go("find-rescue", BS1_PREFIX="")[0].returncode, 0)
        self.assertEqual(self.gone(), [])

    def no_names(self):
        """The machine restarted: the installed system at the stick's old
        address, and none of its names reach it (no mDNS)."""
        self.installed()
        (self.t / "m/a100.local").unlink()
        (self.t / "arp").write_text(f"? ({STICK}) at {ST.A100_MAC} [ether] on eth0\n")
        for f in ("host-ip", "host-sweep"):
            (self.state(A100) / f).unlink(missing_ok=True)

    def found_by_its_mac(self):
        r, log = self.go("find-host", BS1_PREFIX="")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], f"HOST={STICK}")
        self.assertLessEqual(len([ln for ln in log if ln.startswith("backotter@")]), 1, log)
        # And no step asks it as backotter from then on.
        r, log = self.go("list", BS1_PREFIX="")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [])

    def test_a_step_while_the_stick_shuts_down(self):
        """reboot, then list, which the stick still answers: the installed
        system is found at its address all the same."""
        (self.state(A100) / "net").write_text("192.0.2.7/24\n")
        self.stick()
        r, _ = self.go("reboot")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.gone(), ["rescue-gone", "stick-last"])
        shutil.rmtree(self.t / "m/gone")
        self.machine(STICK, A100)     # not down yet
        r, log = self.go("list")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(log[-1].startswith(f"backotter@{STICK} "), log[-1])
        keep = self.gone()
        self.no_names()
        self.assertEqual(keep, ["rescue-gone"])
        for f in keep:
            (self.state(A100) / f).touch()
        self.found_by_its_mac()

    def test_a_stick_booted_and_restarted_by_hand(self):
        """After a reboot: a step reaches the stick, then the machine is
        restarted with no word to the driver."""
        (self.state(A100) / "net").write_text("192.0.2.7/24\n")
        self.stick()
        self.assertEqual(self.go("reboot")[0].returncode, 0)
        self.no_names()
        for f in ("rescue-gone", "stick-last"):
            (self.state(A100) / f).touch()
        self.found_by_its_mac()
        for f in ("rescue-gone", "stick-last"):
            self.assertIn(f, self.gone())
        self.stick()
        for f in ("rescue-gone", "stick-last"):
            (self.state(A100) / f).touch()
        for args in (["plan", RUN], ["list"]):
            r, log = self.go(*args)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(log[-1].startswith(f"backotter@{STICK} "), log[-1])
        keep = self.gone()
        self.assertEqual(keep, ["rescue-gone"])
        self.no_names()
        for f in keep:
            (self.state(A100) / f).touch()
        self.found_by_its_mac()

    def test_a_stick_is_not_taken_for_the_installed_system(self):
        """Should it ever let root in: its marker says what it is."""
        self.stick("a100.local")
        (self.t / "m" / STICK / "penalties").unlink()
        (self.t / "m" / STICK / "stick").touch()
        (self.t / "drop").write_text("9 exit 96\n")     # so that root is tried
        self.go("list")
        self.assertEqual(self.gone(), [])

    def test_another_testbeds_stick(self):
        self.stick(serial=X13)
        for args in (["phase2", RUN], ["plan", RUN], ["reboot"], ["release-drive"], ["save-run", RUN]):
            with self.subTest(args=args):
                r, log = self.go(*args)
                self.assertEqual(r.returncode, 1)
                self.assertIn(f"backotter@{STICK} has no disk {A100}, so it isn't a100", r.stderr)
                self.assertEqual({ln for ln in log}, {f"backotter@{STICK} check"})
                self.assertEqual(self.lines("sleeps"), [])

    def test_another_machine_after_the_wait(self):
        """The address changes hands while a refusal is waited out."""
        self.saved = self.saved_copy()
        self.on_drive(False)
        self.stick(drop=(1, "runs/.put."))
        exe(self.t / "then", f'#!/bin/sh\necho {X13} >"$T/m/{STICK}/serials"\n')
        r, log = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"has no disk {A100}", r.stderr)
        self.assertEqual(log[-2:], [f"backotter@{STICK} dropped", f"backotter@{STICK} check"])
        self.assertFalse((self.t / "drive/backshot1/runs" / RUN).exists())
        self.no_leftovers()


class AskedAgain(Case):
    """The effect: dropped before it started, so sent again."""

    # The step, the command dropped (part of it), and the conf.
    READERS = ((["list"], 'bs1-list"', 0), (["list"], 'bs1-list"', 1), (["plan", RUN], "--resolve", 0), (["plan", RUN], "--plan-only", 0),
               (["plan", RUN], "--plan-only", 1), (["phase2", RUN], "sh -s -- drive-check", 0), (["phase2", RUN], "--resolve", 0),
               (["phase2", RUN], "tail -n 30", 0), (["phase2", RUN], "sh -s -- guard", 1), (["drive-check"], "sh -s -- drive-check", 0),
               (["save-run", RUN], "-T -", 0), (["put-run", RUN], "tar -xof -", 0), (["put-run", RUN], "mv ", 0),
               (["release-drive"], "sh -s -- 'bs1-a100'", 0), (["drive-info"], "sh -s -- info", 0), (["claim", "job"], "sudo -n sh -s -- ", 0),
               (["stage", "--rescue", "TOOLS"], "tar -xpf - -C $d/backshot1", 0), (["reboot"], "bs1-rescue-entry", 0),
               (["reboot"], "sh -s -- rescue-entry", 1))

    def test_each_reader(self):
        self.saved = self.saved_copy()
        for args, what, bsd in self.READERS:
            with self.subTest(args=args, what=what, bsd=bsd):
                self.on_drive(args[0] != "put-run")
                self.stick(drop=(2, what))
                r, log = self.go(*args, conf=self.bsd if bsd else None)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertEqual(log.count(f"backotter@{STICK} dropped"), 2, log)
                # Each time the machine is checked before the command.
                i = log.index(f"backotter@{STICK} dropped")
                self.assertEqual(log[i:i + 4], [f"backotter@{STICK} dropped", f"backotter@{STICK} check"] * 2)
                self.assertIn(WAIT + " (1 of 3)", r.stderr)
                self.assertIn(WAIT + " (2 of 3)", r.stderr)
                self.assertIn(f"Connection closed by {STICK} port 22", r.stderr)
                self.no_leftovers()
                if args[0] == "put-run":
                    # Standard input came whole.
                    self.assertEqual((self.t / "drive/backshot1/runs" / RUN / "layout.json").read_text(), "{}")

    def test_find_rescue(self):
        (self.t / "arp").write_text(f"? ({STICK}) at {ST.A100_MAC} [ether] on eth0\n")
        (self.state(A100) / "net").write_text("192.0.2.7/24\n")
        for what in ("hostname", "lsblk"):
            with self.subTest(what=what):
                self.stick(drop=(1, what))
                (self.state(A100) / "rescue-ip").unlink()
                r, _ = self.go("find-rescue", BS1_PREFIX="")
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"RESCUE={STICK}", r.stdout)
                self.assertIn(WAIT, r.stderr)

    def test_not_for_ever(self):
        self.stick(drop=(99, "--resolve"))
        r, log = self.go("plan", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn("can't choose a backup", r.stderr)
        self.assertEqual(log.count(f"backotter@{STICK} dropped"), 4)
        self.assertEqual(len(self.lines("sleeps")), 3)
        self.no_leftovers()

    def test_a_connection_reset_after_the_login_is_not_a_refusal(self):
        """In a refusal's words, but the command had started, and had some of
        its input: sent once."""
        self.saved = self.saved_copy()
        for args, what, bsd in self.READERS:
            with self.subTest(args=args, what=what, bsd=bsd):
                self.on_drive(args[0] != "put-run")
                self.stick(lost=what)
                r, log = self.go(*args, conf=self.bsd if bsd else None)
                # (claim job says unknown; reboot goes on without the entry deleted.)
                if args[0] not in ("claim", "reboot"):
                    self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertEqual(len([ln for ln in log if what in ln]), 1, log)
                self.assertNotIn(WAIT, r.stderr)
                self.assertIn(f"Connection reset by {STICK} port 22", r.stderr)
                for w in ("debug1:", "Authenticated to"):
                    self.assertNotIn(w, r.stderr)

    def label(self, **how):
        self.stick(**how)
        (self.t / "keys/mybig512-disk-passphrase").write_text("mybig-pass")
        (self.t / "label").write_text("bs1-a100\n")
        conf = self.conf("own.conf", BACKUP_LABEL="bs1-a100", BACKUP_FSTYPE="ext4")
        r, log = self.go("drive-label", "mybig512", conf=conf)
        return r, [ln for ln in log if ln.endswith(" pass") or "disk-passphrase.tmp" in ln]

    def test_the_drives_passphrase(self):
        """drive-label's, on standard input: whole or not at all."""
        r, sent = self.label(drop=(2, "disk-passphrase.tmp"))
        self.assertEqual((r.returncode, len(sent)), (0, 1), r.stderr)
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "mybig-pass")
        self.assertEqual(len(self.lines("sleeps")), 2)
        r, sent = self.label(lost="disk-passphrase.tmp")
        self.assertEqual((r.returncode, len(sent)), (1, 1), r.stderr)
        self.assertIn("its key isn't mybig512's yet", r.stderr)
        self.assertEqual(self.lines("sleeps"), [])

    def test_the_installed_system_is_not_asked_again(self):
        """again is the stick's: drive-label where the installed system is up."""
        self.stick()
        shutil.rmtree(self.t / "m" / STICK)
        (self.state(A100) / "rescue-ip").unlink()
        self.machine("a100.local", A100)
        s = (self.t / "bin/ssh").read_text()
        exe(self.t / "bin/ssh", s.replace("case $who in backotter@*)\n    if [ -s \"$T/drop\" ]", "case $who in *)\n    if [ -s \"$T/drop\" ]"))
        self.assertNotEqual(s, (self.t / "bin/ssh").read_text())
        (self.t / "drop").write_text("1 disk-passphrase.tmp\n")
        (self.t / "keys/mybig512-disk-passphrase").write_text("mybig-pass")
        r, log = self.go("drive-label", "mybig512", conf=self.conf("own.conf", BACKUP_LABEL="bs1-a100", BACKUP_FSTYPE="ext4"))
        self.assertEqual(r.returncode, 1)
        self.assertEqual(log[-1], "root@a100.local dropped")
        self.assertEqual(self.lines("sleeps"), [])
        self.assertNotIn(WAIT, r.stderr)


class SentOnce(Case):
    """What erases or reboots: refused or lost, it isn't sent a second time."""

    def test_the_restore(self):
        self.saved = self.saved_copy()
        self.on_drive()
        for how in ({"drop": (1, "--detach")}, {"lost": "--detach"}):
            for conf in (None, self.bsd):
                with self.subTest(how=how, conf=conf):
                    self.stick(**how)
                    r, log = self.go("phase2", RUN, conf=conf)
                    self.assertEqual(r.returncode, 255, r.stderr)
                    if "lost" in how:
                        self.assertEqual(len([ln for ln in log if "--detach" in ln]), 1)
                        self.assertIn("--detach", log[-1])
                    else:
                        self.assertEqual(log[-1], f"backotter@{STICK} dropped")
                        self.assertEqual([ln for ln in log if "--detach" in ln], [])
                    self.assertEqual(self.lines("sleeps"), [])

    def test_the_reboot(self):
        for how in ({"drop": (1, "systemctl reboot")}, {"lost": "systemctl reboot"}):
            with self.subTest(how=how):
                self.stick(**how)
                r, log = self.go("reboot")
                self.assertEqual(r.returncode, 0, r.stderr)    # (ssh's 255 is what a reboot looks like)
                self.assertEqual(len([ln for ln in log if ln.endswith("systemctl reboot") or ln.endswith(" dropped")]), 1)
                self.assertEqual(self.lines("sleeps"), [])

    def test_format_lane(self):
        for how in ({"drop": (1, "-- format")}, {"lost": "-- format"}):
            with self.subTest(how=how):
                self.stick(**how)
                r, log = self.go("format-lane", "L", "--yes", conf=self.bsd)
                self.assertEqual(r.returncode, 255, r.stderr)
                self.assertEqual(len([ln for ln in log if "-- format" in ln or ln.endswith(" dropped")]), 1)
                self.assertEqual(self.lines("sleeps"), [])


class SentOnceBootstrap(ST.Bootstrap):
    """ST.Bootstrap's stick and script (its own tests run there, not here)."""

    def test_the_start(self):
        exe(self.t / "bin/ssh", ssh_text())
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\n')
        (self.t / "drop").write_text("1 setsid bash\n")
        r, log = self.boot()
        self.assertEqual(r.returncode, 1)
        self.assertIn("didn't start", r.stderr)
        self.assertEqual(log[-1], f"backotter@{STICK} dropped")
        self.assertFalse((self.t / "sleeps").exists())
        # What goes before it is asked again.
        (self.t / "drop").write_text("1 cat >./bs-test.run\n")
        r, log = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log.count(f"backotter@{STICK} start"), 1)


for _n in dir(ST.Bootstrap):
    if _n.startswith("test_"):
        setattr(SentOnceBootstrap, _n, None)


class Off(Case):
    """Nothing answers: one more look at the stick's address than before, and
    no more waits."""

    def test_with_a_stick_known(self):
        self.stick()
        shutil.rmtree(self.t / "m" / STICK)
        for args in (["list"], ["phase2", RUN]):
            with self.subTest(args=args):
                for f in ("asked", "sleeps"):
                    (self.t / f).unlink(missing_ok=True)
                r, log = self.go(*args)
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn(f"can't check that backotter@{STICK} is a100", r.stderr)
                self.assertEqual(self.lines("asked").count(f"backotter@{STICK}"), 5)
                self.assertEqual(len(self.lines("sleeps")), 3)

    def test_with_none(self):
        r, log = self.go("phase1")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertEqual(self.lines("sleeps"), [])
        self.assertEqual([ln for ln in self.lines("asked") if ln.startswith("backotter@")], [])

    def test_where_does_not_wait(self):
        self.stick()
        shutil.rmtree(self.t / "m" / STICK)
        r, _ = self.go("where")
        self.assertEqual((r.returncode, r.stdout), (0, "WHERE=none\n"))
        self.assertEqual(self.lines("sleeps"), [])


@unittest.skipUnless(TB.BASH, "needs bash")
class Again(unittest.TestCase):
    """again on its own: which ends count at once."""

    CLOSED = "Connection closed by 192.0.2.54 port 22"
    RESET = "Connection reset by 192.0.2.54 port 22"
    FROM = "debug1: Connecting to 192.0.2.54 [192.0.2.54] port 22."
    LOGIN = 'Authenticated to 192.0.2.54 ([192.0.2.54]:22) using "publickey".'

    def ends(self, rc, *words, waits=0, how="again on_rescue"):
        """again's exit, how often it sent the command, and what each got on
        standard input; ssh -E's file gets WORDS each time."""
        t = Path(tempfile.mkdtemp(prefix="bs1-again-"))
        self.addCleanup(shutil.rmtree, t, True)
        text = (TB.BS1 / "backshot1").read_text()
        fns = "".join(re.search(rf"^{n}\(\) {{.*?\n^}}\n", text, re.M | re.S).group(0) for n in ("stick_wait", "again", "ssh_words", "not_started"))
        script = f"""set -euo pipefail
STATE={t} OPTS=(-x) STICK_WAITS={waits} SENT=(0 0)
die() {{ echo "$*" >&2; exit 1; }}
sleep() {{ :; }}
machine_check() {{ :; }}
{fns}
on_rescue() {{ [[ "${{OPTS[*]}}" == "-x -o LogLevel=DEBUG1 -E {t}/"* ]] || exit 9
    head -c 4 >>{t}/n; echo . >>{t}/n; printf '%s\n' "$WORDS" >>"${{OPTS[4]}}"; return {rc}; }}
other() {{ on_rescue; }}
feed() {{ echo f >>{t}/f; echo "$1"; }}
rc=0; {how} || rc=$?
echo "$rc $(tr '\n' ' ' <{t}/n)${{OPTS[*]}}"
"""
        r = subprocess.run([TB.BASH, "-c", script], input="stdin of the caller", capture_output=True, text=True, timeout=30,
                           env={**os.environ, "WORDS": "\n".join(words)})
        self.assertEqual(r.returncode, 0, r.stderr)
        self.said = r.stderr
        return r.stdout.strip()

    def test_ends(self):
        for rc in (0, 1, 96, 97):
            self.assertEqual(self.ends(rc, self.FROM, self.CLOSED), f"{rc} . -x")
        for words in (self.CLOSED, self.RESET, "kex_exchange_identification: read: Connection reset by peer"):
            with self.subTest(words=words):
                self.assertEqual(self.ends(255, self.FROM, words), "255 . . . . -x")
                self.assertIn(words, self.said)
                self.assertNotIn("debug1", self.said)
                self.assertEqual(self.ends(255, self.FROM, words, waits=2), "255 . . -x")
                # After the login, in the same words: sent once.
                self.assertEqual(self.ends(255, self.FROM, self.LOGIN, words), "255 . -x")
                self.assertIn(words, self.said)
                self.assertNotIn("Authenticated", self.said)
                # A wrapper that connects twice is no better.
                self.assertEqual(self.ends(255, self.FROM, self.LOGIN, self.FROM, words), "255 . -x")
                # Nothing says how far it got (another LogLevel won): sent once.
                self.assertEqual(self.ends(255, words), "255 . -x")
        for words in ("root@192.0.2.54: Permission denied (publickey).", "Connection to 192.0.2.54 closed by remote host.",
                      "client_loop: send disconnect: Connection reset by peer", "ssh: connect to host h port 22: No route to host",
                      "ssh: connect to host h port 22: Connection refused", "Connection timed out during banner exchange", ""):
            with self.subTest(words=words):
                self.assertEqual(self.ends(255, self.FROM, words), "255 . -x")

    def test_a_look_counts_its_last_login(self):
        """With -l alone: any other function gets the strict rule."""
        words = (self.FROM, self.LOGIN, self.FROM, self.CLOSED)
        self.assertEqual(self.ends(255, *words, how="again -l other"), "255 . . . . -x")
        self.assertEqual(self.ends(255, self.FROM, self.LOGIN, self.CLOSED, how="again -l other"), "255 . -x")
        self.assertEqual(self.ends(255, *words, how="again other"), "255 . -x")
        # Nor does another function go unchecked after a wait.
        moved = "machine_check() { echo moved >&2; return 1; }; again "
        self.assertEqual(self.ends(255, self.FROM, self.CLOSED, how=moved + "other"), "255 . -x")
        self.assertIn("moved", self.said)
        self.assertEqual(self.ends(255, self.FROM, self.CLOSED, how=moved + "-l other"), "255 . . . . -x")

    def test_only_looks_are_looks(self):
        text = (TB.BS1 / "backshot1").read_text()
        looks = re.findall(r"^[^#\n]*\bagain (?:-q )?-l (\S+)", text, re.M)
        self.assertEqual(sorted(looks), ["at_ip"] * 4 + ["stick_here"] * 2)
        self.assertEqual(re.findall(r"^[^#\n]*\bagain (?:-q )?(?:at_ip|stick_here)", text, re.M), [])

    def test_ssh_words(self):
        """ssh's errors, and none of what DEBUG1 adds: a command's own line
        breaks are kept in its log, whose messages end with CR LF."""
        sent = "debug1: Sending command: sudo -n sh -c '\n  a=1\nConnection reset by me\ndebug1: x\n\n  b'"
        lost = "client_loop: send disconnect: Broken pipe"
        for last in (lost, self.RESET, "Timeout, server 192.0.2.54 not responding.", "some new error"):
            with self.subTest(last=last):
                crlf = [w + "\r" for w in ("Warning: Permanently added", self.FROM, self.LOGIN, sent, "debug1: pledge: fork", last)]
                self.assertEqual(self.ends(255, *crlf), "255 . -x")
                self.assertEqual(self.said, f"Warning: Permanently added\n{last}\n")
                # The error right after the command.
                self.assertEqual(self.ends(1, *crlf[:4], crlf[5]), "1 . -x")
                self.assertEqual(self.said, f"Warning: Permanently added\n{last}\n")
        # No CR anywhere: not ssh's own form, so nothing but DEBUG1's lines go.
        self.assertEqual(self.ends(255, self.FROM, self.LOGIN, sent, lost), "255 . -x")
        self.assertIn(lost, self.said)

    def test_input_is_made_afresh(self):
        self.assertEqual(self.ends(255, self.FROM, self.CLOSED, waits=1, how="again -i feed abcdefgh -- on_rescue"),
                         "255 abcd. abcd. abcd. -x")
        # The feed's own failure, when the command had none, is the end's.
        self.assertEqual(self.ends(0, how="again -i false -- on_rescue"), "1 . -x")


if __name__ == "__main__":
    unittest.main()
