"""BackShot1's testbeds (README.md, "Testbeds"): a100 (the machine called
thinkpad until 2026-12-13), x13 and g3 (choubox until then), each a conf beside the driver.
Which conf BS1_CONF means, the names the machine may answer to, state and lock
by machine, the refusals (another machine's disk, a testbed that isn't ready,
BACKUP_REPO without the scripts for it), and a backup from before the rename.

No network, no machine: ssh is a fake whose machines are directories, T/m/NAME
holding the disk serials of the machine that answers as NAME.  It runs
machine_check's command for real, against a fake lsblk (or diskinfo)."""

import hashlib
import io
import json
import os
import re
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
BASH = shutil.which("bash")
A100, X13, G3 = "S7XMNF0Y787118", "214532A60C34", "TTSMA259LX00914"
RUN = "debian-13-20261201-101010"
NONE = object()     # go(conf=NONE): no BS1_CONF at all

# Every step that changes the installed system or the drive, reboots, or lasts.
WRITES = (["stage", "TOOLS"], ["adopt"], ["phase1"], ["phase1", "--detach"], ["to-stick"], ["to-stick", "--no-drive"],
          ["save-run", RUN], ["put-run", RUN], ["release-drive"], ["phase2", RUN], ["reboot"], ["verify", RUN], ["check-boot", RUN], ["reboot-other"])

SSH = r"""#!/bin/bash
exec 9>&-    # as ssh itself does with every descriptor but 0-2
# ssh's own words (fd 3) go to -E's file where there is one, as ssh's do; with
# LogLevel=DEBUG1 (the first LogLevel counts) they say how far it got (says).
exec 3>&2
level=
says() { [ "$level" != DEBUG1 ] || printf '%s\r\n' "$*" >&3; }
for a; do [ "${l:-}" != -E ] || exec 3>>"$a"; l=$a; case $a in LogLevel=*) level=${level:-${a#*=}} ;; esac; case $a in root@*|backotter@*) who=$a ;; esac; done
M=$T/m/${who#*@}
[ -d "$M" ] || { echo "ssh: $who: no route" >&3; exit 255; }
says "debug1: Connecting to ${who#*@} [${who#*@}] port 22."
# sshd's penalty: so many connections dropped (M/drops).
n=$(cat "$M/drops" 2>/dev/null || echo 0)
[ "$n" -eq 0 ] || { echo $((n - 1)) >"$M/drops"; echo "$who dropped" >>"$T/log"
    echo "kex_exchange_identification: read: Connection reset by peer" >&3; exit 255; }
# A machine not adopted yet has the old login (M/old-login), the others the
# pinned key, whose options name IdentitiesOnly.
login=pinned takes=pinned
case "$*" in *IdentitiesOnly*) ;; *) login=old ;; esac
[ ! -e "$M/old-login" ] || takes=old
[ ! -e "$M/no-login" ] || takes=none
[ $login = $takes ] || { echo "$who: Permission denied" >&3; exit 255; }
says "Authenticated to ${who#*@} ([${who#*@}]:22) using \"publickey\"."
says "debug1: Sending command: $l"    # with its line breaks, as ssh's
case $l in
*'|| exit 96') echo "$who check" >>"$T/log"; SERIALS=$M/serials sh -c "$l"; exit ;;
# drive_check's: the drive's files match, or with T/drive-check-real, the
# script for real against T/drive (T/drop_caches the kernel's).
*'sh -s -- drive-check') echo "$who drivecheck" >>"$T/log"
    if [ -e "$T/drive-check-real" ]; then sed "s#/proc/sys/vm/drop_caches#$T/drop_caches#g" | PATH=$T/drivebin:$PATH sh -s; exit; fi
    cat >/dev/null; echo "DRIVE-CHECK OK 1"; exit 0 ;;
true) exit 0 ;;
# stage's, with T/stage-for-real: the drive's directory, and what it runs there.
*'; echo "$d"') [ ! -e "$T/stage-for-real" ] || echo "$T/drive" ;;
*--version*) [ ! -e "$T/stage-for-real" ] || { printf '%s\n' "$who stage" >>"$T/log"; sh -c "$l"; exit; } ;;
esac
case $l in
# stick_switch's, for real, up to the bs1-stick-switch here (Switch's fake).
*'bs1-stick-switch" internal'*) echo "$who switch" >>"$T/log"; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
# rescue_entry's on the Linux stick, the same way, up to Case's fake bs1-rescue-entry.
*'bs1-rescue-entry"'*) echo "$who entry" >>"$T/log"; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
# save_run's and put_run's, for real, the drive at $T/drive (the fake findmnt).
*'runs/.put.'*) echo "$who put" >>"$T/log"; [ ! -e "$T/broken" ] || exit 5
    # The connection lost after so many bytes: the machine sees the end.
    [ ! -e "$T/cut" ] || { head -c "$(cat "$T/cut")" | PATH=$T/drivebin:$PATH bash -c "$l"; exit 255; }
    PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
*'-T -'*) echo "$who save" >>"$T/log"; [ ! -e "$T/broken" ] || exit 5; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
esac
printf '%s\n' "$who $l" >>"$T/log"
case $l in
*"bs1-list\" --resolve"*) echo "$RUN" ;;
*'bs1-list"'*) cat "$T/list"; [ ! -e "$T/list-fails" ] || exit 4 ;;
*'bs1-backup" --detach') [ ! -e "$T/start-rc" ] || exit "$(cat "$T/start-rc")" ;;
*'sh -s -- rescue-entry') cat >"$T/entry-stdin"; [ ! -e "$T/entry-fails" ] || exit 1 ;;
*guard*|*'sh -s -- '*) cat >/dev/null ;;
*' -s') cat >/dev/null; printf 'unlock none\nfirmware uefi\n' ;;
*'phase1.exit 2>'*) [ ! -e "$T/polls-fail" ] || exit 255; echo 0 ;;
*'tail -n 30'*phase1.out) [ ! -s "$T/tails-fail" ] || { sed -i.b 1d "$T/tails-fail"; exit 255; }; echo "RUN=$RUN" ;;
*'bs1-backup"') [ ! -e "$T/backup-cut" ] || exit 255; [ ! -e "$T/backup-fails" ] || { echo "STOPPED"; exit 3; }
    echo "RUN=$RUN"; if [ -e "$T/hang" ]; then touch "$T/hanging"; exec "$SLEEP" 60; fi ;;
*'grep -qx STICK_SWITCH'*) [ ! -e "$T/old-stage" ] || exit 1 ;;
*bs1-to-stick*) [ ! -e "$T/stays" ] || exit 0; mv "$M" "$T/m/192.0.2.54" ;;
# phase2's: the stick's boot id (T/boots: one line for each time it is asked,
# the last one's for good; empty, none), alone before the restore, then with
# restore.exit, which a boot other than the restore's hasn't got.
# With T/restore-rc, the restore failed, and with T/strict left its strict.txt.
'echo "BOOT='*) b=b1; [ ! -e "$T/boots" ] || { b=$(head -n 1 "$T/boots"); [ "$(wc -l <"$T/boots")" -lt 2 ] || sed -i.b 1d "$T/boots"; }
    echo "BOOT=$b"
    case $l in *restore.exit*) ;; *) exit 0 ;; esac
    [ ! -e "$T/no-exit" ] || exit 0
    [ ! -e "$T/restore-rc" ] || { cat "$T/restore-rc"; [ ! -e "$T/strict" ] || { n=$T/drive/backshot1/runs/$RUN/restores/stopped; mkdir "$n"; echo "found it" >"$n/strict.txt"; }; exit 0; }
    echo 0 ;;
# With T/strict, a round's restore left its strict.txt on the drive.
*bs1-verify*) [ ! -e "$T/strict" ] || { n=$(ls "$T/drive/backshot1/runs/$RUN/restores" | wc -l | tr -d ' ')
        mkdir "$T/drive/backshot1/runs/$RUN/restores/r$n"; echo "found $n" >"$T/drive/backshot1/runs/$RUN/restores/r$n/strict.txt"; }
    [ ! -e "$T/verify-rc" ] || { echo "RESULT FAIL"; exit "$(cat "$T/verify-rc")"; } ;;
*'systemctl reboot'*) mv "$M" "$T/m/$(cat "$T/restored-as")" ;;
*'ls $v'*) echo 7 ;;
esac
exit 0
"""


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)


def conf_text(**kv):
    return "".join(f'{k}="{v}"\n' for k, v in kv.items())


