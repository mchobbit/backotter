"""The Pi that types a testbed's disk passphrase (README.md, "The Pi that
types"): backshot1's typist_look, typist_start and typist_turn, by reboot,
restart, cycle and wait-host, and bs1-all's boots with it, typed or not.

No Pi, no testbed, no network: ssh is test_bs1_steps.py's fake with a Pi
beside its machines, ping and ssh-keyscan answer for the names in a file, and
the clock moves only as the driver sleeps."""

import hashlib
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
# restarted with T/goes-down there is off.  T/fstypes and T/zfs-enc: what its
# lsblk and zfs say (TYPIST_CRYPT).  typist_key's runs for real on the
# drive T/drive.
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
*'keys/disk-passphrase"'*) echo "$who key" >>"$T/log"; printf '%s\n' "$l" >>"$T/key-cmd"
    [ ! -e "$T/key-fails" ] || exit 255
    PATH=$T/drivebin:$PATH sh -c "$l"; exit ;;
*SSH_CONNECTION*) echo "$who look" >>"$T/log"
    [ -d "$M" ] && [ ! -e "$T/look-fails" ] || exit 255
    PATH=$T/cryptbin:$PATH SSH_CONNECTION="192.0.2.1 50000 192.0.2.77 22" sh -c "${l//\/sys\/bus\/usb\/devices/$M/usb}"; exit ;;
