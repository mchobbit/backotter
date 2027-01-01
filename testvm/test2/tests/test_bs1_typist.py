"""The Pi that types a testbed's disk passphrase (README.md, "The Pi that
types"): backshot1's typist_look, typist_start and typist_turn, by reboot,
restart and wait-host, and bs1-all's typed boots with it.

No Pi, no testbed, no network: ssh is test_bs1_steps.py's fake with a Pi
beside its machines, ping and ssh-keyscan answer for the names in a file, and
the clock moves only as the driver sleeps."""

import json
import os
import shutil
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import test_bs1_all as ALL  # noqa: E402
import test_bs1_steps as ST  # noqa: E402

A100, BS1, exe = ST.A100, ST.BS1, ST.exe
PI, SERIAL, KEY = "root@pikeys.local", "pikeys", "a100-disk-passphrase"
SECRET = "Zq7 rather-Secret'$x\"#"
STICK = "192.0.2.54"

# The Pi: each call to T/pi.jsonl; exits with the next line of T/pi-rc, else 0;
# the T/up-after'th try it takes starts the system (T/off/* come back).
# typist_look's command runs for real, on the machine's own M/usb.  A machine
# restarted with T/goes-down there is off.
SSH = r"""#!/bin/bash
for a; do l=$a; case $a in root@*|backotter@*) who=$a ;; esac; done
M=$T/m/${who#*@}
if [ "$who" = root@pikeys.local ]; then
    rc=$(head -n 1 "$T/pi-rc" 2>/dev/null); sed -i.b 1d "$T/pi-rc" 2>/dev/null
    PYTHONPATH= python3 -c 'import json, os, sys
print(json.dumps({"argv": sys.argv[1:], "stdin": sys.stdin.read(), "env": dict(os.environ), "at": int(open(os.environ["T"] + "/clock").read())}))' "$@" >>"$T/pi.jsonl"
    [ "${rc:-0}" != 255 ] || echo "ssh: connect to host pikeys.local port 22: No route to host" >&2
    [ "${rc:-0}" = 0 ] || exit "$rc"
    echo x >>"$T/took"
    [ "$(wc -l <"$T/took")" -ne "$(cat "$T/up-after" 2>/dev/null || echo 0)" ] || mv "$T"/off/* "$T/m/"
    exit 0
fi
case $l in
*SSH_CONNECTION*) echo "$who look" >>"$T/log"
    [ -d "$M" ] && [ ! -e "$T/look-fails" ] || exit 255
    SSH_CONNECTION="192.0.2.1 50000 192.0.2.77 22" sh -c "${l//\/sys\/bus\/usb\/devices/$M/usb}"; exit ;;
*'systemctl reboot'*) if [ -e "$T/goes-down" ]; then echo "$who reboot" >>"$T/log"
    echo 2 >"$M/boot_id"; rm -rf "$T/off/a100.local"; mv "$M" "$T/off/a100.local"; exit 255; fi ;;
esac
exec "$T/bin/ssh-machines" "$@"
"""
ANSWERS = '#!/bin/sh\nfor a; do l=$a; done\necho "%s $l" >>"$T/asked"\ngrep -qxF "$l" "$T/%s" 2>/dev/null || exit 1\necho "$l ssh-ed25519 AAAA"\n'


