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
# dropped.  T/lost (PATTERN): such a command starts, then its connection goes.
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
            echo "Connection to ${who#*@} closed by remote host." >&3; exit 255 ;; esac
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
        (self.state(A100) / "rescue-gone").unlink(missing_ok=True)
        if drop:
            (self.t / "drop").write_text("%d %s\n" % drop)
        if lost:
            (self.t / "lost").write_text(lost)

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

    def test_the_installed_system_has_the_address_now(self):
        """It refuses backotter: asked so once, and the step goes on there."""
        self.stick()
        m = self.t / "m" / STICK
        (m / "penalties").unlink()
        (m / "installed").touch()
        (self.t / "m/a100.local").symlink_to(STICK)
        for args in (["list"], ["plan", RUN], ["verify", RUN]):
            with self.subTest(args=args):
                r, log = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [f"backotter@{STICK} denied"])
                self.assertTrue(log[-1].startswith("root@a100.local "), log[-1])
                self.assertEqual(self.lines("sleeps"), [])
        # Not even once, after reboot has restarted the stick.
        (self.state(A100) / "rescue-gone").touch()
        _, log = self.go("list")
        self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [])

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

    def test_a_connection_lost_later_is_not_a_refusal(self):
        """The command had started: its end is told as before."""
        self.stick(lost="--plan-only")
        r, log = self.go("plan", RUN)
        self.assertEqual(r.returncode, 255)
        self.assertEqual(len([ln for ln in log if "--plan-only" in ln]), 1)
        self.assertEqual(self.lines("sleeps"), [])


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

    def ends(self, rc, words, stick_waits=0):
        t = Path(tempfile.mkdtemp(prefix="bs1-again-"))
        self.addCleanup(shutil.rmtree, t, True)
        text = (TB.BS1 / "backshot1").read_text()
        fns = "".join(re.search(rf"^{n}\(\) {{.*?\n^}}\n", text, re.M | re.S).group(0) for n in ("stick_wait", "again"))
        script = f"""set -euo pipefail
STATE={t} OPTS=(-x) STICK_WAITS={stick_waits}
die() {{ echo "$*" >&2; exit 1; }}
sleep() {{ :; }}
{fns}
cmd() {{ echo x >>{t}/n; printf '%s\\n' "$WORDS" >"${{OPTS[2]}}"; return {rc}; }}
rc=0; again cmd || rc=$?
echo "$rc $(wc -l <{t}/n | tr -d ' ') ${{OPTS[*]}}"
"""
        r = subprocess.run([TB.BASH, "-c", script], capture_output=True, text=True, timeout=30, env={**os.environ, "WORDS": words})
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def test_ends(self):
        closed = "Connection closed by 192.0.2.54 port 22"
        for rc in (0, 1, 96, 97):
            self.assertEqual(self.ends(rc, closed), f"{rc} 1 -x")
        for words in (closed, "Connection reset by 192.0.2.54 port 22", "kex_exchange_identification: read: Connection reset by peer"):
            with self.subTest(words=words):
                self.assertEqual(self.ends(255, words), "255 4 -x")
                self.assertEqual(self.ends(255, words, 2), "255 2 -x")
        for words in ("root@192.0.2.54: Permission denied (publickey).", "Connection to 192.0.2.54 closed by remote host.",
                      "client_loop: send disconnect: Connection reset by peer", "ssh: connect to host h port 22: No route to host",
                      "ssh: connect to host h port 22: Connection refused", "Connection timed out during banner exchange", ""):
            with self.subTest(words=words):
                self.assertEqual(self.ends(255, words), "255 1 -x")


if __name__ == "__main__":
    unittest.main()