*crypto_LUKS*) echo "$who crypt" >>"$T/log"; [ -d "$M" ] || exit 255; PATH=$T/cryptbin:$PATH sh -c "$l"; exit ;;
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
        (self.t / "cryptbin").mkdir()
        exe(self.t / "cryptbin/lsblk", '#!/bin/sh\n[ "$*" = "-rno FSTYPE" ] || exit 2\necho ext4; cat "$T/fstypes" 2>/dev/null\ntrue\n')
        exe(self.t / "cryptbin/zfs", '#!/bin/sh\ncat "$T/zfs-enc" 2>/dev/null\n')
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
        self.assertEqual(self.seen.read_text(), "1800000000 - 192.0.2.77\n")     # the drive has another key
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
        for bad in ({"BS1_TYPE_LATE": "maybe"}, {"TYPIST_DELAY": "soon", "key": None}, {"TYPIST_DELAY": "soon"}, {"TYPIST_EVERY": "08"}, {"TYPIST_TRIES": "0"}, {"key": "../id_ed25519"},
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


class Backup(Case):
    """TYPIST_BACKUP: twice each after the passphrase it was told to type, when no system came up."""
    OLD, OTHER = "the older one", "a third one"

    def setUp(self):
        super().setUp()
        (self.t / "keys/disk-passphrase").write_text(self.OLD)
        (self.t / "keys/z-disk-passphrase").write_text(self.OTHER)
        self.typed_conf = self.with_backup("disk-passphrase " + KEY)
        self.system(SERIAL)

    def with_backup(self, names):
        return self.conf(TYPIST=PI, TYPIST_SERIAL=SERIAL, TYPIST_BACKUP=names)

    def sent(self):
        names = {SECRET: "P", self.OLD: "B", self.OTHER: "C"}
        return " ".join(names[x["stdin"]] for x in self.pi())

    def none_shown(self):
        for s in (SECRET, self.OLD, self.OTHER):
            self.assertNotIn(s, self.out)
            for c in self.pi():
                self.assertNotIn(json.dumps(s)[1:-1], json.dumps([c["argv"], list(c["env"].values())]))

    def test_two_each(self):
        r, _ = self.run_it("restart")
        self.assertEqual(r.returncode, 1)
        b = " (backup: disk-passphrase)"
        self.assertEqual(self.typist_lines(r), ["TYPIST=typed 1", "TYPIST=typed 2", "TYPIST=typed 3" + b, "TYPIST=typed 4" + b, "TYPIST=typed 5",
                                                "TYPIST=typed 6", "TYPIST=typed 7" + b, "TYPIST=gave-up after 7 tries; the last: typed, and no system came up"])
        self.assertEqual(self.sent(), "P P B B P P B")
        self.assertEqual([x["at"] for x in self.pi()], [90 + 120 * n for n in range(7)])
        self.assertIn("didn't answer within 1500 seconds", r.stderr)     # time for all of them
        self.none_shown()

    def test_it_opens(self):
        self.up_after(3)
        r, _ = self.run_it("restart")
        self.assertEqual((r.returncode, self.typist_lines(r)[-1]), (0, "TYPIST=typed 3 (backup: disk-passphrase)"), self.out)

    def test_the_other_way_round(self):
        """Told the older one, the usual one is the backup."""
        r, _ = self.run_it("restart", key="disk-passphrase", TYPIST_TRIES="4")
        self.assertEqual(self.sent(), "B B P P")
        self.assertEqual(self.typist_lines(r)[2], f"TYPIST=typed 3 (backup: {KEY})")

    def test_same_bytes_once(self):
        for n in ("copy", "copy2"):
            (self.t / "keys" / n).write_text(self.OTHER)
        (self.t / "keys/p-copy").write_text(SECRET)
        self.run_it("restart", conf=self.with_backup("p-copy copy copy2 disk-passphrase z-disk-passphrase"))
        self.assertEqual(self.sent(), "P P C C B B P P C")

    def test_a_failed_try_isnt_one_of_the_two(self):
        (self.t / "pi-rc").write_text("255\n0\n1\n0\n")
        self.run_it("restart", TYPIST_TRIES="6")
        self.assertEqual(self.sent(), "P P P P B B")

    def test_from_the_environment(self):
        for env, want, conf in (("no", "P P P P P", None), ("z-disk-passphrase", "P P C C P P C", None),
                                ("disk-passphrase", "P P B B P P B", self.conf("none.conf", TYPIST=PI, TYPIST_SERIAL=SERIAL))):
            with self.subTest(env=env):
                shutil.rmtree(self.t / "m/a100.local", ignore_errors=True)
                (self.t / "pi.jsonl").unlink(missing_ok=True)
                self.system(SERIAL)
                self.run_it("restart", conf=conf, BS1_TYPE_BACKUP=env)
                self.assertEqual(self.sent(), want, self.out)

    def test_the_confs_alone(self):
        """TYPIST_BACKUP in the environment is nobody's word."""
        self.run_it("restart", conf=self.conf("none.conf", TYPIST=PI, TYPIST_SERIAL=SERIAL), TYPIST_BACKUP="disk-passphrase")
        self.assertEqual(self.sent(), "P P P P P")

    def test_left_out(self):
        (self.t / "keys/empty").write_text("")
        (self.t / "keys/newline").write_text("two\n")
        r, _ = self.run_it("restart", conf=self.with_backup("gone empty newline disk-passphrase"))
        self.assertEqual(self.sent(), "P P B B P P B")
        for why in ("no passphrase in %s/keys/gone", "no passphrase in %s/keys/empty", "%s/keys/newline has a byte that isn't printable"):
            self.assertIn("a backup passphrase left out: " + why % self.t, r.stderr)

    def test_no_key_for_the_drive(self):
        """No file matches the drive's key: the backups, all of them named."""
        (self.drive / "keys/disk-passphrase").write_text("not here")
        r, _ = self.run_it("restart", key="drive")
        self.assertEqual(self.sent(), "B B P P B B P")
        self.assertEqual([x for x in self.typist_lines(r) if "typed " in x and "(backup: " not in x and "gave-up" not in x], [])
        self.assertIn("matches the key on a100's drive, or that key couldn't be read: the Pi types the backups alone", r.stderr)

    def test_a_named_file_that_cant_be_typed(self):
        r, _ = self.run_it("restart", key="gone", BS1_WAIT_HOST="300")
        self.refused(r, "no passphrase in")

    def test_told_no(self):
        r, _ = self.run_it("restart", key="no", BS1_WAIT_HOST="900")
        self.assertEqual((self.typist_lines(r), self.pi()), ([], []))

    def test_never_into_a_system_that_is_up(self):
        (self.t / "pingable").write_text("a100.local\n")
        self.run_it("restart")
        self.assertEqual(self.pi(), [])

    def test_bad_names(self):
        for env, conf in (({"BS1_TYPE_BACKUP": "../id_ed25519"}, None), ({}, self.conf("bad.conf", TYPIST=PI, TYPIST_SERIAL=SERIAL, TYPIST_BACKUP="a/b"))):
            with self.subTest(env=env):
                r, log = self.run_it("restart", conf=conf, **env)
                self.assertEqual((r.returncode, log), (1, []), self.out)
                self.assertIn("TYP", r.stderr)


class DriveCase(Case):

    def setUp(self):
        super().setUp()
        self.key_on_drive(SECRET)
        (self.t / "keys/b-disk-passphrase").write_text("another")
        # What is hashed here is on standard input alone.
        exe(self.t / "bin/sha256sum", f'#!/bin/sh\necho "sha256sum $*" >>"$T/hashed"\nexec {shutil.which("sha256sum")} "$@"\n')

    def key_on_drive(self, text):
        (self.drive / "keys/disk-passphrase").write_text(text)

    def nowhere(self, secret=SECRET, keys=(KEY,)):
        """Neither the passphrase nor its hash, but for the key files and what the Pi got."""
        ok = {self.t / "keys" / k for k in keys} | {self.drive / "keys/disk-passphrase", self.t / "pi.jsonl"}
        digest = hashlib.sha256(secret.encode()).hexdigest()
        for s in (secret, digest):
            self.assertNotIn(s, self.out)
            for p in self.t.rglob("*"):
                if p.is_file() and not p.is_symlink() and p not in ok:
                    self.assertNotIn(s.encode(), p.read_bytes(), p)
        for c in self.pi():
            self.assertEqual(c["stdin"], secret)
            for s in (json.dumps(secret)[1:-1], digest):
                self.assertNotIn(s, json.dumps([c["argv"], list(c["env"].values())]))
        self.assertEqual(set((self.t / "hashed").read_text().splitlines()), {"sha256sum "})


class Drive(DriveCase):
    """BS1_TYPE_KEY=drive: the file here with the bytes of the drive's own key."""

    def test_restart(self):
        self.system(SERIAL)
        self.up_after(1)
        r, log = self.run_it("restart", key="drive")
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)
        # Read while the drive is there: before bs1-release lets go of it.
        release, = [i for i, ln in enumerate(log) if ln.startswith("root@a100.local sh -s -- '")]
        self.assertLess(log.index("root@a100.local key"), release)
        self.assertLess(release, log.index("root@a100.local look"))
        self.assertEqual(self.pi()[0]["stdin"], SECRET)
        self.nowhere()

    def test_reboot_from_the_stick_then_wait_host(self):
        self.system(SERIAL, name=STICK)
        self.seen.parent.joinpath("rescue-ip").write_text(STICK + "\n")
        self.up_after(1)
        r, log = self.run_it("reboot", key=None)
        self.assertEqual(r.returncode, 0, self.out)
        self.assertLess(log.index(f"backotter@{STICK} key"), log.index(f"backotter@{STICK} reboot"))
        self.assertTrue((self.t / "key-cmd").read_text().startswith("sudo -n sh -c '"))
        self.assertEqual(self.seen.read_text(), f"1800000000 {KEY} 192.0.2.77\n")
        self.nowhere()
        r, _ = self.run_it("wait-host", key="drive")
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)
        self.nowhere()

    def test_identical_files(self):
        """The first by name."""
        keys = (KEY, "a-disk-passphrase", "disk-passphrase", "z-disk-passphrase")
        for k in keys[1:]:
            (self.t / "keys" / k).write_text(SECRET)
        (self.t / "keys/a-other").write_text(SECRET)        # not so named: never looked at
        self.system(SERIAL, name=STICK)
        self.seen.parent.joinpath("rescue-ip").write_text(STICK + "\n")
        self.run_it("reboot", key=None)
        self.assertEqual(self.seen.read_text(), "1800000000 a-disk-passphrase 192.0.2.77\n")
        self.nowhere(keys=(*keys, "a-other"))

    def test_mybig512s_key_lent(self):
        self.key_on_drive("the old drive's")
        (self.t / "keys/mybig512-disk-passphrase").write_text("the old drive's")
        self.system(SERIAL)
        self.up_after(1)
        r, _ = self.run_it("restart", key="drive", conf=self.conf(TYPIST=PI, TYPIST_SERIAL=SERIAL, BACKUP_LABEL="mybig512"))
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)
        self.assertIn("LABEL=mybig512", (self.t / "key-cmd").read_text())
        self.nowhere("the old drive's", keys=("mybig512-disk-passphrase",))

    def test_nothing_to_type(self):
        """A person is asked at once; the restart goes on, by either way."""
        def gone():
            (self.drive / "keys/disk-passphrase").unlink()

        for name, spoil in (("no match", lambda: self.key_on_drive(SECRET + "2")), ("empty", lambda: self.key_on_drive("")),
                            ("unreadable", gone), ("no answer", lambda: (self.t / "key-fails").touch())):
            (self.t / "keys/empty-disk-passphrase").write_text("")
            for at in ("a100.local", STICK):
                with self.subTest(name=name, at=at):
                    for m in list((self.t / "m").iterdir()) + list((self.t / "off").iterdir()):
                        shutil.rmtree(m)
                    (self.t / "clock").write_text("0")
                    self.key_on_drive(SECRET)
                    spoil()
                    self.system(SERIAL, name=at)
                    if at == STICK:
                        self.seen.parent.joinpath("rescue-ip").write_text(STICK + "\n")
                        r, log = self.run_it("reboot", key=None)
                        self.assertEqual(r.returncode, 0, self.out)
                        self.assertEqual(self.seen.read_text(), "1800000000 - 192.0.2.77\n")
                        r, _ = self.run_it("wait-host", key="drive", BS1_WAIT_HOST="300")
                    else:
                        r, log = self.run_it("restart", key="drive", BS1_WAIT_HOST="300")
                    self.assertTrue([ln for ln in log if ln.endswith(f"@{at} reboot")], log)
                    self.refused(r, "no passphrase file in")
                    self.assertIn("matches the key on a100's drive", r.stdout)

    def test_a_key_with_a_newline(self):
        self.key_on_drive("two\n")
        (self.t / "keys/b-disk-passphrase").write_text("two\n")
        self.system(SERIAL)
        r, _ = self.run_it("restart", key="drive", BS1_WAIT_HOST="300")
        self.refused(r, "b-disk-passphrase has a byte that isn't printable ASCII")

    def test_not_asked_to_type(self):
        """A restart that nobody types at, or with a file named, leaves the drive alone."""
        for key in (None, KEY):
            with self.subTest(key=key):
                shutil.rmtree(self.t / "m/a100.local", ignore_errors=True)
                self.system(SERIAL)
                _, log = self.run_it("restart", key=key, BS1_WAIT_HOST="300")
                self.assertIn("root@a100.local look", log)
                self.assertNotIn("root@a100.local key", log)