class Case(ST.Case):
    def setUp(self):
        super().setUp()
        os.rename(self.t / "bin/ssh", self.t / "bin/ssh-machines")
        exe(self.t / "bin/ssh", SSH)
        exe(self.t / "bin/ping", ANSWERS % ("ping", "pingable"))
        exe(self.t / "bin/ssh-keyscan", ANSWERS % ("keyscan", "scannable"))
        # The clock: whole seconds slept, from 1800000000.
        (self.t / "clock").write_text("0")
        exe(self.t / "bin/sleep", '#!/bin/sh\necho $(($(cat "$T/clock") + ${1%.*})) >"$T/clock.n"; mv "$T/clock.n" "$T/clock"\n')
        exe(self.t / "bin/date", f'#!/bin/sh\n[ "$*" = +%s ] || exec {shutil.which("date")} "$@"\n'
                                 'echo $((1800000000 + $(cat "$T/clock")))\n')
        (self.t / "off").mkdir()
        (self.t / "goes-down").touch()
        (self.t / "keys" / KEY).write_text(SECRET)
        self.usb_here = self.t / "usb-here"
        self.usb_here.mkdir()
        self.typed_conf = self.conf(TYPIST=PI, TYPIST_SERIAL=SERIAL)
        self.seen = self.state(A100) / "typist-seen"

    def plug(self, usb, *serials):
        for i, s in enumerate(("0000:00:14.0", *serials)):
            (usb / f"1-{i}").mkdir(parents=True)
            (usb / f"1-{i}/serial").write_text(s + "\n")

    def system(self, *serials, name="a100.local"):
        """The testbed, up, with these USB serials; the system a restart ends in is T/off's."""
        self.machine(name, A100)
        (self.t / "m" / name / "boot_id").write_text("1\n")
        (self.t / "m" / name / "hostname").write_text("a100\n")
        self.plug(self.t / "m" / name / "usb", *serials)

    def up_after(self, tries):
        (self.t / "up-after").write_text(str(tries))

    def run_it(self, *args, key=KEY, conf=None, **env):
        if key:
            env["BS1_TYPE_KEY"] = key
        env.setdefault("BS1_USB_DEVICES", str(self.usb_here))
        r, log = self.go(*args, conf=conf or self.typed_conf, **env)
        self.out = r.stdout + r.stderr
        return r, log

    def pi(self):
        p = self.t / "pi.jsonl"
        return [json.loads(x) for x in p.read_text().splitlines()] if p.exists() else []

    def typist_lines(self, r):
        return [x for x in r.stdout.splitlines() if x.startswith("TYPIST=")]

    def refused(self, r, why):
        line, = self.typist_lines(r)
        self.assertTrue(line.startswith("TYPIST=gave-up "), line)
        self.assertIn(why, line)
        self.assertEqual(self.pi(), [])

    def no_secret(self):
        """Nowhere but the key file (and what the fake Pi was given)."""
        self.assertNotIn(SECRET, self.out)
        for p in self.t.rglob("*"):
            if p.is_file() and not p.is_symlink() and p not in (self.t / "keys" / KEY, self.t / "pi.jsonl"):
                self.assertNotIn(SECRET.encode(), p.read_bytes(), p)
        for c in self.pi():
            self.assertEqual(c["stdin"], SECRET)
            self.assertNotIn(SECRET, json.dumps([c["argv"], list(c["env"].values())]))
            self.assertNotIn(json.dumps(SECRET)[1:-1], json.dumps([c["argv"], list(c["env"].values())]))