@unittest.skipUnless(BASH, "needs bash")
class Case(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-tb-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        for d in ("bin", "keys", "m", "tmp", "TOOLS"):
            (self.t / d).mkdir()
        for f in ("id_ed25519", "known_hosts", "id_ed25519.pub", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub",
                  "rest-password"):
            (self.t / "keys" / f).write_text("x")
        for b in ("bko-holt", "rustic-bko"):
            exe(self.t / "TOOLS" / b, "#!/bin/sh\n")
        exe(self.t / "bin/ssh", SSH)
        exe(self.t / "bin/scp", '#!/bin/sh\necho "scp" >>"$T/log"\n')
        exe(self.t / "bin/sleep", '#!/bin/sh\n[ ! -x "$T/on-sleep" ] || "$T/on-sleep"\nexit 0\n')
        exe(self.t / "bin/ping", "#!/bin/sh\nexit 1\n")
        shtools.short_sweep(self.t / "bin")
        # With no T/arp: a neighbour that is no testbed's, as a LAN always has.
        # With none at all arp_an, on a Mac, asks launchd for the Mac's own ARP
        # table, with short sleeps (test_bs1_find_rescue.py tests that, with a
        # launchctl of its own).  The one here fails: never the real one.
        exe(self.t / "bin/arp", '#!/bin/sh\ncat "$T/arp" 2>/dev/null || echo "? (192.0.2.1) at 02:00:00:00:00:01 [ether] on eth0"\n')
        exe(self.t / "bin/launchctl", "#!/bin/sh\nexit 5\n")
        exe(self.t / "bin/lsblk", '#!/bin/sh\n[ "$*" = "-dno SERIAL" ] || exit 2\ncat "$SERIALS"\n')
        # FreeBSD's, and the stick's mdo.
        exe(self.t / "bin/sysctl", "#!/bin/sh\necho da0 nda0\n")
        exe(self.t / "bin/diskinfo", '#!/bin/sh\nprintf "/dev/$2\\n\\t512\\t# sectorsize\\n"\n'
                                     '[ "$2" != nda0 ] || printf "\\t%s\\t# Disk ident.\\n" "$(cat "$SERIALS")"\n')
        exe(self.t / "bin/mdo", '#!/bin/sh\nexec "$@"\n')
        (self.t / "drivebin").mkdir()
        exe(self.t / "drivebin/findmnt", '#!/bin/sh\necho "$T/drive"\n')
        exe(self.t / "drivebin/sudo", '#!/bin/sh\nshift\nexec "$@"\n')
        self.locks = self.t / "backotter-work/backshot1-locks"
        # The driver among its scripts with bs1-rustic there, which the Linux
        # testbeds' BACKUP_REPO needs (Repo has the driver without it).
        (self.t / "here").mkdir()
        self.here = self.t / "here"
        for f in BS1.iterdir():
            if f.name not in ("backshot1", "bs1-rustic"):
                (self.here / f.name).symlink_to(f)
        shutil.copy(BS1 / "backshot1", self.here)
        # g3 as when it is in use, whether it is out of use today or not.
        text, n = re.subn(r"(?m)^TESTBED_READY=.*$", "TESTBED_READY=yes", (BS1 / "g3.conf").read_text())
        self.assertEqual(n, 1, "g3.conf's TESTBED_READY line")
        (self.here / "g3.conf").unlink()
        (self.here / "g3.conf").write_text(text)
        exe(self.here / "bs1-rustic", "#!/bin/sh\n")
        # The Linux stick's: what came with it, and whether bs1.conf did.
        (self.here / "bs1-rescue-entry").unlink()
        exe(self.here / "bs1-rescue-entry", """#!/bin/bash
d=$(dirname "$0")
echo "entry $* with $(cd "$d" && echo *) $(grep -c '^INTERNAL_SERIAL=' "$d/bs1.conf")" >>"$T/log"
[ ! -e "$T/entry-fails" ] || { echo "STOPPED: no stick here"; exit 1; }
""")

    def machine(self, name, *serials):
        (self.t / "m" / name).mkdir()
        (self.t / "m" / name / "serials").write_text("".join(f"{s}\n" for s in serials))

    def conf(self, name="c.conf", **kv):
        kv = {"SOURCE_HOST": "a100", "INTERNAL_SERIAL": A100, "BACKUP_LABEL": "mybig512", **kv}
        (self.t / name).write_text(conf_text(**kv))
        return str(self.t / name)

    def env(self, conf=None, **env):
        e = {"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t), "HOME": str(self.t), "RUN": RUN,
             "SLEEP": shutil.which("sleep"),
             # The testbed's claim, here and never on Chopin.
             "FARM_CLAIM_HOST": "local", "FARM_CLAIM_ID": "test", "TESTBED_CLAIM_DIR": str(self.t / "claims"),
             "BS1_KEYS": str(self.t / "keys"), "TMPDIR": str(self.t / "tmp"), "BS1_PREFIX": "192.0.2", **env}
        if conf is not NONE:
            e["BS1_CONF"] = conf or "a100"
        return e

    def go(self, *args, conf=None, driver=None, **env):
        (self.t / "log").unlink(missing_ok=True)
        r = subprocess.run([BASH, str(driver or self.here / "backshot1"), *[str(self.t / a) if a == "TOOLS" else a for a in args]],
                           capture_output=True, text=True, timeout=60, stdin=subprocess.DEVNULL, env=self.env(conf, **env))
        log = self.t / "log"
        return r, log.read_text().splitlines() if log.exists() else []

    def backup(self, log):
        """The one line of log that starts phase 1."""
        line, = [ln for ln in log if ln.endswith('bs1-backup"')]
        return line

    def saved_copy(self, serial=A100):
        d = self.t / f"backotter-work/backshot1-runs/{serial}/{RUN}"
        (d / "baseline").mkdir(parents=True)
        for f, t in (("layout.json", "{}"), ("PHASE1_OK", hashlib.sha256(b"{}").hexdigest()), ("repo-password", "x"), ("repo-url", "x"),
                     ("baseline/unlock.txt", "none\n"), ("baseline/manifest.tsv", "x")):
            (d / f).write_text(t)
        return d

    def state(self, serial):
        d = self.t / f"tmp/backshot1-state-{serial}"
        d.mkdir(exist_ok=True)
        return d

    def reboot(self, conf):
        """reboot, its log without the two looks for the Pi that types, which all three have (test_bs1_typist.py)."""
        r, log = self.go("reboot", conf=conf)
        looks = [ln for ln in log if "/sys/bus/usb/devices/*/serial" in ln]
        self.assertEqual(len(looks), 1, log)
        keys = [ln for ln in log if 'sha256sum <"$d/backshot1/keys/disk-passphrase"' in ln]
        self.assertEqual(len(keys), 1, log)
        looks += keys
        return r, [ln for ln in log if ln not in looks]


class Confs(unittest.TestCase):
    def read(self, name):
        """The conf as plain sh reads it."""
        keys = ("SOURCE_HOST", "FORMER_NAMES", "INTERNAL_SERIAL", "ONBOARD_MACS", "BACKUP_LABEL", "BACKUP_FSTYPE", "BACKUP_REPO", "TESTBED_READY",
                "LANE_OS", "STICK_SWITCH", "STICK_SERIAL", "USB_MACS_NONE")
        r = subprocess.run(["sh", "-euc", f'. "{BS1 / name}"\n' + "".join(f'echo "{k}=${{{k}:-}}"\n' for k in keys)],
                           capture_output=True, text=True, timeout=10, env={"PATH": os.environ["PATH"]})
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        return dict(ln.split("=", 1) for ln in r.stdout.splitlines())

    def test_the_three(self):
        a, x, c = (self.read(f"{n}.conf") for n in ("a100", "x13", "g3"))
        self.assertEqual((a["SOURCE_HOST"], a["INTERNAL_SERIAL"], a["BACKUP_LABEL"], a["ONBOARD_MACS"]),
                         ("a100", A100, "bs1-a100", "1c:83:41:e8:f7:38"))
        self.assertEqual((x["SOURCE_HOST"], x["INTERNAL_SERIAL"], x["BACKUP_LABEL"], x["ONBOARD_MACS"]),
                         ("x13", X13, "bs1-x13", "84:a9:38:9f:66:52"))
        self.assertEqual((c["SOURCE_HOST"], c["INTERNAL_SERIAL"], c["BACKUP_LABEL"], c["ONBOARD_MACS"]),
                         ("g3", G3, "bs1-g3", "e0:51:d8:20:b1:d5"))
        self.assertEqual([k["FORMER_NAMES"] for k in (a, x, c)], ["thinkpad", "thinkpad", "choubox"])
        self.assertEqual([a["TESTBED_READY"], x["TESTBED_READY"]], ["", ""])
        self.assertIn(c["TESTBED_READY"], ("yes", "no"))      # said either way: no while g3 is out of use
        for k in (a, x, c):
            self.assertEqual((k["BACKUP_FSTYPE"], k["BACKUP_REPO"]), ("ext4", "rest:http://bs1@192.168.68.197:8432/bs1"))

    def test_the_switch_is_g3s(self):
        """Its stick's serial with it, as the switch writes to that stick."""
        self.assertEqual({n: (c["STICK_SWITCH"], c["STICK_SERIAL"]) for n in ("a100", "a100-bsd", "x13", "x13-bsd", "g3") for c in [self.read(f"{n}.conf")]},
                         {"a100": ("", ""), "a100-bsd": ("", "07188A90D1861099"), "x13": ("", ""),
                          "x13-bsd": ("", "07188A90D1861099"), "g3": ("yes", "FC27186B4E209")})

    def test_the_freebsd_lane_is_the_a100(self):
        a, b = self.read("a100.conf"), self.read("a100-bsd.conf")
        self.assertEqual(b["LANE_OS"], "freebsd")
        for k in ("SOURCE_HOST", "FORMER_NAMES", "INTERNAL_SERIAL", "ONBOARD_MACS"):
            self.assertEqual(a[k], b[k], k)

    def test_x13_bsd_is_the_x13_with_the_lanes_stick_and_its_own_drive(self):
        x, l, b = self.read("x13.conf"), self.read("a100-bsd.conf"), self.read("x13-bsd.conf")
        for k in ("SOURCE_HOST", "FORMER_NAMES", "INTERNAL_SERIAL", "ONBOARD_MACS"):
            self.assertEqual(x[k], b[k], k)
        for k in ("LANE_OS", "BACKUP_LABEL", "STICK_SERIAL"):
            self.assertEqual(l[k], b[k], k)
        def raw(name):
            return dict(ln.split("=", 1) for ln in (BS1 / name).read_text().splitlines() if ln.startswith(("LANE_SERIAL=", "NEVER_SERIAL=")))
        a100, x13 = raw("a100-bsd.conf"), raw("x13-bsd.conf")
        self.assertEqual(a100["NEVER_SERIAL"], x13["NEVER_SERIAL"])
        self.assertNotEqual(a100["LANE_SERIAL"], x13["LANE_SERIAL"])
        self.assertEqual(x13["LANE_SERIAL"], "5403529639613871")


    def test_every_conf_sweeps_the_shared_adapters(self):
        """USB_MACS_NONE is bs1-d7's g3-d7.conf's alone: the repo's confs
        keep the shared USB adapters in their sweeps."""
        for f in sorted(BS1.glob("*.conf")):
            with self.subTest(conf=f.name):
                self.assertEqual(self.read(f.name)["USB_MACS_NONE"], "")


class Selection(Case):
    def test_no_default(self):
        """Named nowhere, nothing runs: not a write, not a look."""
        self.machine("a100.local", A100)
        for args in (*WRITES, ["cycle", RUN, "1", "--erase-serial", A100], ["list"], ["plan", RUN], ["preflight"], ["unlock"],
                     ["find-rescue"], ["wait-host"]):
            for env in ({}, {"BS1_CONF": ""}):
                with self.subTest(args=args, env=env):
                    r, log = self.go(*args, conf=NONE, **env)
                    self.assertEqual((r.returncode, r.stdout, log), (1, "", []))
                    for n in ("a100", "x13", "g3", "nothing done"):
                        self.assertIn(n, r.stderr)
                    self.assertFalse(self.locks.exists())

    def test_usage_needs_no_testbed(self):
        for args in ([], ["--help"]):
            r, _ = self.go(*args, conf=NONE)
            self.assertEqual(r.returncode, 2)
            self.assertIn("backshot1 --on a100|x13|g3 STEP", r.stdout)
            self.assertIn("--on a100-bsd is the FreeBSD lane", r.stdout)
            self.assertNotIn("set -euo", r.stdout)

    def test_on(self):
        """--on NAME is BS1_CONF=NAME, and goes before it."""
        self.machine("a100.local", A100)
        self.machine("x13.local", X13)
        for conf in (NONE, "a100"):
            r, log = self.go("--on", "x13", "release-drive", conf=conf)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(log[-1].startswith("root@x13.local sh -s -- 'bs1-x13'"), log)
        r, log = self.go("--on", conf="a100")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("--on wants a testbed", r.stderr)

    def test_the_testbed_is_said_first(self):
        """Before anything else, here the refusal of another machine."""
        self.machine("a100.local", X13)
        self.machine("192.0.2.9", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        for args in WRITES:
            with self.subTest(args=args):
                r, _ = self.go(*args)
                self.assertEqual(r.stderr.splitlines()[0], f"backshot1: testbed a100, internal disk {A100} (a100.conf): {args[0]}")

    def test_a_testbeds_name_is_enough(self):
        self.machine("a100.local", A100)
        for c in ("a100", "a100.conf", str(self.here / "a100.conf")):
            with self.subTest(conf=c):
                self.assertEqual(self.go("release-drive", conf=c)[0].returncode, 0)
        self.machine("x13.local", X13)
        for c in ("x13", "x13.conf"):
            with self.subTest(conf=c):
                r, log = self.go("release-drive", conf=c)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertTrue(log[-1].startswith("root@x13.local sh -s -- 'bs1-x13'"), log)

    def test_thinkpad_conf_still_works_and_says_so_once(self):
        self.machine("thinkpad.local", A100)     # a backup from before the rename, restored
        for c in ("thinkpad.conf", "thinkpad", str(self.here / "thinkpad.conf")):
            with self.subTest(conf=c):
                r, log = self.go("release-drive", conf=c)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(len(r.stderr.splitlines()), 3)
                self.assertIn("is a100.conf now", r.stderr)
                self.assertIn("its drive and repository changed too", r.stderr)
                self.assertTrue(log[-1].startswith("root@thinkpad.local sh -s"), log)

    def test_choubox_is_g3(self):
        """Its old name, of the conf and of the machine: a notice, and g3's
        own disk, drive and state."""
        for name in ("choubox.local", "g3.local"):
            self.machine(name, G3)
            for how in (["--on", "choubox"], ["--on", "choubox.conf"], "choubox", "choubox.conf", str(self.here / "choubox.conf")):
                with self.subTest(name=name, how=how):
                    args, conf = (how, NONE) if isinstance(how, list) else ([], how)
                    r, log = self.go(*args, "release-drive", conf=conf)
                    self.assertEqual(r.returncode, 0, r.stderr)
                    notice, testbed = r.stderr.splitlines()
                    self.assertIn("is g3.conf now (the machine was renamed): using it", notice)
                    self.assertEqual(testbed, f"backshot1: testbed g3, internal disk {G3} (g3.conf): release-drive")
                    self.assertTrue(log[-1].startswith(f"root@{name} sh -s -- 'bs1-g3'"), log)
            shutil.rmtree(self.t / "m" / name)
        # Another machine under either name is still refused.
        self.machine("choubox.local", X13)
        r, log = self.go("--on", "choubox", "phase1", conf=NONE)
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"has no disk {G3}, so it isn't g3", r.stderr)

    def test_thinkpad_bsd_conf(self):
        self.machine("thinkpad.local", A100)
        r, log = self.go("to-stick", "--no-drive", conf="thinkpad-bsd.conf")
        self.assertIn("is a100-bsd.conf now", r.stderr)
        self.assertNotIn("changed too", r.stderr)
        self.assertIn("is the Linux lane's", r.stderr)

    def test_a_thinkpad_conf_elsewhere_is_its_own(self):
        self.machine("thinkpad.local", A100)
        r, log = self.go("release-drive", conf=self.conf("thinkpad.conf", SOURCE_HOST="thinkpad", BACKUP_LABEL="other"))
        self.assertEqual((r.returncode, r.stderr), (0, f"backshot1: testbed thinkpad, internal disk {A100} (thinkpad.conf): release-drive\n"))
        self.assertIn("'other'", log[-1])

    def test_no_such_conf(self):
        for c in ("nonesuch", str(self.t / "thinkpad.conf")):
            r, log = self.go("phase1", conf=c)
            self.assertEqual(r.returncode, 1)
            self.assertIn("no conf ", r.stderr)
            self.assertEqual(log, [])

    def test_a_conf_without_its_names(self):
        for kv, why in (({"SOURCE_HOST": ""}, "has no SOURCE_HOST"), ({"INTERNAL_SERIAL": ""}, "isn't a plain serial number"),
                        ({"INTERNAL_SERIAL": "x'y"}, "isn't a plain serial number")):
            r, log = self.go("phase1", conf=self.conf(**kv))
            self.assertEqual((r.returncode, log), (1, []))
            self.assertIn(why, r.stderr)

    def test_readiness_is_the_confs_not_the_environments(self):
        self.machine("a100.local", A100)
        r, log = self.go("phase1", conf=self.conf(TESTBED_READY="no"), TESTBED_READY="yes", BACKUP_LABEL="mybig512")
        self.assertEqual((r.returncode, log), (1, []))


class Names(Case):
    def test_host_is_source_host(self):
        self.machine("box.local", "S1")
        r, log = self.go("phase1", conf=self.conf(SOURCE_HOST="box", INTERNAL_SERIAL="S1"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual({ln.split()[0] for ln in log}, {"root@box.local"})

    def test_bs1_host_overrides(self):
        self.machine("a100.local", A100)
        self.machine("192.0.2.7", A100)
        _, log = self.go("phase1", BS1_HOST="192.0.2.7")
        self.assertEqual({ln.split()[0] for ln in log}, {"root@192.0.2.7"})

    def test_a_former_name_that_is_another_testbed(self):
        """The X13 was the Thinkpad too: a name is tried, the disk decides."""
        self.machine("thinkpad.local", X13)
        r, log = self.go("phase1")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"root@thinkpad.local has no disk {A100}, so it isn't a100", r.stderr)
        self.assertEqual([ln for ln in log if not ln.endswith("check")], [])

    def test_wait_host_after_a_backup_from_before_the_rename(self):
        self.machine("thinkpad.local", A100)
        r, log = self.go("wait-host")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(log[-1].startswith("root@thinkpad.local cat /proc/sys/kernel/hostname"), log)


class AnotherUp(Case):
    """Another testbed is up under a former name the two share, while this one
    is on its stick, or rebooting, or not adopted yet."""

    PAIRS = (("x13", X13, A100, "84:a9:38:9f:66:52"), ("a100", A100, X13, "1c:83:41:e8:f7:38"))

    def on_the_stick(self, serial, other, gone=False):
        """GONE: as reboot leaves it (the stick booted again by hand, say)."""
        for m in (self.t / "m").iterdir():
            shutil.rmtree(m)
        self.machine("thinkpad.local", other)
        self.machine("192.0.2.54", serial)
        (self.state(serial) / "rescue-ip").write_text("192.0.2.54\n")
        for f in ("rescue-gone", "stick-last"):
            (self.state(serial) / f).unlink(missing_ok=True)
            if gone:
                (self.state(serial) / f).touch()

    def test_on_its_stick(self):
        """The stick answers first, and no name is tried as root; with
        stick-last the names are, and the one that answers isn't it."""
        for gone in (False, True):
            for conf, serial, other, _ in self.PAIRS:
                shutil.rmtree(self.t / "backotter-work/backshot1-runs", ignore_errors=True)
                copy = self.saved_copy(serial)
                for args, last in ((["list"], "bs1-list"), (["plan", RUN], "--plan-only"), (["phase2", RUN], "restore.out"),
                                   (["put-run", RUN], "put"), (["save-run", RUN], "save"), (["release-drive"], "sh -s --"), (["reboot"], "reboot")):
                    with self.subTest(gone=gone, conf=conf, args=args):
                        self.on_the_stick(serial, other, gone)
                        (self.t / "restored-as").write_text("gone")
                        # save and put run for real: a run on the drive, or none.
                        shutil.rmtree(self.t / "drive", ignore_errors=True)
                        (self.t / "drive/backshot1/runs").mkdir(parents=True)
                        if args[0] != "put-run":
                            shutil.copytree(copy, self.t / "drive/backshot1/runs" / RUN)
                        r, log = self.go(*args, conf=conf)
                        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                        self.assertIn("backotter@192.0.2.54 ", log[-1])
                        self.assertIn(last, log[-1])
                        self.assertEqual({ln for ln in log if ln.startswith("root@")},
                                         {"root@thinkpad.local check"} if gone and args[0] != "reboot" else set())

    def test_a_whole_cycle(self):
        for conf, serial, other, mac in self.PAIRS:
            with self.subTest(conf=conf):
                self.saved_copy(serial)
                for m in (self.t / "m").iterdir():
                    shutil.rmtree(m)
                self.machine("thinkpad.local", other)
                self.machine(f"{conf}.local", serial)
                (self.t / "arp").write_text(f"? (192.0.2.54) at {mac} [ether] on eth0\n")
                (self.t / "restored-as").write_text(f"{conf}.local")
                r, log = self.go("cycle", RUN, "1", "--erase-serial", serial, conf=conf)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertIn(f"=== 1 of 1 rounds passed: {RUN}", r.stdout)
                self.assertEqual({ln for ln in log if "thinkpad" in ln}, {"root@thinkpad.local check"})

    def test_no_stick_of_its_own(self):
        """None found, gone, or another's: the machine that answered is named."""
        self.machine("thinkpad.local", A100)
        self.machine("192.0.2.9", A100)
        for ip in (None, "192.0.2.77", "192.0.2.9"):
            if ip:
                (self.state(X13) / "rescue-ip").write_text(ip + "\n")
            for args in (["list"], ["phase2", RUN], ["release-drive"], ["save-run", RUN]):
                with self.subTest(ip=ip, args=args):
                    r, log = self.go(*args, conf="x13")
                    self.assertEqual(r.returncode, 1)
                    self.assertIn(f"root@thinkpad.local has no disk {X13}, so it isn't x13 (x13.conf): nothing done", r.stderr)
                    self.assertEqual([ln for ln in log if not ln.endswith(" check")], [])

    def test_wait_host(self):
        """It waits on for this testbed, which comes up at the third look."""
        self.machine("thinkpad.local", A100)
        self.machine("booting", X13)
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\n[ "$(wc -l <"$T/sleeps")" -ne 3 ] || mv "$T/m/booting" "$T/m/x13.local"\n')
        r, log = self.go("wait-host", conf="x13")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(log[-1].startswith("root@x13.local cat /proc/sys/kernel/hostname"), log)
        self.assertEqual({ln for ln in log if "thinkpad" in ln}, {"root@thinkpad.local check"})

    def test_wait_host_gives_up(self):
        self.machine("thinkpad.local", A100)
        # A minute at every look at the clock.
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        for conf, env in (("x13", {}), ("x13", {"BS1_HOST": "thinkpad.local"}), (self.conf(SOURCE_HOST="x13", INTERNAL_SERIAL=X13,
                          FORMER_NAMES="thinkpad", LANE_OS="freebsd"), {})):
            with self.subTest(conf=conf, env=env):
                r, log = self.go("wait-host", conf=conf, **env)
                self.assertEqual((r.returncode, r.stdout), (1, ""))
                self.assertIn("didn't answer within 600 seconds", r.stderr)
                self.assertIn(f"last: root@thinkpad.local answers, but has no disk {X13}: it isn't x13", r.stderr)

    def test_cycle_starts_from_this_testbed(self):
        self.machine("thinkpad.local", A100)
        r, log = self.go("cycle", RUN, "1", "--erase-serial", X13, conf="x13")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"root@thinkpad.local has no disk {X13}, so it isn't x13", r.stderr)
        shutil.rmtree(self.t / "m/thinkpad.local")
        r, log = self.go("cycle", RUN, "1", "--erase-serial", X13, conf="x13")
        self.assertIn("the installed system (x13.local) doesn't answer: the cycle starts from it", r.stderr)

    def test_the_old_login(self):
        """A fresh install takes the old login alone; the other testbed, the
        pinned key."""
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/old-login").touch()
        for other in (False, True):
            if other:
                self.machine("thinkpad.local", X13)
            for args in (["stage", "TOOLS"], ["adopt"]):
                with self.subTest(args=args, other=other):
                    r, log = self.go(*args)
                    self.assertEqual(r.returncode, 0, r.stderr)
                    self.assertEqual({ln.split()[0] for ln in log if ln != "scp" and not ln.endswith(" check")}, {"root@a100.local"})
        # Only the other one up: named, as ever.
        shutil.rmtree(self.t / "m/a100.local")
        for args in (["stage", "TOOLS"], ["adopt"]):
            r, log = self.go(*args)
            self.assertEqual(r.returncode, 1)
            self.assertIn(f"root@thinkpad.local has no disk {A100}, so it isn't a100", r.stderr)
            self.assertIn("the old login doesn't reach a100.local: ssh: root@a100.local: no route", r.stderr)
        # This one up, and taking neither login: why, before the refusal.
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/no-login").touch()
        for args in (["stage", "TOOLS"], ["adopt"]):
            r, log = self.go(*args)
            self.assertEqual(r.returncode, 1)
            why = r.stderr.index("backshot1: the old login doesn't reach a100.local: root@a100.local: Permission denied")
            self.assertLess(why, r.stderr.index(f"root@thinkpad.local has no disk {A100}, so it isn't a100"))
            self.assertEqual({ln for ln in log if not ln.endswith(" check")}, set())

    def test_a_backup_from_another_testbed(self):
        """README.md, "A backup from another testbed": under that one's name,
        by address."""
        self.machine("a100.local", A100)
        self.machine("192.0.2.54", X13)
        for args in (["wait-host"], ["verify", RUN]):
            r, log = self.go(*args, conf="x13", BS1_HOST="192.0.2.54")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual({ln.split()[0] for ln in log}, {"root@192.0.2.54"})

    def test_its_network_is_not_asked(self):
        """find-rescue sweeps this testbed's network, not the other's."""
        self.machine("thinkpad.local", A100)
        _, log = self.go("find-rescue", conf="x13")
        self.assertEqual(set(log), {"root@thinkpad.local check"})
        self.machine("x13.local", X13)
        _, log = self.go("find-rescue", conf="x13")
        self.assertTrue(any(ln.startswith("root@x13.local for m in") for ln in log), log)


class Penalty(Case):
    """The stick's sshd refuses root, and then for a while everybody: it is
    asked again, and root is left out where the step is the stick's alone."""

    STICK = "192.0.2.54"

    def setUp(self):
        super().setUp()
        (self.t / "restored-as").write_text("gone")
        (self.t / "arp").write_text(f"? ({self.STICK}) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\n')

    def stick(self, drops, serial=A100):
        shutil.rmtree(self.t / "m")
        (self.t / "m").mkdir()
        (self.t / "sleeps").write_text("")
        self.machine(self.STICK, serial)
        (self.t / "m" / self.STICK / "drops").write_text(str(drops))
        (self.state(A100) / "rescue-ip").write_text(self.STICK + "\n")
        for f in ("rescue-gone", "stick-last"):     # found, as find-rescue does
            (self.state(A100) / f).unlink(missing_ok=True)

    def sleeps(self):
        return len((self.t / "sleeps").read_text().splitlines())

    def test_waited_out(self):
        self.saved_copy()
        for args, last in ((["reboot"], "systemctl reboot"), (["plan", RUN], "--plan-only"), (["list"], "bs1-list")):
            for drops in (1, 3):
                with self.subTest(args=args, drops=drops):
                    self.stick(drops)
                    r, log = self.go(*args)
                    self.assertEqual(r.returncode, 0, r.stderr)
                    self.assertIn(last, log[-1])
                    self.assertEqual(log[:drops + 1], [f"backotter@{self.STICK} dropped"] * drops + [f"backotter@{self.STICK} check"])
                    self.assertEqual(self.sleeps(), drops)
                    self.assertIn("refuses this controller for a while: again in 20 s (1 of 3)", r.stderr)
        self.stick(2)
        self.assertEqual(self.go("phase2", RUN)[0].returncode, 0)

    def test_not_for_ever(self):
        # phase2: the last one is machine_check's, which waits no more.
        for args, asked in ((["reboot"], 4), (["phase2", RUN], 5)):
            with self.subTest(args=args):
                self.stick(99)
                r, log = self.go(*args)
                self.assertEqual((r.returncode, log), (1, [f"backotter@{self.STICK} dropped"] * asked))
                self.assertEqual(self.sleeps(), 3)
                self.assertIn(f"can't check that backotter@{self.STICK} is a100, the machine with disk {A100} (exit 255): nothing done", r.stderr)

    def test_another_machine_is_refused_at_once(self):
        for drops in (0, 1):
            with self.subTest(drops=drops):
                self.stick(drops, X13)
                r, log = self.go("reboot")
                self.assertEqual((r.returncode, log[drops:]), (1, [f"backotter@{self.STICK} check"]))
                self.assertEqual(self.sleeps(), drops)
                self.assertIn(f"backotter@{self.STICK} has no disk {A100}, so it isn't a100", r.stderr)

    def test_the_installed_system_is_asked_once(self):
        """No answer from it is an answer: nothing there."""
        self.stick(0)
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/drops").write_text("99")
        self.assertEqual(self.go("list")[0].returncode, 0)
        self.assertEqual(self.go("phase1")[0].returncode, 1)
        self.assertEqual(self.sleeps(), 0)

    def test_no_root_at_the_stick(self):
        """Which has the names too: find-rescue once the network is saved, and
        reboot."""
        self.stick(0)
        for name in ("a100.local", "thinkpad.local"):
            self.machine(name)
            (self.t / "m" / name / "no-login").touch()
            (self.t / "m" / name / "drops").write_text("99")
        _, log = self.go("find-rescue")
        self.assertIn("root@a100.local dropped", log)
        (self.state(A100) / "net").write_text("192.0.2.7/24\n")
        for args in (["find-rescue"], ["reboot"]):
            with self.subTest(args=args):
                r, log = self.go(*args, BS1_PREFIX="")
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual([ln for ln in log if "root@" in ln], [])


class State(Case):
    ARP = ("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n"
           "? (192.0.2.60) at 84:a9:38:9f:66:52 [ether] on eth0\n"
           "? (192.0.2.70) at 00:e0:4c:68:23:c3 [ether] on eth0\n"
           "? (192.0.2.80) at e0:51:d8:20:b1:d5 [ether] on eth0\n")

    def test_two_testbeds_stay_apart(self):
        (self.t / "arp").write_text(self.ARP)
        self.machine("192.0.2.54", A100)
        self.machine("192.0.2.60", "S2")
        other = self.conf("other.conf", SOURCE_HOST="other", INTERNAL_SERIAL="S2", BACKUP_LABEL="b", ONBOARD_MACS="84:a9:38:9f:66:52")
        for c, ip in ((None, "192.0.2.54"), (other, "192.0.2.60")):
            r, _ = self.go("find-rescue", conf=c)
            self.assertIn(f"RESCUE={ip}", r.stdout, r.stderr)
        self.assertEqual((self.state(A100) / "rescue-ip").read_text(), "192.0.2.54\n")
        self.assertEqual((self.state("S2") / "rescue-ip").read_text(), "192.0.2.60\n")
        (self.t / "restored-as").write_text("gone")
        for c, ip in ((None, "192.0.2.54"), (other, "192.0.2.60")):
            _, log = self.go("reboot", conf=c)
            # (The fake bs1-rescue-entry's own line, "entry ...", ran there.)
            self.assertEqual({ln.split()[0] for ln in log if not ln.startswith("entry ")}, {f"backotter@{ip}"})
            shutil.rmtree(self.t / "m/gone")

    def test_a_failed_find_rescue_keeps_the_address(self):
        """Another driver may be in phase2 with it."""
        f = self.state(A100) / "rescue-ip"
        f.write_text("192.0.2.54\n")
        self.machine("192.0.2.54", A100)
        self.assertEqual(self.go("find-rescue")[0].returncode, 1)
        self.assertEqual(f.read_text(), "192.0.2.54\n")
        (self.t / "restored-as").write_text("gone")
        self.assertEqual(self.go("reboot")[0].returncode, 0)
        self.assertTrue((self.state(A100) / "rescue-gone").exists())
        # And one that finds another address replaces it, whole (and the
        # stick is there again: no rescue-gone, no stick-last).
        (self.t / "m/gone").rename(self.t / "m/192.0.2.70")
        (self.t / "arp").write_text(self.ARP)
        before = f.stat().st_ino
        self.assertIn("RESCUE=192.0.2.70", self.go("find-rescue")[0].stdout)
        self.assertEqual(f.read_text(), "192.0.2.70\n")
        self.assertNotEqual(f.stat().st_ino, before)
        self.assertEqual(sorted(p.name for p in f.parent.iterdir()), ["rescue-ip"])

    def test_bs1_state_exactly(self):
        (self.t / "arp").write_text(self.ARP)
        self.machine("192.0.2.54", A100)
        self.go("find-rescue", BS1_STATE=str(self.t / "mine"))
        self.assertEqual((self.t / "mine/rescue-ip").read_text(), "192.0.2.54\n")
        self.assertEqual(list((self.t / "tmp").iterdir()), [])

    def test_macs(self):
        """The shared USB adapters and the testbed's own port; a conf from
        before ONBOARD_MACS has the ports of both machines there were."""
        (self.t / "arp").write_text(self.ARP)
        usb = "192.0.2.70"
        for c, own in ((None, ["192.0.2.54"]), ("x13", ["192.0.2.60"]), ("g3", ["192.0.2.80"]),
                       (self.conf(SOURCE_HOST="thinkpad"), ["192.0.2.60", "192.0.2.54"])):
            with self.subTest(conf=c):
                r, _ = self.go("find-rescue", conf=c)
                tried = re.findall(r"(\S+) \(not an unlocked", r.stderr.replace(":", " "))
                self.assertEqual(tried, [usb, *own], r.stderr)
        # USB_MACS_NONE=yes (bs1-d7's g3-d7.conf): the conf's own port alone.
        g3 = (BS1 / "g3.conf").read_text()
        (self.t / "g3-d7.conf").write_text(g3 + "USB_MACS_NONE=yes\n")
        r, _ = self.go("find-rescue", conf=str(self.t / "g3-d7.conf"))
        tried = re.findall(r"(\S+) \(not an unlocked", r.stderr.replace(":", " "))
        self.assertEqual(tried, ["192.0.2.80"], r.stderr)

    USB = "00:e0:4c:68:23:c3 c8:a3:62:50:99:10"

    def test_macs_word(self):
        """backshot1 macs: the sweeps' list, as each conf makes it; only
        USB_MACS_NONE=yes drops the shared adapters, and only from the conf."""
        g3 = (BS1 / "g3.conf").read_text()
        (self.t / "g3-d7.conf").write_text(g3 + "USB_MACS_NONE=yes\n")
        for c, want in ((None, f"{self.USB} 1c:83:41:e8:f7:38"), ("x13", f"{self.USB} 84:a9:38:9f:66:52"),
                        ("g3", f"{self.USB} e0:51:d8:20:b1:d5"), ("a100-bsd", f"{self.USB} 1c:83:41:e8:f7:38"),
                        ("x13-bsd", f"{self.USB} 84:a9:38:9f:66:52"),
                        (self.conf(SOURCE_HOST="thinkpad"), f"{self.USB} 84:a9:38:9f:66:52 1c:83:41:e8:f7:38"),
                        (str(self.t / "g3-d7.conf"), "e0:51:d8:20:b1:d5")):
            for env in ({}, {"USB_MACS_NONE": "yes"}):
                with self.subTest(conf=c, env=env):
                    r, log = self.go("macs", conf=c, **env)
                    self.assertEqual((r.returncode, r.stdout, log), (0, f"MACS={want}\n", []), r.stderr)

    def test_usb_macs_none_checked(self):
        for kv, why in (({"USB_MACS_NONE": "no"}, "USB_MACS_NONE is yes or unset"),
                        ({"USB_MACS_NONE": "yes"}, "no ONBOARD_MACS")):
            with self.subTest(kv=kv):
                r, log = self.go("macs", conf=self.conf(**kv))
                self.assertEqual((r.returncode, r.stdout, log), (1, "", []))
                self.assertIn(why, r.stderr)


class WrongMachine(Case):
    """Two testbeds, one host key: the disk's serial alone tells them apart."""

    def refused(self, args, conf, serial, **env):
        r, log = self.go(*args, conf=conf, **env)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(f"has no disk {serial}", r.stderr)
        self.assertIn("nothing done", r.stderr)
        return log

    def test_nothing_before_the_refusal(self):
        self.machine("a100.local", X13, "USBSTICK")
        self.machine("192.0.2.9", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        self.saved_copy()
        for args in (*WRITES, ["cycle", RUN, "1", "--erase-serial", A100]):
            with self.subTest(args=args):
                log = self.refused(args, None, A100)
                if args[0] in ("cycle", "reboot-other"):
                    # These look first (does it answer, is it SteamOS).
                    log = [ln for ln in log if "test ! -e" not in ln and "ID=steamos" not in ln]
                self.assertEqual([ln for ln in log if not ln.endswith(" check")], [])

    def test_the_drives_readers_too(self):
        """list, plan, preflight and unlock mount the drive: not on another
        machine, the installed system or the stick."""
        self.machine("a100.local", X13)
        for args in (["list"], ["plan", RUN], ["preflight"], ["unlock"]):
            with self.subTest(args=args):
                self.assertEqual(set(self.refused(args, None, A100)), {"root@a100.local check"})
        shutil.rmtree(self.t / "m/a100.local")
        self.machine("192.0.2.9", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        for args in (["list"], ["plan", RUN]):
            with self.subTest(args=args, where="stick"):
                self.assertEqual(set(self.refused(args, None, A100)), {"backotter@192.0.2.9 check"})

    def test_checked_before_the_first_change(self):
        """On the right machine: the check, then the step's first command."""
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        self.machine("a100.local", A100)
        for args in (["adopt"], ["phase1"], ["phase1", "--detach"], ["verify", RUN], ["check-boot", RUN], ["to-stick", "--no-drive"],
                     ["to-stick"], ["save-run", RUN]):
            with self.subTest(args=args):
                _, log = self.go(*args)
                (self.t / "m/a100.local").exists() or (self.t / "m/192.0.2.54").rename(self.t / "m/a100.local")
                # host_seen's look for a stick's marker changes nothing.
                log = [ln for ln in log if not ln.endswith(" test ! -e /cdrom/.disk/backotter.json")]
                # find_host's first, machine_check's second, at least.
                first = [ln.endswith(" check") for ln in log].index(False)
                self.assertGreaterEqual(first, 2, log)
                if args[0] in ("verify", "check-boot"):
                    self.assertIn("bs1-list", log[first])

    def test_a_stale_rescue_ip(self):
        """Another testbed's stick now has the address find-rescue saved."""
        self.machine("192.0.2.9", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        for args in (["phase2", RUN], ["reboot"], ["release-drive"]):
            with self.subTest(args=args):
                self.assertEqual(set(self.refused(args, None, A100)), {"backotter@192.0.2.9 check"})

    def test_a_serial_that_only_contains_it(self):
        self.machine("a100.local", A100 + "X")
        self.refused(["phase1"], None, A100)

    def test_serials_padded(self):
        self.machine("a100.local", A100 + "   ")
        self.assertEqual(self.go("phase1")[0].returncode, 0)

    def test_no_answer_is_no_yes(self):
        r, log = self.go("phase1")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("can't check that root@a100.local is a100", r.stderr)

    def test_the_freebsd_lane(self):
        lane = self.conf(LANE_OS="freebsd", LANE_SERIAL="L", STICK_SERIAL="T")
        self.machine("a100.local", X13)
        self.machine("192.0.2.9", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        for args in (["phase1"], ["to-stick"], ["tools"], ["stage", "--rescue", "TOOLS"], ["format-lane", "L", "--yes"], ["reboot"]):
            with self.subTest(args=args):
                log = self.refused(args, lane, A100)
                self.assertTrue(all(ln.endswith(" check") for ln in log), log)
        (self.t / "m/a100.local/serials").write_text(A100 + "\n")
        r, log = self.go("phase1", conf=lane)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(self.backup(log))


class Stage(Case):
    def test_binaries_that_dont_run_there(self):
        """Another machine's bko-holt (Bigfoot's is arm64), or rustic-bko."""
        self.machine("a100.local", A100)
        (self.t / "stage-for-real").touch()
        at = self.t / "drive/backshot1"
        for d in ("bin", "keys"):
            (at / d).mkdir(parents=True)
        (at / "keys/ssh_host_ed25519_key").write_text("x")
        (at / "bs1-backup").write_text("x")
        for bad in ("bko-holt", "rustic-bko", None):
            with self.subTest(bad=bad):
                for b in ("bko-holt", "rustic-bko"):
                    # A foreign ELF file: "cannot execute", "Exec format error".
                    if b == bad:
                        (at / "bin" / b).write_bytes(b"\x7fELF\x02\x01\x01" + bytes(57))
                    else:
                        (at / "bin" / b).write_text(f"#!/bin/sh\necho {b} 1.0\n")
                r, _ = self.go("stage", "TOOLS")
                self.assertEqual(r.returncode, 1 if bad else 0, r.stdout + r.stderr)
                if bad:
                    self.assertIn(f"backshot1: {bad} doesn't run on this machine", r.stderr)
                    self.assertIn("staging failed", r.stderr)
                else:
                    self.assertIn("bko-holt 1.0\nrustic-bko 1.0\n", r.stdout)


class Switch(Case):
    """g3's firmware starts its stick whatever BootNext says: the stick's own
    switch (bs1-stick-switch) goes to "internal" before `reboot`, or nothing
    restarts; a100 and x13 never hear of it."""

    def setUp(self):
        super().setUp()
        (self.here / "bs1-stick-switch").unlink()
        exe(self.here / "bs1-stick-switch", """#!/bin/bash
d=$(dirname "$0")
echo "switched $* with $(cd "$d" && echo *) $(grep -c '^STICK_SWITCH=yes' "$d/bs1.conf")" >>"$T/log"
[ ! -e "$T/switch-fails" ] || { echo "STOPPED: no stick here"; exit 1; }
""")
        (self.t / "restored-as").write_text("g3.local")
        (self.t / "arp").write_text("? (192.0.2.54) at e0:51:d8:20:b1:d5 [ether] on eth0\n")

    SWITCHED = "switched internal with bs1-common bs1-efi bs1-stick-switch bs1.conf 1"

    def on_stick(self, serial=G3):
        self.machine("192.0.2.54", serial)
        (self.state(serial) / "rescue-ip").write_text("192.0.2.54\n")

    def test_reboot(self):
        self.on_stick()
        r, log = self.reboot("g3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log[-3:], ["backotter@192.0.2.54 switch", self.SWITCHED, "backotter@192.0.2.54 sudo -n systemctl reboot"])
        self.assertEqual(list((self.t / "tmp").glob("bs1-switch.*")), [])

    def test_reboot_not_when_the_switch_fails(self):
        self.on_stick()
        (self.t / "switch-fails").touch()
        r, log = self.go("reboot", conf="g3")
        self.assertEqual(r.returncode, 1)
        self.assertIn("so g3 would start the stick again: not restarted", r.stderr)
        self.assertEqual(log[-1], self.SWITCHED)
        self.assertTrue((self.t / "m/192.0.2.54").exists())

    def test_the_others(self):
        """No switch in any step, whatever the environment says."""
        for conf, serial, mac in (("a100", A100, "1c:83:41:e8:f7:38"), ("x13", X13, "84:a9:38:9f:66:52")):
            with self.subTest(conf=conf):
                (self.t / "arp").write_text(f"? (192.0.2.54) at {mac} [ether] on eth0\n")
                (self.t / "restored-as").write_text(f"{conf}.local")
                self.machine(f"{conf}.local", serial)
                seen = []
                for args in (["stage", "TOOLS"], ["to-stick"], ["reboot"]):
                    r, log = self.go(*args, conf=conf, STICK_SWITCH="yes")
                    self.assertEqual(r.returncode, 0, r.stderr)
                    seen += log
                self.assertFalse([ln for ln in seen if "switch" in ln.lower()], seen)
                shutil.rmtree(self.t / "m" / f"{conf}.local")

    def test_a_whole_cycle(self):
        """Through the same steps: the switch once a round, after the restore."""
        self.saved_copy(G3)
        self.machine("g3.local", G3)
        r, log = self.go("cycle", RUN, "2", "--erase-serial", G3, conf="g3")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        what = [w for ln in log for w in ("bs1-to-stick", "restore.out", "switched internal", "systemctl reboot") if w in ln]
        self.assertEqual(what, ["bs1-to-stick", "restore.out", "switched internal", "systemctl reboot"] * 2)

    def timed_out(self):
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        (self.t / "arp").unlink()

    def test_to_stick_times_out_with_the_system_up(self):
        """The switch goes back, or the system's next restart is the stick."""
        self.timed_out()
        self.machine("g3.local", G3)
        (self.t / "stays").touch()
        r, log = self.go("to-stick", conf="g3")
        self.assertEqual(r.returncode, 1)
        self.assertIn("the stick didn't answer within 420 seconds", r.stderr)
        self.assertIn('the stick\'s switch is back at "internal"', r.stderr)
        self.assertEqual(log[-2:], ["root@g3.local switch", self.SWITCHED])
        (self.t / "switch-fails").touch()
        r, log = self.go("to-stick", conf="g3")
        self.assertEqual(r.returncode, 1)
        self.assertIn('may still be at "stick"', r.stderr)

    def test_to_stick_times_out_with_nobody_up(self):
        self.timed_out()
        self.machine("g3.local", G3)
        r, log = self.go("to-stick", conf="g3")
        self.assertEqual(r.returncode, 1)
        self.assertIn('The stick\'s switch is at "stick"', r.stderr)
        self.assertFalse([ln for ln in log if "switched" in ln], log)

    def test_an_older_stage(self):
        """The drive's bs1-to-stick would restart without the switch."""
        self.machine("g3.local", G3)
        (self.t / "old-stage").touch()
        r, log = self.go("to-stick", conf="g3")
        self.assertEqual(r.returncode, 1)
        self.assertIn("backshot1 stage, then this again: nothing done", r.stderr)
        self.assertFalse([ln for ln in log if "bs1-to-stick" in ln], log)

    def test_the_conf(self):
        self.machine("a100.local", A100)
        for kv, why in (({"STICK_SWITCH": "no"}, 'STICK_SWITCH is yes or unset, not "no"'),
                        ({"STICK_SWITCH": "yes", "LANE_OS": "freebsd"}, "which is the Linux lane's")):
            with self.subTest(**kv):
                r, log = self.go("reboot", conf=self.conf(**kv))
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn(why, r.stderr)
        self.assertEqual(self.go("release-drive", conf=self.conf(STICK_SWITCH=""))[0].returncode, 0)


class RescueEntry(Case):
    """`reboot` deletes to-stick's "BKO rescue" entry on a testbed without
    the switch, from the stick (bs1-rescue-entry, or on the FreeBSD stick
    bs1-lane rescue-entry), and restarts whether that worked or not; on g3
    the switch does it (Switch)."""

    ENTRY = "entry  with bs1-common bs1-efi bs1-rescue-entry bs1.conf 1"
    LINUX = (("a100", A100, "1c:83:41:e8:f7:38"), ("x13", X13, "84:a9:38:9f:66:52"))

    def on_stick(self, serial, ip="192.0.2.54"):
        for m in (self.t / "m").iterdir():
            shutil.rmtree(m)
        self.machine(ip, serial)
        (self.state(serial) / "rescue-ip").write_text(ip + "\n")
        (self.t / "restored-as").write_text("gone")

    def test_reboot(self):
        for conf, serial, _ in self.LINUX:
            with self.subTest(conf=conf):
                self.on_stick(serial)
                r, log = self.reboot(conf)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assertNotIn("warning", r.stderr)
                self.assertEqual(log[-3:], ["backotter@192.0.2.54 entry", self.ENTRY, "backotter@192.0.2.54 sudo -n systemctl reboot"])
                self.assertEqual(list((self.t / "tmp").glob("bs1-entry.*")), [])

    def test_a_failure_is_a_warning(self):
        (self.t / "entry-fails").touch()
        for conf, serial, _ in self.LINUX:
            with self.subTest(conf=conf):
                self.on_stick(serial)
                r, log = self.reboot(conf)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn("STOPPED: no stick here", r.stdout)
                self.assertIn(f"warning: to-stick's \"BKO rescue\" boot entry may still be in {conf}'s firmware (above): restarting anyway", r.stderr)
                self.assertEqual(log[-2:], [self.ENTRY, "backotter@192.0.2.54 sudo -n systemctl reboot"])
                self.assertTrue((self.state(serial) / "rescue-gone").exists())

    def test_not_on_g3(self):
        """Its switch does it (bs1-stick-switch internal), as before."""
        self.on_stick(G3)
        (self.here / "bs1-stick-switch").unlink()     # the link, not the script
        exe(self.here / "bs1-stick-switch", '#!/bin/bash\necho "switched $*" >>"$T/log"\n')
        r, log = self.reboot("g3")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log[-2:], ["switched internal", "backotter@192.0.2.54 sudo -n systemctl reboot"])
        self.assertFalse([ln for ln in log if "entry" in ln], log)

    def test_the_freebsd_lane(self):
        """By bs1-lane, the conf ahead of it, as lane sends it; then the restart."""
        lane = self.conf(LANE_OS="freebsd", LANE_SERIAL="L", STICK_SERIAL="T")
        for fails in (False, True):
            with self.subTest(fails=fails):
                self.on_stick(A100, "192.0.2.9")
                if fails:
                    (self.t / "entry-fails").touch()
                r, log = self.go("reboot", conf=lane)
                self.assertEqual(r.returncode, 0, r.stderr)
                # main's FreeBSD stick restart (STICK_RESTART, 7b88e8ac)
                self.assertEqual(log[-2:], ["backotter@192.0.2.9 mdo sh -s -- rescue-entry",
                                            "backotter@192.0.2.9 mdo sh -c 'sync; (sleep 2; shutdown -r now) </dev/null >/dev/null 2>&1 &'"])
                self.assertEqual((self.t / "entry-stdin").read_text(), Path(lane).read_text() + (BS1 / "bs1-lane").read_text())
                self.assertEqual("warning: to-stick's" in r.stderr, fails, r.stderr)
                self.assertFalse([ln for ln in log if "bs1-rescue-entry" in ln], log)

    def test_a_whole_cycle(self):
        """Once a round, after the restore, before the restart."""
        self.saved_copy(A100)
        self.machine("a100.local", A100)
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        r, log = self.go("cycle", RUN, "2", "--erase-serial", A100, conf="a100")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        what = [w for ln in log for w in ("bs1-to-stick", "restore.out", "entry  with", "systemctl reboot") if w in ln]
        self.assertEqual(what, ["bs1-to-stick", "restore.out", "entry  with", "systemctl reboot"] * 2)


class NotReady(Case):
    def spare(self):
        return self.conf("spare.conf", SOURCE_HOST="spare", INTERNAL_SERIAL="SPARE1", ONBOARD_MACS="e0:51:d8:20:b1:d5", TESTBED_READY="no")

    def refused(self, why, conf):
        for args in (*WRITES, ["cycle", RUN, "1", "--erase-serial", A100], ["list"], ["plan", RUN], ["preflight"], ["unlock"]):
            with self.subTest(conf=conf, args=args):
                r, log = self.go(*args, conf=conf)
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn(why, r.stderr)
                self.assertIn("nothing done", r.stderr)
                self.assertFalse(self.locks.exists())

    def test_no(self):
        """A made-up testbed, so that it holds whichever real one is out of use."""
        self.machine("spare.local", "SPARE1")
        self.refused("testbed spare isn't ready (TESTBED_READY=no;", self.spare())

    def test_no_label(self):
        self.machine("a100.local", A100)
        self.refused("isn't ready (no BACKUP_LABEL;", self.conf(BACKUP_LABEL=""))

    def test_ready_is_yes_or_unsaid(self):
        self.machine("a100.local", A100)
        for v in ("", "maybe", "NO"):
            self.assertEqual(self.go("phase1", conf=self.conf(TESTBED_READY=v))[0].returncode, 1, v)
        self.assertEqual(self.go("phase1", conf=self.conf(TESTBED_READY="yes"))[0].returncode, 0)
        self.assertEqual(self.go("phase1", conf=self.conf())[0].returncode, 0)

    def test_looking_is_allowed(self):
        (self.t / "arp").write_text("? (192.0.2.80) at e0:51:d8:20:b1:d5 [ether] on eth0\n")
        self.machine("192.0.2.80", "SPARE1")
        r, _ = self.go("find-rescue", conf=self.spare())
        self.assertIn("RESCUE=192.0.2.80", r.stdout, r.stderr)


class Repo(Case):
    """BACKUP_REPO: refused until the scripts beside the driver have
    bs1-rustic (os/nobara's network repositories)."""

    def test_without_it(self):
        """Each Linux testbed, then: no step, the machine not even asked."""
        (self.here / "bs1-rustic").unlink()
        for c, s in (("a100", A100), ("x13", X13)):
            self.machine(f"{c}.local", s)
            for step in ("phase1", "release-drive", "list"):
                with self.subTest(conf=c, step=step):
                    r, log = self.go(step, conf=c)
                    self.assertEqual((r.returncode, log), (1, []))
                    self.assertIn("sets BACKUP_REPO, and the scripts here have no network repositories", r.stderr)

    def test_with_it(self):
        self.machine("a100.local", A100)
        r, log = self.go("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue(self.backup(log))


class Drive(Case):
    """BACKUP_FSTYPE: what the drive is mounted as."""

    def mounted(self, conf):
        r, log = self.go("phase1", conf=conf)
        self.assertEqual(r.returncode, 0, r.stderr)
        return re.search(r"modprobe -q (\S+) .*mount -t (\S+) LABEL=(\S+)", self.backup(log)).groups()

    def test_the_confs(self):
        self.machine("a100.local", A100)
        self.assertEqual(self.mounted("a100"), ("ext4", "ext4", "bs1-a100"))
        self.machine("x13.local", X13)
        self.assertEqual(self.mounted("x13"), ("ext4", "ext4", "bs1-x13"))

    def test_xfs_unless_said(self):
        self.machine("a100.local", A100)
        for kv in ({}, {"BACKUP_FSTYPE": ""}, {"BACKUP_FSTYPE": "xfs"}):
            self.assertEqual(self.mounted(self.conf(**kv)), ("xfs", "xfs", "mybig512"))
        # The conf's, not the environment's.
        _, log = self.go("phase1", conf=self.conf(), BACKUP_FSTYPE="ext4")
        self.assertIn("mount -t xfs ", self.backup(log))

    def test_nothing_else(self):
        self.machine("a100.local", A100)
        for v in ("vfat", "ext4 -o x", "ext4;reboot", "XFS"):
            r, log = self.go("phase1", conf=self.conf(BACKUP_FSTYPE=v))
            self.assertEqual((r.returncode, log), (1, []), v)
            self.assertIn("BACKUP_FSTYPE is xfs or ext4", r.stderr)

    def test_mybig512s_conf_from_the_readme(self):
        """Its sed on a100.conf gives a conf for mybig512's runs, with no
        network repository, so it works without bs1-rustic."""
        m = re.search(r"^    sed -e .*?a100\.conf >\S+$", (BS1 / "README.md").read_text(), re.M | re.S)
        cmd = m.group(0).replace("~/backotter-work/", f"{self.t}/")
        subprocess.run(["sh", "-euc", cmd], cwd=BS1, check=True, timeout=10)
        (self.here / "bs1-rustic").unlink()
        self.machine("thinkpad.local", A100)
        self.assertEqual(self.mounted(str(self.t / "a100-mybig512.conf")), ("xfs", "xfs", "mybig512"))

    def test_alpine_loads_its_module(self):
        """bs1-adopt: now, and at every boot by /etc/modules, once."""
        m = re.search(r"^    if \[\[ \$distro == alpine \]\]; then\n        local fs=.*?^    fi$", (BS1 / "bs1-adopt").read_text(), re.M | re.S)
        exe(self.t / "bin/modprobe", '#!/bin/sh\necho "$*" >>"$T/mods"\n')
        mods = self.t / "modules"
        for line, want in (("BACKUP_FSTYPE=ext4", "ext4"), ("", "xfs"), ("BACKUP_FSTYPE=xfs", "xfs")):
            mods.write_text("af_packet\n")
            (self.t / "mods").unlink(missing_ok=True)
            fn = "f() {\n" + m.group(0).replace("/etc/modules", str(mods)) + "\n}\n"
            subprocess.run([BASH, "-euc", f"distro=alpine\n{line}\n{fn}f; f"], check=True, timeout=10, env=self.env())
            self.assertEqual((mods.read_text(), (self.t / "mods").read_text()), (f"af_packet\n{want}\n", f"{want}\n{want}\n"))


class Saved(Case):
    """runs/RUN copied to the controller once phase 1 passed (save_run), and
    back onto a drive (put_run).  The drive is a directory; the commands sent
    to it run for real, with this machine's find, du and tar."""

    PW = "s3cret-Pw"

    def setUp(self):
        super().setUp()
        self.machine("a100.local", A100)
        self.saved = self.t / f"backotter-work/backshot1-runs/{A100}"
        self.copy = self.saved / RUN
        self.run_ = self.t / "drive/backshot1/runs" / RUN
        for d in ("baseline/sub", "restores/1", "rawpart-stage", "repo"):
            (self.run_ / d).mkdir(parents=True)
        header = "h" * 2**21
        files = {**self.layout({"file": "hdr 1.img", "sha256": hashlib.sha256(header.encode()).hexdigest()}),
                 "repo-password": self.PW, "repo-url": f"rest:http://bs1@192.0.2.1:8432/bs1/{RUN}\n", "run.log": "log\n",
                 "hdr 1.img": header, "baseline/manifest.tsv": "m" * 2**20, "baseline/hostname.txt": "a100\n",
                 "baseline/unlock.txt": "none\n",
                 "baseline/sub/x": "x\n"}
        for f, t in files.items():
            (self.run_ / f).write_text(t)
        self.want = files
        for f in ("restores/1/log", "rawpart-stage/sda1.img", "repo/config"):
            (self.run_ / f).write_text("not this\n")

    @staticmethod
    def layout(*headers):
        """layout.json with these LUKS headers, and PHASE1_OK for it."""
        t = json.dumps({"storage": {"luks_headers": list(headers)}}) + "\n"
        return {"layout.json": t, "PHASE1_OK": hashlib.sha256(t.encode()).hexdigest() + "\n"}

    def files(self, d):
        return {str(p.relative_to(d)): p.read_text() for p in d.rglob("*") if p.is_file()}

    def private(self, d):
        for p in (d, *d.rglob("*")):
            self.assertEqual(stat.S_IMODE(p.stat().st_mode), 0o700 if p.is_dir() else 0o600, p)

    def phase1(self, *args, rc=0, **env):
        r, _ = self.go("phase1", *args, **env)
        self.assertEqual(r.returncode, rc, r.stdout + r.stderr)
        self.assertNotIn(self.PW, r.stdout + r.stderr)
        self.assertFalse(self.saved.exists() and list(self.saved.glob(".partial*")))
        return r

    def test_after_phase1(self):
        for args in ([], ["--detach"]):
            with self.subTest(args=args):
                r = self.phase1(*args)
                self.assertEqual(r.stdout.splitlines(), [f"RUN={RUN}"])
                self.assertIn(f"saved in {self.copy}", r.stderr)
                self.assertNotIn("WARNING", r.stderr)
                self.assertEqual(self.files(self.copy), self.want)
                self.private(self.saved)
                shutil.rmtree(self.saved)

    def test_inside_cycle(self):
        """The whole of it, the driver's calls of itself knowing --on."""
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        r, _ = self.go("--on", "a100", "cycle", "--phase1", "1", "--erase-serial", A100, conf=NONE)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"=== 1 of 1 rounds passed: {RUN}", r.stdout)
        self.assertEqual(self.files(self.copy), self.want)

    def test_elsewhere(self):
        self.phase1(BS1_RUNS_DIR=str(self.t / "mine"))
        self.assertEqual(self.files(self.t / "mine" / A100 / RUN), self.want)
        self.assertFalse(self.saved.exists())

    def test_a_failed_phase1_saves_nothing(self):
        (self.t / "backup-fails").touch()
        r = self.phase1(rc=3)
        self.assertEqual(r.stdout, "STOPPED\n")
        self.assertFalse(self.saved.exists())

    def test_a_failed_copy_only_warns(self):
        def broken():
            (self.t / "broken").touch()

        def no_password():
            (self.t / "broken").unlink()
            (self.run_ / "repo-password").write_text("")

        def wrong_layout():
            (self.run_ / "repo-password").write_text(self.PW)
            (self.run_ / "layout.json").write_text("{}\n")

        for how, why in ((broken, "can't copy"), (no_password, "it has no repo-password"), (wrong_layout, "not the one PHASE1_OK names")):
            with self.subTest(why=why):
                how()
                r = self.phase1()
                self.assertIn(f"RUN={RUN}", r.stdout)
                self.assertIn(why, r.stderr)
                self.assertIn("WARNING", r.stderr)
                self.assertIn(f"backshot1 save-run {RUN}", r.stderr)
                self.assertFalse(self.copy.exists())

    def test_a_repository_on_the_drive(self):
        (self.run_ / "repo-url").unlink()
        r = self.phase1()
        self.assertIn("no copy made", r.stderr)
        self.assertNotIn("WARNING", r.stderr)
        self.assertFalse(self.copy.exists())

    def test_over_the_limit(self):
        """Without baseline's big files; a header beside the layout stays."""
        r = self.phase1(BS1_SAVE_LIMIT="1")
        self.assertIn("over BS1_SAVE_LIMIT (1)", r.stderr)
        want = {k: v for k, v in self.want.items() if k != "baseline/manifest.tsv"}
        want["backshot1-left-out"] = "baseline files of 1 MiB or more\n"
        self.assertEqual(self.files(self.copy), want)
        self.private(self.saved)
        # Good for a new drive, the mark with it; and saved from there again.
        shutil.rmtree(self.run_)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.run_), want)
        r, _ = self.go("save-run", RUN)
        self.assertIn("saved already, the same", r.stderr)

    def test_a_part_that_is_missing(self):
        """find's own failure, as of a damaged directory, and what a restore
        or verify would miss: no copy, and the warning."""
        good = {"file": "hdr 1.img", "sha256": hashlib.sha256(b"h" * 2**21).hexdigest()}

        def put(files):
            for f, t in files.items():
                (self.run_ / f).write_text(t)

        def without(f):
            return lambda: (self.run_ / f).unlink()

        for how, why in ((lambda: (self.run_ / "baseline").chmod(0), "can't copy"),
                         (without("baseline/manifest.tsv"), "it has no baseline/manifest.tsv"),
                         (without("hdr 1.img"), "it has no hdr 1.img"),
                         (lambda: put({"hdr 1.img": "torn"}), "its LUKS header hdr 1.img is not the one layout.json names"),
                         (lambda: put(self.layout(good, {"file": "b.img", "sha256": "0"})), "it has no b.img")):
            with self.subTest(why=why):
                how()
                r = self.phase1()
                (self.run_ / "baseline").chmod(0o755)
                put(self.want)
                self.assertIn(why, r.stderr)
                self.assertIn("WARNING", r.stderr)
                self.assertNotIn("saved in", r.stderr)
                self.assertFalse(self.copy.exists())
        self.phase1()
        (self.copy / "hdr 1.img").unlink()
        shutil.rmtree(self.run_)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn("it has no hdr 1.img", r.stderr)

    def test_the_driver_ends_before_phase1_does(self):
        """It says the record isn't saved, and how to save it."""
        for sw, args, rc, why in (("polls-fail", ["--detach"], 1, "stopped answering (30 tries"),
                                  ("tails-fail", ["--detach"], 1, "(phase 1 exited 0)"),
                                  ("backup-cut", [], 255, "the connection to a100.local ended during phase 1")):
            with self.subTest(why=why):
                (self.t / sw).write_text("x\n" * 99)
                r = self.phase1(*args, rc=rc)
                (self.t / sw).unlink()
                self.assertIn(why, r.stderr)
                self.assertIn("its record isn't saved here", r.stderr)
                self.assertIn("backshot1 save-run NAME", r.stderr)
                self.assertFalse(self.copy.exists())

    def test_the_start_of_a_detached_phase1_is_cut(self):
        """It may be running: said, and not polled, as an earlier run's
        phase1.exit could be taken for this one's."""
        for rc, why in ((255, "the connection to a100.local ended while phase 1 was being started; it may be running there"),
                        (2, "phase 1 didn't start (above)")):
            with self.subTest(rc=rc):
                (self.t / "start-rc").write_text(str(rc))
                r, log = self.go("phase1", "--detach")
                self.assertEqual((r.returncode, r.stdout), (1, ""), r.stderr)
                self.assertIn(why, r.stderr)
                self.assertEqual("its record isn't saved here" in r.stderr and "backshot1 save-run NAME" in r.stderr, rc == 255)
                self.assertFalse([ln for ln in log if "phase1.exit" in ln], log)
                self.assertFalse(self.copy.exists())

    def test_list_names_the_unsaved(self):
        other = "void-20261119-133257"
        out = (f"{'RUN':<40} {'REPO':>8} {'RESTORES':>9}  LAST RESTORE\n"
               f"{other:<40} {'12G':>8} {'0':>9}  never restored\n"
               f"{RUN:<40} {'network':>8} {'1':>9}  PASS\n\nfree on the drive: 100G\n")
        (self.t / "list").write_text(out)
        note = f"backshot1: {RUN}'s record has no copy on this controller: backshot1 save-run {RUN}"
        r, _ = self.go("list")
        self.assertEqual((r.returncode, r.stdout), (0, out))
        self.assertIn(note, r.stderr.splitlines())
        self.assertNotIn(other, r.stderr)
        self.assertFalse(self.copy.exists())
        (self.t / "list-fails").touch()
        self.assertEqual(self.go("list")[0].returncode, 4)
        (self.t / "list-fails").unlink()
        self.phase1()
        r, _ = self.go("list")
        self.assertEqual((r.returncode, r.stdout), (0, out))
        self.assertNotIn("no copy", r.stderr)

    def test_a_run_without_unlock_txt(self):
        """An older backup: saved and put back, with a note."""
        (self.run_ / "baseline/unlock.txt").unlink()
        del self.want["baseline/unlock.txt"]
        r = self.phase1()
        self.assertNotIn("WARNING", r.stderr)
        self.assertIn(f"{RUN} has no baseline/unlock.txt", r.stderr)
        self.assertEqual(self.files(self.copy), self.want)
        shutil.rmtree(self.run_)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.run_), self.want)

    def test_one_lost_ssh_is_no_lost_record(self):
        (self.t / "tails-fail").write_text("x\n" * 3)
        r = self.phase1("--detach")
        self.assertEqual(r.stdout.splitlines(), [f"RUN={RUN}"])
        self.assertEqual(self.files(self.copy), self.want)

    def test_saved_before_a_restore(self):
        """Phase 1 ended after its driver: phase2, and cycle before its first
        round, save what isn't saved, and once only (cycle's second save is
        its round's)."""
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        r, log = self.go("cycle", RUN, "1", "--erase-serial", A100)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.files(self.copy), self.want)
        self.assertEqual([ln for ln in log if ln.endswith(" save")], ["root@a100.local save"] * 2)
        self.assertLess(log.index("root@a100.local save"), min(i for i, ln in enumerate(log) if "bs1-to-stick" in ln))
        shutil.rmtree(self.saved)
        (self.t / "m/a100.local").rename(self.t / "m/192.0.2.54")
        for f in ("rescue-gone", "stick-last"):     # the stick again, found as find-rescue does
            (self.state(A100) / f).unlink()
        r, log = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.copy), self.want)
        self.assertLess(log.index("backotter@192.0.2.54 save"), min(i for i, ln in enumerate(log) if "--detach" in ln))
        _, log = self.go("phase2", RUN)
        self.assertNotIn("backotter@192.0.2.54 save", log)
        # A copy there isn't can't stop a restore, but is said.
        shutil.rmtree(self.saved)
        (self.t / "broken").touch()
        r, _ = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("WARNING", r.stderr)
        # And none is due of a run whose repository is on the drive.
        (self.t / "broken").unlink()
        (self.run_ / "repo-url").unlink()
        r, _ = self.go("phase2", RUN)
        self.assertEqual((r.returncode, len(r.stderr.splitlines())), (0, 1), r.stderr)    # the testbed's line alone
        self.assertFalse(self.copy.exists())

    def cycle(self, count=1):
        """A cycle of the saved run, each round leaving a strict.txt."""
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        (self.t / "strict").touch()
        return self.go("cycle", RUN, str(count), "--erase-serial", A100)

    def test_each_round_saves_what_its_restore_found(self):
        self.phase1()
        r, log = self.cycle(2)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("WARNING", r.stderr)
        self.assertNotIn(self.PW, r.stdout + r.stderr)
        self.assertEqual(self.files(self.copy), {**self.want, "restores/r1/strict.txt": "found 1\n", "restores/r2/strict.txt": "found 2\n"})
        self.private(self.saved)
        order = ["save" if ln.endswith(" save") else "verify" for ln in log if ln.endswith(" save") or "bs1-verify" in ln]
        self.assertEqual(order, ["verify", "save"] * 2)

    def test_a_failed_verify_is_saved_too(self):
        """And the cycle still stops there, in the words bs1-all reads."""
        self.phase1()
        (self.t / "verify-rc").write_text("3")
        r, log = self.cycle(2)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(r.stderr.splitlines()[-1], "backshot1: round 1 of 2 failed at verify")
        self.assertNotIn("PASS", r.stdout)
        self.assertEqual(self.files(self.copy), {**self.want, "restores/r1/strict.txt": "found 1\n"})
        self.assertEqual(len([ln for ln in log if ln.endswith(" save")]), 1)

    def test_a_restore_that_failed_is_saved_too(self):
        """Its strict comparison may be what stopped it; nothing boots the disk."""
        self.phase1()
        (self.t / "restore-rc").write_text("1")
        r, log = self.cycle(2)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(r.stderr.splitlines()[-1], "backshot1: round 1 of 2 failed at phase2")
        self.assertEqual(self.files(self.copy), {**self.want, "restores/stopped/strict.txt": "found it\n"})
        self.assertEqual([ln for ln in log if "systemctl reboot" in ln or "bs1-verify" in ln], [])

    def test_a_stick_that_restarts_ends_the_wait(self):
        """At the first answer from another boot, not at BS1_RESTORE_LIMIT; the
        restore is sent once, and a cycle goes no further."""
        self.phase1()
        (self.t / "no-exit").touch()
        (self.t / "boots").write_text("b1\nb1\nb1\nb2\n")      # before the restore, two polls, restarted
        r, log = self.cycle(2)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("the stick restarted during the restore (its boot id changed)", r.stderr)
        self.assertEqual(r.stderr.splitlines()[-1], "backshot1: round 1 of 2 failed at phase2")
        self.assertEqual(len([ln for ln in log if "restore.exit" in ln]), 3)
        self.assertEqual(len([ln for ln in log if "--detach" in ln and "bs1-restore" in ln]), 1)
        self.assertEqual([ln for ln in log if "systemctl reboot" in ln or "bs1-verify" in ln], [])

    def test_a_stick_with_no_boot_id(self):
        """It is said, and the restore is waited for as before."""
        self.phase1()
        (self.t / "boots").write_text("\n")
        r, _ = self.cycle()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("the stick has no boot id", r.stderr)

    def test_the_strict_comparison_as_a_note(self):
        """BS1_STRICT_NOTE=1, and no other value, through cycle too."""
        self.phase1()
        for env, want in (({}, False), ({"BS1_STRICT_NOTE": "0"}, False), ({"BS1_STRICT_NOTE": "1"}, True)):
            with self.subTest(env):
                (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
                (self.t / "restored-as").write_text("a100.local")
                r, log = self.go("cycle", RUN, "1", "--erase-serial", A100, **env)
                self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
                restore, = [ln for ln in log if "bs1-restore" in ln and "--detach" in ln]
                self.assertEqual("--detach --strict-note " in restore, want, restore)
                self.assertEqual([ln for ln in log if "--plan-only" in ln and "--strict-note" in ln], [])

    def test_a_save_that_fails_after_a_verify_only_warns(self):
        self.phase1()
        (self.t / "broken").touch()
        warning = f"backshot1: WARNING: {RUN}'s record is saved here, but not what the drive has now (above)"
        for rc, want in ((None, 0), ("1", 1)):
            with self.subTest(verify=rc):
                if rc:
                    (self.t / "verify-rc").write_text(rc)
                r, _ = self.cycle()
                self.assertEqual(r.returncode, want, r.stdout + r.stderr)
                self.assertEqual("=== 1 of 1 rounds passed" in r.stdout, want == 0)
                self.assertIn("can't copy", r.stderr)
                self.assertIn(warning, r.stderr)
                self.assertNotIn("the backup is lost with it", r.stderr)
                self.assertEqual(self.files(self.copy), self.want)

    def test_never_over_another(self):
        self.phase1()
        r = self.phase1()
        self.assertIn("saved already, the same", r.stderr)
        (self.copy / "repo-password").write_text("another")
        r = self.phase1()
        self.assertIn("WARNING", r.stderr)
        self.assertEqual((self.copy / "repo-password").read_text(), "another")
        new, = self.saved.glob(f"{RUN}.differs-*")
        self.assertEqual(self.files(new), self.want)
        self.private(self.saved)

    def test_save_run(self):
        r, log = self.go("save-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.copy), self.want)
        (self.copy / "run.log").write_text("changed")
        self.assertEqual(self.go("save-run", RUN)[0].returncode, 1)

    def test_save_run_keeps_what_the_strict_comparison_found(self):
        """Of a restore, its strict.txt alone; over a copy made before the
        restore too, and the drive never gets it back."""
        one, two = "restores/20261219-100000/strict.txt", "restores/20261220-100000/strict.txt"
        self.phase1()
        self.assertEqual(self.files(self.copy), self.want)
        want = dict(self.want)
        for f in (one, two):
            (self.run_ / f).parent.mkdir()
            (self.run_ / f).write_text(f"{f}\n")
            (self.run_ / f).with_name("restore.log").write_text("not this\n")
            want[f] = f"{f}\n"
            with self.subTest(over_a_copy=f):
                r, _ = self.go("save-run", RUN)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"backshot1: {f} added to {RUN}'s record\n", r.stderr)
                self.assertEqual(self.files(self.copy), want)
                self.private(self.saved)
        r, _ = self.go("save-run", RUN)
        self.assertEqual((r.returncode, "added to" in r.stderr), (0, False), r.stderr)
        self.assertEqual([p.name for p in self.saved.iterdir()], [RUN])
        shutil.rmtree(self.saved)
        r, _ = self.go("save-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.copy), want)
        self.private(self.saved)
        shutil.rmtree(self.run_)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.run_), self.want)
        self.assertFalse((self.run_ / "restores").exists())
        # The copy is still the same as the run put back.
        r, _ = self.go("save-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.copy), want)

    def test_put_run(self):
        self.phase1()
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"has runs/{RUN} already: nothing done", r.stderr)
        # The stick written anew and staged again: from the system, or the stick.
        (self.state(A100) / "rescue-ip").write_text("192.0.2.9\n")
        for at in ("a100.local", "192.0.2.9"):
            with self.subTest(at=at):
                shutil.rmtree(self.t / "drive")
                (self.t / "drive/backshot1").mkdir(parents=True)
                r, log = self.go("put-run", RUN)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertNotIn(self.PW, r.stdout + r.stderr)
                self.assertEqual(self.files(self.run_), self.want)
                self.private(self.run_)
                self.assertEqual([p.name for p in self.run_.parent.iterdir()], [RUN])
                self.assertIn(f"{at} put", log[-1])
            if at == "a100.local":
                (self.t / "m/a100.local").rename(self.t / "m/192.0.2.9")

    def test_put_run_cut_short(self):
        """A stream that ended early, or that skipped a file, is no run: the
        next put-run finds the place free."""
        self.phase1()
        shutil.rmtree(self.run_)
        tar = subprocess.run(["tar", "-cf", "-", "-C", str(self.copy), "."], capture_output=True, check=True).stdout
        starts = [m.offset for m in tarfile.open(fileobj=io.BytesIO(tar))]
        for n in (starts[-1], starts[-1] + 100, starts[2], 0):
            with self.subTest(cut=n):
                (self.t / "cut").write_text(str(n))
                r, _ = self.go("put-run", RUN)
                self.assertEqual(r.returncode, 1)
                self.assertIn("isn't put on the drive", r.stderr)
                self.assertFalse(self.run_.exists())
        (self.t / "cut").unlink()
        (self.copy / "run.log").chmod(0)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn("isn't put on the drive (tar here", r.stderr)
        self.assertEqual(list(self.run_.parent.iterdir()), [], "nor what was sent of it")
        (self.copy / "run.log").chmod(0o600)
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.files(self.run_), self.want)

    def test_put_run_needs_a_whole_copy(self):
        self.phase1()
        shutil.rmtree(self.run_)
        for name, why in (("other-1", "saved: " + RUN), ("../x", "isn't a run's name"), (".partial.x", "isn't a run's name")):
            r, log = self.go("put-run", name)
            self.assertEqual(r.returncode, 1)
            self.assertIn(why, r.stderr)
        (self.copy / "repo-password").unlink()
        r, log = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn("it has no repo-password", r.stderr)
        self.assertEqual([ln for ln in log if not ln.endswith(" check")], [])
        self.assertFalse(self.run_.exists())

    def test_put_run_on_an_unstaged_drive(self):
        self.phase1()
        shutil.rmtree(self.t / "drive/backshot1")
        r, _ = self.go("put-run", RUN)
        self.assertEqual(r.returncode, 1)
        self.assertIn("nothing staged yet", r.stderr)