class Unasked(DriveCase):
    """No BS1_TYPE_KEY: the Pi types all the same where a prompt can come, later than a boot that opens by
    itself takes; never on a system with no encryption."""

    def go_on(self, *args, **env):
        env.setdefault("key", None)
        return self.run_it(*args, **env)

    def test_luks_or_zfs(self):
        self.up_after(1)
        for f, text in (("fstypes", "crypto_LUKS\n"), ("zfs-enc", "off\n-\naes-256-gcm\n")):
            with self.subTest(f=f):
                for x in ("pi.jsonl", "took", "fstypes", "zfs-enc"):
                    (self.t / x).unlink(missing_ok=True)
                shutil.rmtree(self.t / "m/a100.local", ignore_errors=True)
                (self.t / "clock").write_text("0")
                (self.t / f).write_text(text)
                self.system(SERIAL)
                r, log = self.go_on("restart")
                self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)
                self.assertEqual([x["at"] for x in self.pi()], [240])       # wait-host's 30 s, then 210
                self.assertLess(log.index("root@a100.local crypt"), log.index("root@a100.local key"))
                self.nowhere()

    def test_reboot_from_the_stick_then_wait_host(self):
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        self.system(SERIAL, name=STICK)
        self.seen.parent.joinpath("rescue-ip").write_text(STICK + "\n")
        self.up_after(2)
        r, _ = self.go_on("reboot")
        self.assertEqual(self.seen.read_text(), f"1800000000 {KEY} 192.0.2.77 crypt\n", self.out)
        r, _ = self.go_on("wait-host")      # by default, time for all tries and the boot after
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1", "TYPIST=typed 2"]), self.out)
        self.assertEqual([x["at"] for x in self.pi()], [240, 360])

    def test_reboot_of_the_installed_system(self):
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        self.system(SERIAL)
        self.up_after(1)
        r, _ = self.go_on("reboot")
        self.assertEqual((r.returncode, self.typist_lines(r)), (0, ["TYPIST=typed 1"]), self.out)

    def test_attended(self):
        """A prompt is expected: early."""
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        (self.seen.parent / "attended").write_text("phase 1 x: UNLOCK=attended\n")
        self.system(SERIAL)
        self.up_after(1)
        r, _ = self.go_on("restart")
        self.assertEqual((r.returncode, [x["at"] for x in self.pi()]), (0, [90]), self.out)

    def test_late_by_word(self):
        """BS1_TYPE_LATE with BS1_TYPE_KEY (bs1-all's): encryption isn't asked after."""
        self.system(SERIAL)
        self.up_after(1)
        r, _ = self.go_on("restart", key="drive", BS1_TYPE_LATE="yes")
        self.assertEqual((r.returncode, [x["at"] for x in self.pi()]), (0, [240]), self.out)

    def test_not_encrypted(self):
        """The drive isn't even mounted for its key (ZimaOS mustn't)."""
        self.system(SERIAL)
        r, log = self.go_on("restart", BS1_WAIT_HOST="900")
        self.assertEqual((r.returncode, self.typist_lines(r), self.pi()), (1, [], []), self.out)
        self.assertNotIn("root@a100.local key", log)

    def test_told_no(self):
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        self.system(SERIAL)
        r, log = self.go_on("restart", key="no", BS1_WAIT_HOST="900")
        self.assertEqual((r.returncode, self.typist_lines(r), self.pi()), (1, [], []), self.out)
        self.assertNotIn("root@a100.local key", log)

    def test_cant(self):
        """Nobody is asked for a prompt that may never come: a word on stderr."""
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        self.key_on_drive("another one")
        self.system(SERIAL)
        r, _ = self.go_on("restart", BS1_WAIT_HOST="900")
        self.assertEqual((self.typist_lines(r), self.pi()), ([], []), self.out)
        self.assertIn("should a100 ask for a passphrase, the Pi won't type it: no passphrase file in", r.stderr)

    def test_a_recovery_key(self):
        """GNOME OS's kept header, its key lent to the drive."""
        self.key_on_drive("cbde-fghi")
        (self.t / "keys/a100-gnomeos-recovery-key").write_text("cbde-fghi")
        (self.t / "fstypes").write_text("crypto_LUKS\n")
        self.system(SERIAL)
        self.up_after(1)
        r, _ = self.go_on("restart")
        self.assertEqual((r.returncode, [x["stdin"] for x in self.pi()]), (0, ["cbde-fghi"]), self.out)