class Types(Case):
    def test_restart(self):
        self.system("other", SERIAL)
        self.up_after(1)
        r, log = self.run_it("restart")
        self.assertEqual(r.returncode, 0, self.out)
        self.assertEqual(self.typist_lines(r), ["TYPIST=typed 1"])
        self.assertLess(log.index("root@a100.local look"), log.index("root@a100.local reboot"))
        c, = self.pi()
        self.assertEqual(c["argv"][-2:], [PI, "usbkbd key ctrl+u && usbkbd type --enter"])
        for o in ("BatchMode=yes", "StrictHostKeyChecking=yes", "ConnectTimeout=10"):
            self.assertIn(o, c["argv"])
        self.assertEqual(c["at"], 90)       # wait-host's 30 s, then 60
        self.assertFalse(self.seen.exists())
        # Asked before the keys: the system's name, and where it answered before.
        asked = (self.t / "asked").read_text().split("\n")
        self.assertEqual(asked[:4], ["ping a100.local", "keyscan a100.local", "ping 192.0.2.77", "keyscan 192.0.2.77"])
        self.no_secret()

    def test_reboot_from_the_stick_then_wait_host(self):
        self.system(SERIAL, name=STICK)
        self.seen.parent.joinpath("rescue-ip").write_text(STICK + "\n")
        self.up_after(1)
        r, log = self.run_it("reboot", key=None)
        self.assertEqual(r.returncode, 0, self.out)
        self.assertLess(log.index(f"backotter@{STICK} look"), log.index(f"backotter@{STICK} reboot"))
        self.assertEqual(self.seen.read_text(), "1800000000 192.0.2.77\n")
        r, _ = self.run_it("wait-host")
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)
        self.no_secret()
        # Used up: another wait has nothing to go by.
        (self.t / "pi.jsonl").unlink()
        shutil.rmtree(self.t / "m/a100.local")
        r, _ = self.run_it("wait-host", BS1_WAIT_HOST="300")
        self.assertEqual(r.returncode, 1)
        self.refused(r, "wasn't seen on a100's USB")

    def test_the_pi_starts_late(self):
        self.system(SERIAL)
        self.up_after(1)
        (self.t / "pi-rc").write_text("255\n1\n0\n")
        r, _ = self.run_it("restart")
        self.assertEqual(r.returncode, 0, self.out)
        a, b, c = self.typist_lines(r)
        self.assertRegex(a, "^TYPIST=failed 1 no connection to root@pikeys.local: ssh: .*No route to host$")
        self.assertRegex(b, "^TYPIST=failed 2 the PC doesn't take ")
        self.assertEqual(c, "TYPIST=typed 3")
        self.assertEqual([x["at"] for x in self.pi()], [90, 210, 330])
        self.no_secret()

    def test_gives_up(self):
        """After 5 tries; the wait's own end is as it was."""
        self.system(SERIAL)
        r, _ = self.run_it("restart", BS1_WAIT_HOST="900")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.typist_lines(r), [f"TYPIST=typed {n}" for n in range(1, 6)] +
                         ["TYPIST=gave-up after 5 tries; the last: typed, and no system came up"])
        self.assertEqual([x["at"] for x in self.pi()], [90, 210, 330, 450, 570])
        self.assertIn("the restored system didn't answer within 900 seconds", r.stderr)
        self.no_secret()

    def test_the_times(self):
        self.system(SERIAL)
        self.run_it("restart", BS1_WAIT_HOST="300", TYPIST_DELAY="0", TYPIST_EVERY="20", TYPIST_TRIES="2")
        self.assertEqual([x["at"] for x in self.pi()], [30, 50])
        for bad in ({"TYPIST_DELAY": "soon"}, {"TYPIST_EVERY": "08"}, {"TYPIST_TRIES": "0"}, {"key": "../id_ed25519"},
                    {"key": "-x"}):
            with self.subTest(bad=bad):
                r, log = self.run_it("restart", **bad)
                self.assertEqual((r.returncode, log), (1, []), self.out)

    def test_never_where_something_answers(self):
        for f, name in (("pingable", "a100.local"), ("scannable", "192.0.2.77")):
            with self.subTest(f=f):
                shutil.rmtree(self.t / "m/a100.local", ignore_errors=True)
                self.system(SERIAL)
                (self.t / f).write_text(name + "\n")
                r, _ = self.run_it("restart", BS1_WAIT_HOST="300", TYPIST_TRIES="2")
                (self.t / f).unlink()
                self.assertEqual(self.typist_lines(r)[:2], [f"TYPIST=failed {n} {name} answers, so a system is up: not typed"
                                                          for n in (1, 2)])
                self.assertEqual(self.pi(), [])