class Lock(Case):
    def setUp(self):
        super().setUp()
        self.machine("a100.local", A100)

    def hold(self):
        """A driver in the middle of phase1."""
        (self.t / "hang").touch()
        p = subprocess.Popen([BASH, str(self.here / "backshot1"), "phase1"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL, env=self.env(), start_new_session=True)
        self.addCleanup(self.end, p)
        for _ in range(200):
            if (self.t / "hanging").exists():
                (self.t / "hang").unlink()
                self.assertIsNone(p.poll())
                return p
            time.sleep(0.05)
        self.fail("the holder never got to phase 1")

    def end(self, p):
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        p.wait()

    def test_held_says_who(self):
        p = self.hold()
        # Another state directory and TMPDIR, or another conf, are no way round.
        for kv in ({}, {"BS1_STATE": str(self.t / "s2"), "TMPDIR": str(self.t)}, {"conf": self.conf("mine.conf")}):
            r, log = self.go("to-stick", **kv)
            self.assertEqual((r.returncode, log), (1, []))
            self.assertIn(f'is driving a100: pid {p.pid}, "backshot1 phase1" with a100.conf, since 20', r.stderr)

    def test_looking_isnt_blocked(self):
        self.hold()
        for args in (["list"], ["preflight"], ["unlock"], ["plan", RUN], ["wait-host"]):
            with self.subTest(args=args):
                r, _ = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)

    def test_another_testbed_isnt_blocked(self):
        self.hold()
        self.machine("other.local", "S2")
        r, _ = self.go("phase1", conf=self.conf(SOURCE_HOST="other", INTERNAL_SERIAL="S2"))
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_released_when_the_holder_is_killed(self):
        p = self.hold()
        self.assertEqual(self.go("phase1")[0].returncode, 1)
        os.kill(p.pid, signal.SIGKILL)     # the driver alone: no trap runs
        p.wait()
        r, _ = self.go("phase1")
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_released_at_its_end(self):
        for _ in range(2):
            r, _ = self.go("phase1")
            self.assertEqual(r.returncode, 0, r.stderr)

    def test_no_lock_no_drive(self):
        """python3 missing or broken stops it: never unlocked by accident."""
        exe(self.t / "bin/python3", "#!/bin/sh\nexit 127\n")
        r, log = self.go("phase1")
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("can't lock", r.stderr)

    def test_a_whole_cycle_of_a_backup_from_before_the_rename(self):
        """Nested: every round's steps are the driver's own calls of itself.
        And the machine starts as a100 and comes back, twice, as thinkpad."""
        (self.t / "arp").write_text("? (192.0.2.54) at 1c:83:41:e8:f7:38 [ether] on eth0\n")
        (self.t / "restored-as").write_text("thinkpad.local")
        r, log = self.go("cycle", RUN, "2", "--erase-serial", A100, conf="thinkpad.conf")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"=== 2 of 2 rounds passed: {RUN}", r.stdout)
        self.assertEqual(r.stderr.count("is a100.conf now"), 1)
        self.assertEqual(len([ln for ln in log if "--detach" in ln and "bs1-restore" in ln]), 2)
        self.assertTrue(any(ln.startswith("root@thinkpad.local") and "bs1-verify" in ln for ln in log))