class Cycle(DriveCase):
    """cycle's wait-host, by the run's own baseline/unlock.txt (T/unlock-says)."""

    def setUp(self):
        super().setUp()
        ssh = (self.t / "bin/ssh").read_text()
        self.assertIn("case $l in\n*'keys/", ssh)
        exe(self.t / "bin/ssh", ssh.replace("case $l in\n*'keys/", r"""case $l in
*' -s') in=$(cat); case $in in *baseline/unlock.txt*) echo "unlock $(cat "$T/unlock-says")"; echo "firmware uefi"; exit ;; esac
    printf '%s\n' "$in" | "$T/bin/ssh-machines" "$@"; exit ;;
*'keys/""", 1))
        self.saved_copy()
        # Each step of a round is logged, with its environment, and not run.
        real = self.here / "backshot1"
        text = real.read_text()
        self.assertEqual(text.count('"$0" "$step" ${args[@]+"${args[@]}"} </dev/null || rc=$?'), 1)
        real.unlink()
        exe(real, text.replace('"$0" "$step" ${args[@]+"${args[@]}"} </dev/null || rc=$?', '"$T/step" "$step" || rc=$?'))
        exe(self.t / "step", '#!/bin/sh\necho "$1 ${BS1_TYPE_KEY-unset} ${BS1_TYPE_LATE-unset}" >>"$T/steps"\n[ "$1" != verify ]\n')

    def cycle(self, unlock, *serials, **env):
        (self.t / "unlock-says").write_text(unlock + "\n")
        self.system(*serials)
        s = self.t / "steps"
        s.unlink(missing_ok=True)
        r, _ = self.run_it("cycle", ST.RUN, "1", "--erase-serial", A100, **{"key": None, **env})
        return r, dict(ln.split(" ", 1) for ln in s.read_text().splitlines()) if s.exists() else {}

    def test_what_wait_host_gets(self):
        for unlock, env, want in (("drive", {}, "drive yes"), ("own", {}, "drive yes"), ("none", {}, "no unset"),
                                  ("drive", {"key": "no"}, "no unset"), ("attended", {}, "drive no")):
            with self.subTest(unlock=unlock, env=env):
                r, steps = self.cycle(unlock, SERIAL, **env)
                self.assertEqual(steps.get("wait-host"), want, self.out)
                shutil.rmtree(self.t / "m/a100.local")

    def test_attended_only_with_a_pi_that_can(self):
        """Refused before anything changes."""
        for why, serials, env in (("isn't seen on a100's USB", ("other",), {}), ("BS1_TYPE_KEY=no", (SERIAL,), {"key": "no"}),
                                  ("has no TYPIST", (SERIAL,), {"conf": self.conf("plain.conf")}),
                                  ("matches the key on a100's drive", (SERIAL,), {"spoil": True})):
            with self.subTest(why=why):
                self.key_on_drive("else" if env.pop("spoil", None) else SECRET)
                r, steps = self.cycle("attended", *serials, **env)
                self.assertEqual((r.returncode, steps), (1, {}), self.out)
                self.assertIn(why, r.stderr)
                self.assertIn("restore it by hand", r.stderr)
                shutil.rmtree(self.t / "m/a100.local")