class Refuses(Case):
    def test_nobody_asked(self):
        """No BS1_TYPE_KEY: as before, and the look is used up all the same."""
        self.system(SERIAL)
        r, log = self.run_it("restart", key=None, BS1_WAIT_HOST="300")
        self.assertEqual((r.returncode, self.typist_lines(r), self.pi()), (1, [], []))
        self.assertIn("root@a100.local look", log)
        self.assertFalse(self.seen.exists())

    def test_no_typist_in_the_conf(self):
        self.system(SERIAL)
        r, log = self.run_it("restart", conf=self.conf("plain.conf"), BS1_WAIT_HOST="300", TYPIST=PI, TYPIST_SERIAL=SERIAL)
        self.refused(r, "plain.conf has no TYPIST")
        self.assertNotIn("root@a100.local look", log)

    def test_not_on_that_pc(self):
        for serials, fails in ((("other", SERIAL + "2"), False), ((SERIAL,), True)):
            with self.subTest(serials=serials, fails=fails):
                shutil.rmtree(self.t / "m/a100.local", ignore_errors=True)
                self.system(*serials)
                self.seen.write_text("1800000000 192.0.2.77\n")     # an older restart's
                if fails:
                    (self.t / "look-fails").touch()
                r, log = self.run_it("restart", BS1_WAIT_HOST="300")
                self.refused(r, "wasn't seen on a100's USB by a restart just before")
                self.assertIn("root@a100.local reboot", log)        # restarted all the same

    def test_an_old_look(self):
        for t in ("1799999000", "1800000900", "x", ""):
            with self.subTest(t=t):
                self.seen.write_text(t + "\n")
                r, _ = self.run_it("wait-host", BS1_WAIT_HOST="300")
                self.refused(r, "wasn't seen")
                self.assertFalse(self.seen.exists())

    def test_on_this_controller(self):
        self.system(SERIAL)
        self.plug(self.usb_here, SERIAL)
        r, _ = self.run_it("restart", BS1_WAIT_HOST="300")
        self.refused(r, "pikeys is plugged into this controller, not a100")

    def test_the_key_file(self):
        for text, why in ((None, "no passphrase in"), ("", "no passphrase in"), ("two\n", "isn't printable ASCII"),
                          ("h\u00e9", "isn't printable ASCII")):
            with self.subTest(text=text):
                self.seen.write_text("1800000000 192.0.2.77\n")
                (self.t / "clock").write_text("0")
                (self.t / "keys" / KEY).unlink(missing_ok=True)
                if text is not None:
                    (self.t / "keys" / KEY).write_text(text)
                r, _ = self.run_it("wait-host", BS1_WAIT_HOST="300")
                self.refused(r, why)

    def test_only_wait_host_and_restart(self):
        """`reboot` of the installed system waits too, and has nobody type."""
        self.system(SERIAL)
        r, log = self.run_it("reboot", BS1_WAIT_HOST="300")
        self.assertIn("root@a100.local reboot", log)
        self.assertEqual((self.typist_lines(r), self.pi()), ([], []))

    def test_the_conf(self):
        for kv in ({"TYPIST": "-oProxyCommand=x@y", "TYPIST_SERIAL": SERIAL}, {"TYPIST": PI}, {"TYPIST": PI, "TYPIST_SERIAL": "a b"}):
            with self.subTest(kv=kv):
                r, log = self.run_it("wait-host", conf=self.conf("bad.conf", **kv))
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn("TYPIST", r.stderr)

    def test_the_testbeds(self):
        """x13 alone has one, as the Pi's own files name it."""
        for f in BS1.glob("*.conf"):
            self.assertEqual("\nTYPIST=" in f.read_text(), f.name == "x13.conf", f.name)
        text = (BS1 / "x13.conf").read_text()
        self.assertIn("\nTYPIST=root@x13keyboard.local\n", text)
        self.assertIn("\nTYPIST_SERIAL=x13keyboard\n", text)
        self.assertIn("echo x13keyboard >$G/strings/0x409/serialnumber\n", (BS1 / "typist/usbkbd-gadget").read_text())


# bs1-all's fake backshot1, with the Pi's lines (BS1FAKE/typist) said first
# when BS1_TYPE_KEY is set, and that variable logged at every step.
FAKE = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["BS1FAKE"]
key = os.environ.get("BS1_TYPE_KEY")
with open(os.path.join(d, "keys.jsonl"), "a") as f:
    f.write(json.dumps([sys.argv[3], key]) + "\n")
if key:
    print(open(os.path.join(d, "typist")).read(), end="", flush=True)