@unittest.skipUnless(BASH, "needs bash")
class OnTheMachine(unittest.TestCase):
    """The scripts on the drive, with SOURCE_HOST=a100 and the machine, or the
    backup, still called thinkpad."""

    def sh(self, script, host, former="thinkpad"):
        fn = re.search(r"^our_name\(\) .*$", (BS1 / "bs1-common").read_text(), re.M).group(0)
        pre = (f'set -uo pipefail\nSOURCE_HOST=a100\n' + (f'FORMER_NAMES={former}\n' if former else "") + f'{fn}\n'
               f'this_host() {{ echo "{host}"; }}\ndie() {{ echo "die: $*"; exit 1; }}\n'
               'check() { local w=$1; shift; if "$@"; then echo "ok: $w"; else echo "FAIL: $w"; fi; }\n')
        return subprocess.run([BASH, "-c", pre + script], capture_output=True, text=True, timeout=10).stdout

    def backup(self, host, **kw):
        text = (BS1 / "bs1-backup").read_text()
        m = re.search(r"^our_host=\$\(this_host\)\nour_name .*\n", text, re.M)
        return self.sh(m.group(0) + 'echo "backs up $our_host"', host, **kw)

    def test_backup(self):
        self.assertEqual(self.backup("a100"), "backs up a100\n")
        self.assertEqual(self.backup("thinkpad"), "backs up thinkpad\n")
        for h in ("x13", "", "pad", "a100 thinkpad x"):
            self.assertIn("die: this is", self.backup(h))
        self.assertIn("die: this is thinkpad, not a100", self.backup("thinkpad", former=""))

    def verify(self, host, recorded=None):
        text = (BS1 / "bs1-verify").read_text()
        m = re.search(r"^want_host=.*?^fi\n", text, re.M | re.S)
        with tempfile.TemporaryDirectory() as t:
            (Path(t) / "baseline").mkdir()
            if recorded:
                (Path(t) / "baseline/hostname.txt").write_text(recorded + "\n")
            return self.sh(f"RUN={t}\n{m.group(0)}", host)

    def test_verify_wants_the_backups_name(self):
        self.assertIn("ok:", self.verify("thinkpad", "thinkpad"))
        self.assertIn("ok:", self.verify("a100", "a100"))
        self.assertIn("FAIL:", self.verify("a100", "thinkpad"))
        self.assertIn("FAIL:", self.verify("thinkpad", "a100"))

    def test_verify_a_run_without_the_record(self):
        self.assertIn("ok:", self.verify("thinkpad"))
        self.assertIn("ok:", self.verify("a100"))
        self.assertIn("FAIL:", self.verify("localhost"))

    def test_phase1_records_it(self):
        text = (BS1 / "bs1-backup").read_text()
        self.assertLess(text.index('mkdir -p "$RUN/baseline"'), text.index('echo "$our_host" >"$RUN/baseline/hostname.txt"'))


if __name__ == "__main__":
    unittest.main()