class Refuses(Case):
    def test_nobody_asked(self):
        """No BS1_TYPE_KEY and no encryption: nothing, and the look is used up all the same."""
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
                self.seen.write_text(f"1800000000 {KEY} 192.0.2.77\n")     # an older restart's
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
                self.seen.write_text(f"1800000000 {KEY} 192.0.2.77\n")
                (self.t / "clock").write_text("0")
                (self.t / "keys" / KEY).unlink(missing_ok=True)
                if text is not None:
                    (self.t / "keys" / KEY).write_text(text)
                r, _ = self.run_it("wait-host", BS1_WAIT_HOST="300")
                self.refused(r, why)

    def test_the_conf(self):
        for kv in ({"TYPIST": "-oProxyCommand=x@y", "TYPIST_SERIAL": SERIAL}, {"TYPIST": PI}, {"TYPIST": PI, "TYPIST_SERIAL": "a b"}):
            with self.subTest(kv=kv):
                r, log = self.run_it("wait-host", conf=self.conf("bad.conf", **kv))
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn("TYPIST", r.stderr)

    def test_the_testbeds(self):
        """Each Linux testbed has a Pi of its own, its serial number the Pi's host name; the FreeBSD lanes none."""
        pis = {}
        for f in BS1.glob("*.conf"):
            kv = dict(ln.split("=", 1) for ln in f.read_text().splitlines() if ln.startswith("TYPIST"))
            if kv:
                pis[f.stem] = kv
        self.assertEqual(pis, {n: {"TYPIST": f"root@{n}keyboard.local", "TYPIST_SERIAL": f"{n}keyboard",
                                   "TYPIST_BACKUP": f'"disk-passphrase {n}-disk-passphrase"'}
                               for n in ("a100", "g3", "x13")})
        for k in ("TYPIST", "TYPIST_SERIAL"):
            self.assertEqual(len({kv[k] for kv in pis.values()}), 3, k)
        self.assertIn("\nhostname >$G/strings/0x409/serialnumber\n", (BS1 / "typist/usbkbd-gadget").read_text())