os.execv(os.path.join(d, "backshot1"), [os.path.join(d, "backshot1")] + sys.argv[1:])
'''


class Driver(ALL.Base):
    def setUp(self):
        super().setUp()
        os.rename(self.tmp / "backshot1", self.fake / "backshot1")
        exe(self.tmp / "backshot1", FAKE)
        confs = self.tmp / "confs"
        confs.mkdir()
        for l in ("x13", "a100"):
            shutil.copy(BS1 / f"{l}.conf", confs)
        for k in ("mybig512", "x13", "a100"):
            (self.keys / f"{k}-disk-passphrase").write_text(SECRET)
        # The shell's own is never passed on.
        self.env.update(BS1ALL_CONF_DIR=str(confs), BS1_TYPE_KEY="rest-password")

    def typed(self, typist, lane="x13", sleep=1.5, **kw):
        kw = {"unlock": "attended", "mode": "steps", "prompts": 1, **kw}
        rows = self.rows([ALL.lib("lib-k", lane, "k-1", ALL.X13 if lane == "x13" else ALL.A100, **kw)], lanes=(lane,))
        (self.fake / "typist").write_text(typist)
        self.rules([{"step": "wait-host", "sleep": sleep}])
        self.start(rows)
        self.assertIn("passed=1", self.wait_done())
        self.assert_no_driver_errors()
        for p in self.home.rglob("*"):
            if p.is_file():
                self.assertNotIn(SECRET.encode(), p.read_bytes(), p)
        return [l for l in self.jlines() if l[3] in ("TYPED", "NEED-PASSPHRASE")]

    def passed(self):
        """The steps that got BS1_TYPE_KEY, and it."""
        return [tuple(x) for x in map(json.loads, (self.fake / "keys.jsonl").read_text().splitlines()) if x[1]]

    def test_typed(self):
        got = self.typed("backshot1: x\nTYPIST=failed 1 no connection\nTYPIST=typed 2\n")
        self.assertEqual([(l[2], l[3], l[4]) for l in got],
                         [(f"{h}.wait-host", "TYPED", "by x13keyboard, try 2") for h in "AB"])
        self.assertEqual(self.passed(), [("wait-host", "mybig512-disk-passphrase")] * 2)

    def test_gave_up(self):
        got = self.typed("TYPIST=typed 1\nTYPIST=gave-up after 1 tries; the last: typed\n", **{"import": "none"})
        self.assertEqual([l[3] for l in got], ["TYPED", "NEED-PASSPHRASE"] * 2)
        self.assertIn("type x13's own keys/disk-passphrase at x13: 1 prompt (x13keyboard won't type: after 1 tries;", got[1][4])
        self.assertEqual(self.passed(), [("wait-host", "x13-disk-passphrase")] * 2)

    def test_gave_up_but_up_already(self):
        """Nobody is asked for a system that is up by then."""
        self.assertEqual(self.typed("TYPIST=gave-up x\n", sleep=0), [])

    def test_without_a_typist(self):
        for l in ("a100", "x13"):
            with self.subTest(lane=l):
                if l == "x13":      # its conf has one, but the file isn't here
                    self.tearDown()
                    self.setUp()
                    (self.keys / "x13-disk-passphrase").unlink()
                got = self.typed("", lane=l, **({"import": "none"} if l == "x13" else {}))
                self.assertEqual([x[3] for x in got], ["NEED-PASSPHRASE"] * 2)
                self.assertNotIn("won't type", got[0][4])
                self.assertEqual(self.passed(), [])

    def test_dry_run(self):
        rows = self.rows([ALL.boot("bs-b", "x13", unlock="attended", mode="steps"), ALL.kboot("bs-k", "x13")], lanes=("x13",))
        lines = [l.strip() for l in self.bs1all("dry-run", "--rows", str(rows), check=0).stdout.splitlines()]
        typed = [l for l in lines if "typed boot" in l]
        pi = "# typed boot: x13keyboard types it, NEED-PASSPHRASE if it can't"
        key = "BS1_TYPE_KEY=x13-disk-passphrase"
        self.assertIn(f"I.wait-host: BS1_WAIT_HOST=2700 {key} backshot1 --on x13 wait-host   {pi}", typed)
        self.assertIn(f"I.restart: BS1_WAIT_HOST=2700 {key} backshot1 --on x13 restart   {pi}", typed)
        # An installer started by kexec stays a person's.
        k, = [l for l in typed if "wait-install" in l]
        self.assertTrue(k.endswith("# typed boot: NEED-PASSPHRASE after 360 s"), k)
        self.assertNotIn(key, k)


if __name__ == "__main__":
    unittest.main()