# bs1-all's fake backshot1, with the Pi's lines (BS1FAKE/typist) said first
# when BS1_TYPE_KEY is set, and that variable logged at every step.
FAKE = r'''#!/usr/bin/env python3
import json, os, sys
d = os.environ["BS1FAKE"]
key = os.environ.get("BS1_TYPE_KEY")
with open(os.path.join(d, "keys.jsonl"), "a") as f:
    f.write(json.dumps([sys.argv[3], key]) + "\n")
with open(os.path.join(d, "late"), "a") as f:
    f.write(f"{sys.argv[3]} {os.environ.get('BS1_TYPE_LATE')}\n")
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
        confs.mkdir(exist_ok=True)
        for l in ("x13", "a100"):
            shutil.copy(BS1 / f"{l}.conf", confs)
        (self.keys / "x13-disk-passphrase").write_text(SECRET)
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

    def untyped(self, typist, parked=False, **kw):
        rows = self.rows([ALL.lib("lib-k", "x13", "k-1", ALL.X13, **kw)], lanes=("x13",))
        (self.fake / "typist").write_text(typist)
        self.rules([{"step": s, "sleep": 1.5} for s in ("cycle", "wait-host")])
        self.start(rows)
        self.assertIn("parked=1" if parked else "passed=1", self.wait_done())
        self.assert_no_driver_errors()
        return [(l[2], l[3], l[4]) for l in self.jlines() if l[3] in ("TYPED", "NEED-PASSPHRASE") or l[2] == "row" and l[3] == "OK"]

    def test_a_boot_that_should_open_by_itself(self):
        """A cycle row's: the Pi types late if it asks, and the journal says that it shouldn't have."""
        got = self.untyped("TYPIST=typed 1\n", unlock="mybig512-label")
        self.assertEqual(self.passed(), [("cycle", "drive")] * 2)
        late = "by x13keyboard, try 1, at a boot that should have needed no one"
        self.assertEqual(got, [("A.cycle", "TYPED", late), ("B.cycle", "TYPED", late),
                               ("row", "OK", "passed A,B; x13keyboard typed at A.cycle, B.cycle, which should have needed no one")])

    def test_it_typed_in_vain(self):
        got = self.untyped("TYPIST=typed 1\nTYPIST=gave-up after 1 tries; the last: typed\n", unlock="drive")
        self.assertEqual([x[1] for x in got], ["TYPED", "NEED-PASSPHRASE"] * 2 + ["OK"])
        self.assertIn("type x13's own keys/disk-passphrase at x13", got[1][2])

    def test_it_typed_in_vain_at_an_old_run(self):
        """The drive, and so the restored volume, has mybig512's key then."""
        for unlock in ("mybig512-label", "mybig512-xfs"):
            with self.subTest(unlock=unlock):
                got = self.untyped("TYPIST=gave-up after 1 tries; the last: typed\n", unlock=unlock)
                self.assertIn("type ~/.ssh/backshot1/mybig512-disk-passphrase at x13", got[0][2])

    def test_never_without_encryption(self):
        self.assertEqual(self.untyped("TYPIST=typed 1\n", unlock="none", mode="steps")[-1][2], "passed A,B")
        self.assertEqual(self.passed(), [("wait-host", "no")] * 2)

    def test_b_after_an_a_that_was_typed(self):
        """B's backup then says attended, which cycle refuses: by its steps."""
        self.rules([])
        (self.runs / ALL.X13 / "k-1/baseline").mkdir(parents=True)
        (self.runs / ALL.X13 / "k-1/baseline/unlock.txt").write_text("attended: typed at this boot\n")
        got = self.untyped("", unlock="mybig512-label")
        self.assertEqual(got, [("row", "OK", "passed A,B")])
        steps = [c["step"] for c in self.calls("x13")]
        self.assertLess(steps.index("wait-host"), steps.index("cycle"))     # A by steps, B (no such baseline) by cycle
        self.assertTrue([l for l in self.jlines() if l[2] == "A.cycle" and "x13keyboard typing if it asks" in l[4]])
        # Its run says that someone typed: early, as cycle has it.  B's says no such thing: late.
        late = (self.fake / "late").read_text().splitlines()
        self.assertIn("wait-host no", late)
        self.assertIn("cycle yes", late)

    def test_typed(self):
        got = self.typed("backshot1: x\nTYPIST=failed 1 no connection\nTYPIST=typed 2\n")
        self.assertEqual([(l[2], l[3], l[4]) for l in got],
                         [(f"{h}.wait-host", "TYPED", "by x13keyboard, try 2") for h in "AB"])
        self.assertEqual(self.passed(), [("wait-host", "drive")] * 2)

    def test_typed_a_backup(self):
        got = self.typed("TYPIST=typed 1\nTYPIST=typed 3 (backup: disk-passphrase)\n")
        self.assertEqual([l[4] for l in got][:2], ["by x13keyboard, try 1", "by x13keyboard, try 3 (backup: disk-passphrase)"])

    def test_gave_up(self):
        got = self.typed("TYPIST=typed 1\nTYPIST=gave-up after 1 tries; the last: typed\n", **{"import": "none"})
        self.assertEqual([l[3] for l in got], ["TYPED", "NEED-PASSPHRASE"] * 2)
        self.assertIn("type x13's own keys/disk-passphrase at x13: 1 prompt (x13keyboard won't type: after 1 tries;", got[1][4])
        self.assertEqual(self.passed(), [("wait-host", "drive")] * 2)

    def test_gave_up_but_up_already(self):
        """Nobody is asked for a system that is up by then."""
        self.assertEqual(self.typed("TYPIST=gave-up x\n", sleep=0), [])

    def test_without_a_typist(self):
        self.no_typist()
        got = self.typed("", lane="a100")
        self.assertEqual([x[3] for x in got], ["NEED-PASSPHRASE"] * 2)
        self.assertNotIn("won't type", got[0][4])
        self.assertEqual(self.passed(), [])

    def test_dry_run(self):
        rows = self.rows([ALL.boot("bs-b", "x13", unlock="attended", mode="steps"), ALL.kboot("bs-k", "x13")], lanes=("x13",))
        lines = [l.strip() for l in self.bs1all("dry-run", "--rows", str(rows), check=0).stdout.splitlines()]
        typed = [l for l in lines if "typed boot" in l]
        pi = "# typed boot: x13keyboard types it, NEED-PASSPHRASE if it can't"
        key = "BS1_TYPE_KEY=drive"
        self.assertIn(f"I.wait-host: BS1_WAIT_HOST=2700 {key} backshot1 --on x13 wait-host   {pi}", typed)
        self.assertIn(f"I.restart: BS1_WAIT_HOST=2700 {key} backshot1 --on x13 restart   {pi}", typed)
        # An installer started by kexec stays a person's.
        k, = [l for l in typed if "wait-install" in l]
        self.assertTrue(k.endswith("# typed boot: NEED-PASSPHRASE after 360 s"), k)
        self.assertNotIn(key, k)


if __name__ == "__main__":
    unittest.main()
