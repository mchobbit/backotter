"""backshot1's steps for BackShot1All (docs/design/bs1-all.md, "b. backshot1's
new steps and options"): stage's tree with bs1-hold and bs1-xcheck, stage
--rescue on a Linux lane, cycle --hold and --load-wipes, wait-host's
BS1_WAIT_HOST, find_host's sweep by the testbed's MACs (find-host, where),
entries, hold, xcheck (and bs1-xcheck's checks), drive-info and drive-label
(LANE_SH), put-run --if-missing, restart, bootstrap, and for an installer
started by kexec bootstrap --kexec and wait-install.

No network, no machine: test_bs1_testbeds's fake ssh (machines are
directories, T/m/NAME holding the disk serials), with more of the commands
run for real against a drive at T/drive, the stick's /run/bs1-bootstrap at
T/runbs, and the farm's files at T/farm."""

import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_testbeds as TB  # noqa: E402  (its root guard, Case and fake ssh)

BS1 = TB.BS1
A100, X13, G3, RUN = TB.A100, TB.X13, TB.G3, TB.RUN
X13_MAC, A100_MAC = "84:a9:38:9f:66:52", "1c:83:41:e8:f7:38"
exe = TB.exe

# The farm's hosts (m@...), first: their files are under T/farm.
FARM = r"""
for a; do case $a in m@*) farm=$a ;; esac; fl=$a; done
if [ -n "${farm:-}" ]; then
    echo "$farm $fl" >>"$T/log"
    case $fl in
    "sha256sum "*) p=${fl#sha256sum }; [ -f "$T/farm$p" ] || exit 1; echo "$(sha256sum "$T/farm$p" | cut -c1-64)  $p" ;;
    "cat "*) p=${fl#cat }; if [ -e "$T/farm-cut" ]; then head -c 5 "$T/farm$p"; else cat "$T/farm$p"; fi ;;
    *) exit 9 ;;
    esac
    exit
fi
"""
# Run for real (after the login check), each logged by a word.
REAL = r"""
case $l in
'test ! -e /cdrom/.disk/backotter.json') echo "$who marker" >>"$T/log"; [ ! -e "$M/stick" ]; exit ;;
*'sh -s -- info '*|*'sh -s -- status '*|*'sh -s -- mybig512 '*|*'sh -s -- mybig512-xfs '*|*'sh -s -- key-sum '*|*'sh -s -- own '*)
    echo "$who lanesh ${l#*sh -s -- }" >>"$T/log"; PATH=$T/drivebin:$PATH sh -c "$l"; exit ;;
*'sh -s -- plan '*|*'sh -s -- make '*)
    echo "$who keypart ${l#*sh -s -- }" >>"$T/log"; cat >"$T/keypart-script"; cat "$T/keypart-out"; exit "$(cat "$T/keypart-rc" 2>/dev/null || echo 0)" ;;
*m=/run/bs1-keypart*) echo "$who keyfile" >>"$T/log"; mkdir -p "$T/run"
    PATH=$T/drivebin:$PATH sh -c "$(printf '%s' "$l" | sed "s#m=/run/bs1-keypart#m=$T/run/kp#; s#^sudo -n sh -c ##; s#^'##; s#'\$##")"; exit ;;
*disk-passphrase.tmp*) echo "$who pass" >>"$T/log"; PATH=$T/drivebin:$PATH sh -c "$l"; exit ;;
*'|| exit 0; exit 3'*) echo "$who has-run" >>"$T/log"; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
*'tar -xpf - -C $d/backshot1'*) echo "$who stagetar" >>"$T/log"; printf '%s\n' "$who $l" >>"$T/log"; cat >"$T/stage.tar"; exit 0 ;;
*'bs1-hold" '*) echo "$who hold ${l##* }" >>"$T/log"; [ ! -e "$T/no-hold" ] || exit 99; echo HOLD=on
    exit "$(cat "$T/hold-rc" 2>/dev/null || echo 0)" ;;
*'bs1-xcheck" '*) printf '%s\n' "$who xcheck ${l##*bs1-xcheck\" }" >>"$T/log"; [ ! -e "$T/no-xcheck" ] || exit 99
    echo "XCHECK luks-uuid PASS -"; exit "$(cat "$T/xcheck-rc" 2>/dev/null || echo 0)" ;;
*'; echo "$d"'\') echo "$who bsdrive" >>"$T/log"; echo "$T/drive"; exit 0 ;;
*'efibootmgr -q -N'*) echo "$who efibootmgr" >>"$T/log"; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
*/run/bs1-bootstrap*|*/backshot1/bootstrap/*)
    [ ! -x "$T/on-remote" ] || "$T/on-remote" "$l"
    l=$(printf '%s' "$l" | sed "s#/run/bs1-bootstrap#$T/runbs#g; s#/proc/sys/kernel/random/boot_id#$M/boot_id#g; s#/sys/kernel/kexec_loaded#$T/kexec_loaded#g")
    # The connection lost in the middle of an answer.
    case $l in *BS1-LOG-END*) [ ! -e "$T/cut-reply" ] || { rm "$T/cut-reply"; bash -c "$l" | head -n 2; exit 0; } ;; esac
    case $l in
    *'setsid bash '*) echo "$who start" >>"$T/log"; [ ! -e "$T/no-start" ] || exit 0
        r=$(printf '%s' "$l" | sed -n 's#.*setsid bash \([^ ]*\) .*#\1#p')
        sed "s#/run/bs1-bootstrap#$T/runbs#g" "$r" >"$r.t"; PATH=$T/drivebin:$PATH bash "$r.t"; exit 0 ;;
    esac
    printf '%s\n' "$who bs ${l#sudo -n sh -c }" >>"$T/log"; PATH=$T/drivebin:$PATH bash -c "$l"; exit ;;
esac
"""
# More answers of the fake, after it logs.
MORE = r"""
*kernel/hostname*) cat "$M/hostname" 2>/dev/null ;;
'cat /proc/sys/kernel/random/boot_id'*) cat "$M/boot_id" ;;
*'systemctl reboot || reboot'*|*' --reboot-other'*) [ -e "$T/no-reboot" ] || echo 2 >"$M/boot_id"
    [ ! -e "$T/drop-once" ] || echo 1 >"$M/drops" ;;
"""


def ssh_text():
    s = TB.SSH
    s = s.replace("exec 9>&-    # as ssh itself does with every descriptor but 0-2\n",
                  "exec 9>&-    # as ssh itself does with every descriptor but 0-2\n" + FARM, 1)
    s = s.replace("printf '%s\\n' \"$who $l\" >>\"$T/log\"\n", REAL + "printf '%s\\n' \"$who $l\" >>\"$T/log\"\n", 1)
    # An installed system (M/installed) takes root alone.
    s = s.replace("# sshd's penalty", '[ ! -e "$M/installed" ] || case $who in backotter@*) echo "$who denied" >>"$T/log"; '
                  'echo "$who: Permission denied" >&3; exit 255 ;; esac\n# sshd\'s penalty', 1)
    i = s.index('case $l in\n*"bs1-list\\" --resolve"*)') + len("case $l in\n")
    return s[:i] + MORE.lstrip("\n") + s[i:]


LSBLK_P = r"""#!/bin/sh
case "$*" in
-Ppno*) sed "s/@LABEL@/$(cat "$T/label")/" "$T/lsblk-P" ;;
"-dno SERIAL") cat "$SERIALS" ;;
*) exit 2 ;;
esac
"""
E2LABEL = r"""#!/bin/sh
echo "e2label $*" >>"$T/drive-log"
[ $# -eq 2 ] || { cat "$T/label"; exit 0; }
[ ! -e "$T/e2label-fails" ] || exit 1
echo "$2" >"$T/label"
"""
STICK_DISK = ('NAME="/dev/sda" LABEL="" FSTYPE="" PKNAME="" TYPE="disk" SERIAL="STICK1"\n'
              'NAME="/dev/sda1" LABEL="BACKOTTER" FSTYPE="vfat" PKNAME="/dev/sda" TYPE="part" SERIAL=""\n'
              'NAME="/dev/sda4" LABEL="@LABEL@" FSTYPE="ext4" PKNAME="/dev/sda" TYPE="part" SERIAL=""\n'
              f'NAME="/dev/nvme0n1" LABEL="" FSTYPE="" PKNAME="" TYPE="disk" SERIAL="{A100}"\n'
              'NAME="/dev/nvme0n1p2" LABEL="root" FSTYPE="ext4" PKNAME="/dev/nvme0n1" TYPE="part" SERIAL=""\n')


def lane_sh():
    text = (BS1 / "backshot1").read_text()
    m = re.search(r"^read -r -d '' LANE_SH <<'LANE_SH_EOF' \|\| true\n(.*?)^LANE_SH_EOF\n", text, re.M | re.S)
    assert m, "no LANE_SH in backshot1"
    return m.group(1)


class Case(TB.Case):
    def setUp(self):
        super().setUp()
        # The driver in a repository's place: testvm/realworld/backshot1, so
        # that bootstrap's SCRIPT (testvm/realworld/) and --with files are its.
        self.repo = self.t / "repo"
        self.here = self.repo / "testvm/realworld/backshot1"
        self.here.mkdir(parents=True)
        for f in (self.t / "here").iterdir():
            if f.is_symlink():
                (self.here / f.name).symlink_to(os.readlink(f))
            else:
                shutil.copy(f, self.here / f.name)
        (self.repo / "testvm/ostree_paths.py").symlink_to(BS1.parent.parent / "ostree_paths.py")
        (self.repo / "testvm/holttest1d").mkdir()
        (self.repo / "testvm/holttest1d/judge.py").symlink_to(BS1.parent.parent / "holttest1d/judge.py")
        exe(self.t / "bin/ssh", ssh_text())
        exe(self.t / "bin/scp", '#!/bin/sh\necho "scp $*" >>"$T/log"\n')
        exe(self.t / "bin/ping", '#!/bin/sh\nfor a; do l=$a; done\necho "$l" >>"$T/pings"\nexit 1\n')
        exe(self.t / "drivebin/lsblk", LSBLK_P)
        exe(self.t / "drivebin/e2label", E2LABEL)
        for b in ("udevadm", "modprobe"):
            exe(self.t / "drivebin" / b, "#!/bin/sh\nexit 0\n")
        exe(self.t / "drivebin/mount", '#!/bin/sh\necho "mount $*" >>"$T/drive-log"\n')
        exe(self.t / "drivebin/df", '#!/bin/sh\necho "Filesystem 1024-blocks Used Available Capacity Mounted on"\n'
                                     'echo "/dev/sda4 1000000 500 409600 1% $3"\n')
        (self.t / "label").write_text("bs1-a100\n")
        (self.t / "lsblk-P").write_text(STICK_DISK)
        self.drive = self.t / "drive/backshot1"
        for d in ("keys", "bin", "runs"):
            (self.drive / d).mkdir(parents=True)
        (self.drive / "bs1.conf").write_text("SOURCE_HOST=a100\nBACKUP_LABEL=bs1-a100\nBACKUP_FSTYPE=ext4\n")
        (self.drive / "keys/disk-passphrase").write_text("own-pass")
        for b in ("bko-holt", "rustic-bko"):
            (self.drive / "bin" / b).write_text(b)

    def sweeps(self):
        """How many times the /24 was swept: two pings each (shtools.short_sweep)."""
        p = self.t / "pings"
        pings = sorted(p.read_text().split()) if p.exists() else []
        n = len(pings) // 2
        self.assertEqual(pings, ["192.0.2.1"] * n + ["192.0.2.254"] * n)
        return n

    def files_in(self, tar):
        with tarfile.open(tar) as t:
            return sorted(n.lstrip("./") for n in t.getnames() if n not in (".", "./"))


class Stage(Case):
    def test_the_tree_has_hold_and_xcheck(self):
        self.machine("a100.local", A100)
        r, log = self.go("stage", "TOOLS")
        self.assertEqual(r.returncode, 0, r.stderr)
        scripts, = [ln for ln in log if ln.startswith("scp") and "bs1-common" in ln]
        for f in ("bs1-hold", "bs1-xcheck", "bs1-verify", "bs1-restore"):
            self.assertIn(f"/{f} ", scripts)

    def test_stage_rescue_on_a_linux_lane(self):
        for conf, serial, extra in (("a100", A100, set()), ("g3", G3, {"bs1-stick-switch"})):
            with self.subTest(conf=conf):
                for m in (self.t / "m").iterdir():
                    shutil.rmtree(m)
                self.machine("192.0.2.54", serial)
                (self.state(serial) / "rescue-ip").write_text("192.0.2.54\n")
                (self.t / "stage.tar").unlink(missing_ok=True)
                r, log = self.go("stage", "--rescue", "TOOLS", conf=conf)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn("backotter@192.0.2.54 stagetar", log)
                files = set(self.files_in(self.t / "stage.tar"))
                for f in ("bs1-hold", "bs1-xcheck", "bs1-common", "bs1-restore", "bs1-verify", "bs1-rustic", "bs1.conf",
                          "bin/bko-holt", "bin/rustic-bko", "keys/authorized_keys", "keys/ssh_host_ed25519_key",
                          "keys/rest-password", "ostree_paths.py", "judge.py"):
                    self.assertIn(f, files)
                self.assertEqual(extra & files, extra)
                if not extra:
                    self.assertNotIn("bs1-stick-switch", files)
                # Through the stick, as root, after its disk was checked.
                cmd, = [ln for ln in log if "--version" in ln]
                self.assertTrue(cmd.startswith("backotter@192.0.2.54 sudo -n sh -c '"), cmd)
                self.assertLess(log.index("backotter@192.0.2.54 check"), log.index("backotter@192.0.2.54 stagetar"))

    def test_stage_rescue_refuses_another_machine(self):
        self.machine("192.0.2.54", X13)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        r, log = self.go("stage", "--rescue", "TOOLS")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"has no disk {A100}", r.stderr)
        self.assertNotIn("backotter@192.0.2.54 stagetar", log)


class Cycle(Case):
    def whole(self, *opts):
        self.saved_copy()
        self.machine("a100.local", A100)
        (self.t / "arp").write_text(f"? (192.0.2.54) at {A100_MAC} [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        return self.go("cycle", RUN, "1", "--erase-serial", A100, *opts)

    def test_hold_and_load_wipes(self):
        r, log = self.whole("--hold", "--load-wipes")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("--- round 1: hold", r.stdout)
        plan, = [ln for ln in log if "--plan-only" in ln]
        self.assertIn(f"--plan-only --load-wipes {RUN}", plan)
        restore, = [ln for ln in log if "bs1-restore" in ln and "--detach" in ln]
        self.assertIn(f"--detach --load-wipes {RUN}", restore)
        hold = log.index("root@a100.local hold on")
        verify = min(i for i, ln in enumerate(log) if 'bs1-verify"' in ln)
        waited = max(i for i, ln in enumerate(log) if "kernel/hostname" in ln and i < verify)
        self.assertLess(waited, hold)
        self.assertLess(hold, verify)

    def test_without_them(self):
        r, log = self.whole()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse([ln for ln in log if "load-wipes" in ln or " hold " in ln])

    def test_a_hold_that_fails_fails_the_round(self):
        (self.t / "hold-rc").write_text("1\n")
        r, log = self.whole("--hold")
        self.assertEqual(r.returncode, 1)
        self.assertIn("round 1 of 1 failed at hold", r.stderr)
        self.assertFalse([ln for ln in log if 'bs1-verify"' in ln])


class WaitHost(Case):
    def test_bs1_wait_host(self):
        self.machine("thinkpad.local", X13)
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        r, _ = self.go("wait-host", BS1_WAIT_HOST="120", BS1_HOST="thinkpad.local")
        self.assertEqual(r.returncode, 1)
        self.assertIn("didn't answer within 120 seconds", r.stderr)
        for bad in ("0", "ten", "-5"):
            r, log = self.go("wait-host", BS1_WAIT_HOST=bad)
            self.assertEqual((r.returncode, log), (1, []))
            self.assertIn("BS1_WAIT_HOST is seconds", r.stderr)


class FindHost(Case):
    def test_by_its_mac(self):
        """No name reaches the X13 (EasyOS, or thinkpad-2.local): found by
        its MAC, and the address kept."""
        self.machine("thinkpad.local", A100)
        self.machine("192.0.2.77", X13)
        (self.t / "m/192.0.2.77/hostname").write_text("thinkpad\n")
        (self.t / "arp").write_text(f"? (192.0.2.76) at {A100_MAC} [ether] on eth0\n"
                                    f"? (192.0.2.77) at {X13_MAC} [ether] on eth0\n")
        r, log = self.go("find-host", conf="x13")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "HOST=192.0.2.77\nNAME=thinkpad\n")
        self.assertEqual((self.state(X13) / "host-ip").read_text(), "192.0.2.77\n")
        self.assertEqual(self.sweeps(), 1)
        # Next time the kept address first, checked again, no sweep.
        r, log = self.go("find-host", conf="x13")
        self.assertEqual(r.stdout, "HOST=192.0.2.77\nNAME=thinkpad\n")
        self.assertEqual(self.sweeps(), 1)
        self.assertEqual(log[0], "root@192.0.2.77 check")

    def test_never_the_stick(self):
        """The stick, by its marker, never; its address (rescue-ip) not at
        all while the stick may be there (its sshd refuses root, then drops
        everybody); once reboot has restarted it (rescue-gone), asked last,
        and the installed system found there (one MAC, one DHCP lease)."""
        self.machine("192.0.2.54", X13)     # the restored system, at the old rescue-ip
        (self.t / "m/192.0.2.54/installed").touch()
        self.machine("192.0.2.55", X13)     # a stick, by its marker
        (self.t / "m/192.0.2.55/stick").touch()
        (self.state(X13) / "rescue-ip").write_text("192.0.2.54\n")
        (self.t / "arp").write_text(f"? (192.0.2.54) at {X13_MAC} [ether] on eth0\n? (192.0.2.55) at {X13_MAC} [ether] on eth0\n")
        r, log = self.go("find-host", conf="x13")
        self.assertEqual(r.returncode, 1)
        self.assertFalse([ln for ln in log if ln.startswith("root@192.0.2.54 ")])
        self.assertIn("root@192.0.2.55 marker", log)
        self.assertFalse((self.state(X13) / "host-ip").exists())
        # After reboot.
        (self.state(X13) / "host-sweep").unlink()
        (self.state(X13) / "rescue-gone").touch()
        r, log = self.go("find-host", conf="x13")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], "HOST=192.0.2.54")
        self.assertEqual((self.state(X13) / "host-ip").read_text(), "192.0.2.54\n")
        self.assertLess(log.index("root@192.0.2.55 marker"), log.index("root@192.0.2.54 check"))
        # The stick up again at its address all the same: its marker refuses it.
        (self.state(X13) / "host-ip").unlink()
        (self.state(X13) / "host-sweep").unlink()
        (self.t / "m/192.0.2.54/stick").touch()
        r, log = self.go("find-host", conf="x13")
        self.assertEqual(r.returncode, 1)
        self.assertIn("root@192.0.2.54 marker", log)
        self.assertFalse((self.state(X13) / "host-ip").exists())

    def test_once_a_minute(self):
        self.machine("192.0.2.77", X13)
        (self.t / "arp").write_text(f"? (192.0.2.77) at {X13_MAC} [ether] on eth0\n")
        self.go("find-host", conf="x13")
        shutil.rmtree(self.t / "m/192.0.2.77")
        r, _ = self.go("find-host", conf="x13")
        self.assertEqual(r.returncode, 1)
        self.assertFalse((self.state(X13) / "host-ip").exists())
        self.assertEqual(self.sweeps(), 1)

    def test_a_name_first_and_bs1_host_alone(self):
        self.machine("x13.local", X13)
        self.machine("192.0.2.77", X13)
        (self.t / "arp").write_text(f"? (192.0.2.77) at {X13_MAC} [ether] on eth0\n")
        r, _ = self.go("find-host", conf="x13")
        self.assertEqual(r.stdout.splitlines()[0], "HOST=x13.local")
        self.assertEqual(self.sweeps(), 0)
        shutil.rmtree(self.t / "m/x13.local")
        r, _ = self.go("find-host", conf="x13", BS1_HOST="x13.local")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.sweeps(), 0)

    def test_steps_use_it(self):
        """verify reaches the system that only its MAC finds."""
        self.machine("192.0.2.77", A100)
        (self.t / "arp").write_text(f"? (192.0.2.77) at {A100_MAC} [ether] on eth0\n")
        r, log = self.go("verify", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue([ln for ln in log if ln.startswith("root@192.0.2.77 ") and 'bs1-verify"' in ln], log)


class Where(Case):
    def test_host(self):
        self.machine("a100.local", A100)
        r, _ = self.go("where")
        self.assertEqual((r.returncode, r.stdout), (0, "WHERE=host\nHOST=a100.local\n"))

    def test_rescue(self):
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        r, _ = self.go("where")
        self.assertEqual((r.returncode, r.stdout), (0, "WHERE=rescue\nRESCUE=192.0.2.54\n"))

    def test_none(self):
        r, log = self.go("where")
        self.assertEqual((r.returncode, r.stdout), (0, "WHERE=none\n"))

    def test_read_only(self):
        self.machine("a100.local", A100)
        for step in ("where", "find-host", "entries"):
            self.go(step)
        self.assertFalse(self.locks.exists())


class Entries(Case):
    def test_count(self):
        self.machine("a100.local", A100)
        r, _ = self.go("entries")
        self.assertEqual((r.returncode, r.stdout), (0, "ENTRIES=7\n"))

    def test_not_up(self):
        r, _ = self.go("entries")
        self.assertEqual((r.returncode, r.stdout), (1, ""))


class Hold(Case):
    def test_words(self):
        self.machine("a100.local", A100)
        for w in ("on", "off", "status"):
            with self.subTest(w=w):
                r, log = self.go("hold", w)
                self.assertEqual((r.returncode, r.stdout), (0, "HOLD=on\n"), r.stderr)
                self.assertIn(f"root@a100.local hold {w}", log)

    def test_its_status_and_failures(self):
        self.machine("a100.local", A100)
        (self.t / "hold-rc").write_text("3\n")
        r, _ = self.go("hold", "on")
        self.assertEqual(r.returncode, 3)
        (self.t / "no-hold").touch()
        r, _ = self.go("hold", "on")
        self.assertEqual(r.returncode, 1)
        self.assertIn("stage first", r.stderr)

    def test_status_takes_no_lock(self):
        self.machine("a100.local", A100)
        self.go("hold", "status")
        self.assertFalse(self.locks.exists())
        self.go("hold", "on")
        self.assertTrue(self.locks.exists())

    def test_usage(self):
        self.machine("a100.local", A100)
        for args in (["hold"], ["hold", "up"], ["hold", "on", "off"]):
            r, log = self.go(*args)
            self.assertEqual(r.returncode, 2)
            self.assertFalse([ln for ln in log if " hold " in ln])

    def test_another_machine(self):
        self.machine("a100.local", X13)
        r, log = self.go("hold", "on")
        self.assertEqual(r.returncode, 1)
        self.assertFalse([ln for ln in log if " hold " in ln])


class XCheckStep(Case):
    def test_ids_go_through(self):
        self.machine("a100.local", A100)
        r, log = self.go("xcheck", RUN, "--half", "B", "luks-uuid", "nvram-entry=Alpine Linux", "plan-fresh")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "XCHECK luks-uuid PASS -\n")
        line, = [ln for ln in log if " xcheck " in ln]
        self.assertEqual(line.rstrip(), rf"root@a100.local xcheck {RUN} --half B luks-uuid nvram-entry=Alpine\ Linux plan-fresh")
        (self.t / "xcheck-rc").write_text("1\n")
        r, _ = self.go("xcheck", RUN, "zpool")
        self.assertEqual(r.returncode, 1)
        (self.t / "no-xcheck").touch()
        r, _ = self.go("xcheck", RUN, "zpool")
        self.assertEqual(r.returncode, 1)
        self.assertIn("stage first", r.stderr)

    def test_unknown_ids_and_usage(self):
        self.machine("a100.local", A100)
        for args in ([RUN, "nope"], [RUN], [RUN, "--half", "C", "zpool"], ["bad/run", "zpool"], [RUN, "nvram-entry="],
                     [RUN, "nvram-entry=a'b"], [RUN, "zpool", "nvram-entry=$(x)"]):
            with self.subTest(args=args):
                r, log = self.go("xcheck", *args)
                self.assertEqual((r.returncode, [ln for ln in log if not ln.endswith(" check")]), (2, []))


class DriveInfo(Case):
    def test_on_the_host(self):
        self.machine("a100.local", A100)
        (self.drive / "bs1-hold").touch()
        (self.drive / "bs1-xcheck").touch()
        r, log = self.go("drive-info")
        self.assertEqual(r.returncode, 0, r.stderr)
        sha = hashlib.sha256(b"bko-holt").hexdigest()
        self.assertEqual(r.stdout, "WHERE=host\nLABEL=bs1-a100\nMODE=own\nFREE_MIB=400\nKEY=present\n"
                                   f"BKO_HOLT_SHA256={sha}\nRUSTIC_SHA256={hashlib.sha256(b'rustic-bko').hexdigest()}\nSTAGED=no\n"
                                   .replace("STAGED=no", "STAGED=yes"))
        self.assertFalse(self.locks.exists())

    def test_on_the_stick(self):
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        (self.drive / "keys/disk-passphrase").unlink()
        r, log = self.go("drive-info")
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertEqual((lines[0], "KEY=absent" in lines, "STAGED=no" in lines), ("WHERE=rescue", True, True))
        self.assertIn("backotter@192.0.2.54 lanesh info bs1-a100 -", log)

    def test_no_drive(self):
        self.machine("a100.local", A100)
        (self.t / "lsblk-P").write_text(STICK_DISK.replace("@LABEL@", "other"))
        r, _ = self.go("drive-info")
        self.assertEqual(r.returncode, 1)
        self.assertIn("0 partitions labelled bs1-a100 or mybig512", r.stderr)


class DriveLabel(Case):
    def setUp(self):
        super().setUp()
        self.machine("a100.local", A100)
        (self.t / "keys/mybig512-disk-passphrase").write_text("mybig512-pass")

    def test_there_and_back(self):
        r, log = self.go("drive-label", "mybig512")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "label").read_text(), "mybig512\n")
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "mybig512-pass")
        self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")
        self.assertEqual(stat.S_IMODE((self.drive / "keys/disk-passphrase").stat().st_mode), 0o600)
        self.assertEqual((self.drive / "keys/label-mode").read_text(), "mybig512\n")
        self.assertIn("BACKUP_LABEL=mybig512", (self.drive / "bs1.conf").read_text().splitlines())
        self.assertNotIn("BACKUP_LABEL=bs1-a100", (self.drive / "bs1.conf").read_text())
        self.assertIn("BACKUP_LABEL=bs1-a100", (self.drive / "bs1.conf.own").read_text())
        self.assertLess(log.index("root@a100.local lanesh mybig512 bs1-a100 -"), log.index("root@a100.local pass"))
        # The passphrase never on a command line.
        self.assertFalse([ln for ln in log if "mybig512-pass" in ln])
        r, _ = self.go("drive-label", "status")
        self.assertEqual(r.stdout, "LABEL=mybig512\nMODE=mybig512\n")
        # Again: each part done already, the drive's own key kept.
        (self.t / "drive-log").unlink()
        r, _ = self.go("drive-label", "mybig512")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")
        self.assertFalse([ln for ln in (self.t / "drive-log").read_text().splitlines() if ln.startswith("e2label /dev/sda4 ")])
        r, _ = self.go("drive-label", "own")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "label").read_text(), "bs1-a100\n")
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "own-pass")
        self.assertFalse((self.drive / "keys/disk-passphrase.own").exists())
        self.assertFalse((self.drive / "keys/label-mode").exists())
        self.assertFalse((self.drive / "bs1.conf.own").exists())
        self.assertIn("BACKUP_LABEL=bs1-a100", (self.drive / "bs1.conf").read_text())
        r, _ = self.go("drive-label", "status")
        self.assertEqual(r.stdout, "LABEL=bs1-a100\nMODE=own\n")

    def test_a_key_lent_and_taken_back(self):
        """own KEYFILE: a backup's older passphrase for its kept LUKS2 header."""
        (self.t / "keys/x13-disk-passphrase").write_text("older-pass")
        for _ in (1, 2):
            r, log = self.go("drive-label", "own", "x13-disk-passphrase")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "older-pass")
            self.assertEqual(stat.S_IMODE((self.drive / "keys/disk-passphrase").stat().st_mode), 0o600)
            self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")
            self.assertFalse([ln for ln in log if "older-pass" in ln])
        self.assertEqual((self.t / "label").read_text(), "bs1-a100\n")
        r, _ = self.go("drive-label", "status")
        self.assertEqual(r.stdout, "LABEL=bs1-a100\nMODE=own+x13-disk-passphrase\n")
        # Straight to mybig512's and back: still the drive's own at the end.
        for word, key in (("mybig512", "mybig512-pass"), ("own", "own-pass")):
            r, _ = self.go("drive-label", word)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), key)
        self.assertFalse((self.drive / "keys/disk-passphrase.own").exists())
        self.assertFalse((self.drive / "keys/label-mode").exists())

    def test_a_key_not_lent(self):
        for name, text, rc in (("x13-disk-passphrase", None, 4), ("x13-disk-passphrase", "pass\n", 4),
                               ("id_ed25519", "x", 2), ("../x-disk-passphrase", None, 2)):
            with self.subTest(name=name, text=text):
                if text is not None:
                    (self.t / "keys" / name).write_text(text)
                r, log = self.go("drive-label", "own", name)
                self.assertEqual((r.returncode, [ln for ln in log if "lanesh" in ln]), (rc, []))
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "own-pass")

    KEYPART = 'NAME="/dev/sda5" LABEL="mybig512" FSTYPE="xfs" PKNAME="/dev/sda" TYPE="part" SERIAL=""\n'

    def key_part(self, key="mybig512-pass"):
        """The stick has a key partition that holds KEY, mounted at T/kp."""
        (self.t / "lsblk-P").write_text(STICK_DISK + self.KEYPART)
        (self.t / "kp/backshot1/keys").mkdir(parents=True, exist_ok=True)
        (self.t / "kp/backshot1/keys/disk-passphrase").write_text(key)
        exe(self.t / "drivebin/findmnt", '#!/bin/sh\n[ "$4" != /dev/sda4 ] || echo "$T/drive"\n[ "$4" != /dev/sda5 ] || echo "$T/kp"\n')

    def test_the_key_partition(self):
        """mybig512-xfs: the key swapped as ever; the label and bs1.conf the drive's own."""
        self.key_part()
        conf = (self.drive / "bs1.conf").read_text()
        for _ in range(2):      # again: nothing more to do, the drive's own key kept
            r, log = self.go("drive-label", "mybig512-xfs")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual((self.t / "label").read_text(), "bs1-a100\n")
            self.assertEqual((self.drive / "bs1.conf").read_text(), conf)
            self.assertFalse((self.drive / "bs1.conf.own").exists())
            self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "mybig512-pass")
            self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")
        self.assertFalse([ln for ln in log if "mybig512-pass" in ln])
        self.assertNotIn(hashlib.sha256(b"mybig512-pass").hexdigest(), r.stdout + r.stderr)
        r, _ = self.go("drive-label", "status")
        self.assertEqual(r.stdout, "LABEL=bs1-a100\nMODE=mybig512-xfs\nKEYPART=/dev/sda5\n")
        r, _ = self.go("drive-info")
        self.assertIn("KEYPART=/dev/sda5\n", r.stdout)
        r, _ = self.go("drive-label", "own")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "own-pass")
        r, _ = self.go("drive-label", "status")
        self.assertEqual(r.stdout, "LABEL=bs1-a100\nMODE=own\nKEYPART=/dev/sda5\n")

    def test_the_key_partition_refused(self):
        def state():
            return (self.t / "label").read_text(), sorted(p.name for p in (self.drive / "keys").iterdir()), (self.drive / "keys/disk-passphrase").read_text()
        start = state()
        r, _ = self.go("drive-label", "mybig512-xfs")           # none on the stick
        self.assertEqual((r.returncode, state()), (4, start))
        self.assertIn("key-part make first", r.stderr)
        for key in ("another", ""):                             # not mybig512's key
            self.key_part(key)
            r, _ = self.go("drive-label", "mybig512-xfs")
            self.assertEqual((r.returncode, state()), (4, start))
            self.assertIn("key-part make again", r.stderr)
        self.key_part()                                         # two LABEL=mybig512
        r, _ = self.go("drive-label", "mybig512")
        self.assertEqual((r.returncode, state()), (4, start))
        self.assertIn("mybig512-xfs", r.stderr)
        with open(self.t / "lsblk-P", "a") as f:
            f.write('NAME="/dev/sdb1" LABEL="mybig512" FSTYPE="xfs" PKNAME="/dev/sdb" TYPE="part" SERIAL=""\n')
        r, _ = self.go("drive-label", "mybig512-xfs")
        self.assertEqual((r.returncode, state()), (4, start))
        self.assertIn("/dev/sdb1", r.stderr)

    def test_the_key_partition_from_a_relabelled_drive(self):
        r, _ = self.go("drive-label", "mybig512")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.key_part()
        r, _ = self.go("drive-label", "mybig512-xfs")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "label").read_text(), "bs1-a100\n")
        self.assertIn("BACKUP_LABEL=bs1-a100", (self.drive / "bs1.conf").read_text())
        self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")

    def test_the_key_partition_not_mountable_here(self):
        """A system with no XFS: said, and the label is set all the same."""
        self.key_part()
        exe(self.t / "drivebin/findmnt", '#!/bin/sh\n[ "$4" != /dev/sda4 ] || echo "$T/drive"\n')
        exe(self.t / "drivebin/mktemp", '#!/bin/sh\nmkdir "$T/kpm" && echo "$T/kpm"\n')
        exe(self.t / "drivebin/mount", '#!/bin/sh\nexit 32\n')
        r, _ = self.go("drive-label", "mybig512-xfs")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("isn't checked here", r.stderr)
        self.assertFalse((self.t / "kpm").exists())

    def test_resumes_after_the_relabel(self):
        (self.t / "label").write_text("mybig512\n")     # relabelled, nothing else done
        r, _ = self.go("drive-label", "mybig512")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drive / "keys/disk-passphrase.own").read_text(), "own-pass")
        self.assertEqual((self.drive / "keys/disk-passphrase").read_text(), "mybig512-pass")

    def test_refused(self):
        def before():
            return sorted(str(p.relative_to(self.t / "drive")) for p in (self.t / "drive").rglob("*")), (self.t / "label").read_text()
        start = before()
        # Another device labelled mybig512 (mybig512 itself, plugged in).
        (self.t / "lsblk-P").write_text(STICK_DISK + 'NAME="/dev/sdb1" LABEL="mybig512" FSTYPE="xfs" PKNAME="/dev/sdb" TYPE="part" SERIAL=""\n')
        r, _ = self.go("drive-label", "mybig512")
        self.assertEqual(r.returncode, 4)
        self.assertIn("/dev/sdb1", r.stderr)
        self.assertEqual(before(), start)
        (self.t / "lsblk-P").write_text(STICK_DISK)
        # No passphrase of mybig512's: refused before anything is asked.
        for text in ("", "pass\n"):
            (self.t / "keys/mybig512-disk-passphrase").write_text(text)
            r, log = self.go("drive-label", "mybig512")
            self.assertEqual((r.returncode, [ln for ln in log if "lanesh" in ln]), (4, []))
        self.assertEqual(before(), start)

    def test_only_with_the_testbeds_own_conf(self):
        conf = self.conf("a100-mybig512.conf", SOURCE_HOST="a100", INTERNAL_SERIAL=A100, BACKUP_LABEL="mybig512", BACKUP_FSTYPE="ext4")
        r, log = self.go("drive-label", "own", conf=conf)
        self.assertEqual((r.returncode, [ln for ln in log if not ln.endswith(" check")]), (2, []))
        self.assertIn("own conf", r.stderr)

    def test_usage(self):
        for args in (["drive-label"], ["drive-label", "x13"], ["drive-label", "own", "x"]):
            r, log = self.go(*args)
            self.assertEqual((r.returncode, [ln for ln in log if not ln.endswith(" check")]), (2, []))


class KeyPart(Case):
    OUT = "T label: gpt\nT /dev/sda4 : start= 1, size= 2\nKEY_START=32505856\nKEY_SECTORS=1048576\n"

    def setUp(self):
        super().setUp()
        (self.t / "keys/mybig512-disk-passphrase").write_text("mybig512-pass")
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        (self.t / "keypart-out").write_text(self.OUT)
        exe(self.t / "drivebin/umount", '#!/bin/sh\n[ ! -d "$T/run/kp" ] || mv "$T/run/kp" "$T/kp-after"; mkdir "$T/run/kp"\n')

    def test_make(self):
        (self.t / "keypart-out").write_text(self.OUT + "KEY_PART=/dev/sda5\n")
        r, log = self.go("key-part", "make", "--stick-serial", "STICK1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.t / "keypart-script").read_text(), (BS1 / "bs1-key-part").read_text())
        self.assertIn("backotter@192.0.2.54 keypart make STICK1 bs1-a100", log)
        key = self.t / "kp-after/backshot1/keys/disk-passphrase"
        self.assertEqual((key.read_text(), stat.S_IMODE(key.stat().st_mode)), ("mybig512-pass", 0o600))
        self.assertFalse((self.t / "run/kp").exists())
        self.assertIn("mount -t xfs /dev/sda5", (self.t / "drive-log").read_text())
        self.assertFalse([ln for ln in log if "mybig512-pass" in ln])
        self.assertEqual(r.stdout, "KEY_START=32505856\nKEY_SECTORS=1048576\nKEY_PART=/dev/sda5\n")
        table, = self.state(A100).glob("stick-table-*.sfdisk")
        self.assertEqual(table.read_text(), "label: gpt\n/dev/sda4 : start= 1, size= 2\n")
        self.assertTrue(self.locks.exists())        # a step of the testbed's

    def test_plan_writes_nothing(self):
        r, log = self.go("key-part", "plan", "--stick-serial", "STICK1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout, "KEY_START=32505856\nKEY_SECTORS=1048576\n")
        self.assertIn("backotter@192.0.2.54 keypart plan STICK1 bs1-a100", log)
        self.assertFalse([ln for ln in log if ln.endswith(" keyfile")])

    def test_refused(self):
        (self.t / "keypart-rc").write_text("4")
        r, log = self.go("key-part", "make", "--stick-serial", "STICK1")
        self.assertEqual((r.returncode, [ln for ln in log if ln.endswith(" keyfile")]), (4, []))
        for serial in (A100, "a b"):
            self.assertEqual(self.go("key-part", "make", "--stick-serial", serial)[0].returncode, 2)
        for args in ([], ["make"], ["status", "x"], ["make", "--stick", "S"], ["wipe", "--stick-serial", "S"]):
            self.assertEqual(self.go("key-part", *args)[0].returncode, 2, args)

    def test_only_from_the_stick(self):
        for m in (self.t / "m").iterdir():
            shutil.rmtree(m)
        self.machine("a100.local", A100)
        r, log = self.go("key-part", "make", "--stick-serial", "STICK1")
        self.assertEqual((r.returncode, [ln for ln in log if "keypart" in ln]), (4, []))
        self.assertIn("to-stick first", r.stderr)

    def test_status(self):
        r, _ = self.go("key-part", "status")
        self.assertEqual((r.returncode, r.stdout), (1, "KEYPART=none\n"), r.stderr)
        DriveLabel.key_part(self)
        r, log = self.go("key-part", "status")
        self.assertEqual((r.returncode, r.stdout), (0, "KEYPART=/dev/sda5\nKEY=ok\n"), r.stderr)
        self.assertFalse(self.locks.exists())
        DriveLabel.key_part(self, "another")
        r, _ = self.go("key-part", "status")
        self.assertEqual((r.returncode, r.stdout), (1, "KEYPART=/dev/sda5\nKEY=differs\n"), r.stderr)

    KEYPART = DriveLabel.KEYPART


class LaneSh(unittest.TestCase):
    """LANE_SH itself, by sh: which partition it takes."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-lanesh-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        (self.t / "bin").mkdir()
        exe(self.t / "bin/lsblk", LSBLK_P)
        exe(self.t / "bin/e2label", E2LABEL)
        exe(self.t / "bin/findmnt", '#!/bin/sh\n[ "$4" = "$(cat "$T/mounted")" ] && echo "$T/drive"\nexit 0\n')
        exe(self.t / "bin/mount", '#!/bin/sh\necho "mount $*" >>"$T/drive-log"\n')
        (self.t / "label").write_text("bs1-g3\n")
        (self.t / "mounted").write_text("/dev/sda4\n")

    def go(self, *args, lsblk=STICK_DISK):
        (self.t / "lsblk-P").write_text(lsblk)
        return subprocess.run(["sh", "-s", "--", *args], input=lane_sh(), capture_output=True, text=True, timeout=30,
                              env={"PATH": f"{self.t}/bin:{os.environ['PATH']}", "T": str(self.t)})

    def test_posix(self):
        for sh in TB.shutil.which("dash") and ("sh", "dash") or ("sh",):
            r = subprocess.run([sh, "-n"], input=lane_sh(), capture_output=True, text=True)
            self.assertEqual((r.returncode, r.stderr), (0, ""))

    def test_the_stick_by_its_serial(self):
        two = STICK_DISK + ('NAME="/dev/sdc" LABEL="" FSTYPE="" PKNAME="" TYPE="disk" SERIAL="OTHER"\n'
                            'NAME="/dev/sdc1" LABEL="BACKOTTER" FSTYPE="vfat" PKNAME="/dev/sdc" TYPE="part" SERIAL=""\n')
        r = self.go("status", "bs1-g3", "-", lsblk=two)
        self.assertEqual(r.returncode, 1)
        self.assertIn("2 BackOtter sticks", r.stderr)
        r = self.go("status", "bs1-g3", "STICK1", lsblk=two)
        self.assertEqual((r.returncode, r.stdout), (0, "LABEL=bs1-g3\nMODE=own\n"), r.stderr)
        r = self.go("status", "bs1-g3", "NOPE", lsblk=two)
        self.assertEqual(r.returncode, 1)

    def test_a_drive_elsewhere_isnt_the_lanes(self):
        """bs1-g3 on another disk than the stick's: not the lane's drive."""
        moved = STICK_DISK.replace('PKNAME="/dev/sda" TYPE="part" SERIAL=""\nNAME="/dev/nvme0n1"',
                                   'PKNAME="/dev/sdx" TYPE="part" SERIAL=""\nNAME="/dev/nvme0n1"')
        r = self.go("status", "bs1-g3", "-", lsblk=moved)
        self.assertEqual(r.returncode, 1)

    def test_mounted_if_nothing_has_it(self):
        (self.t / "mounted").write_text("none\n")
        exe(self.t / "bin/mkdir", '#!/bin/sh\necho "mkdir $*" >>"$T/drive-log"\n')
        self.go("status", "bs1-g3", "-")
        self.assertIn("mount -t ext4 /dev/sda4 /mnt/bs1-backup", (self.t / "drive-log").read_text())

    KEY = ("/run/systemd/cryptsetup/keydev-luks-7e8ea3a8-a9bd-4082-a483-d59e7cfbb366", "/run/cryptsetup-keydev-home")

    def key_mounts(self, *mounts, mount_rc=0):
        """findmnt lists MOUNTS for the drive; mkdir, mount and e2label log."""
        (self.t / "mounts").write_text("".join(f"{m}\n" for m in mounts))
        exe(self.t / "bin/findmnt", '#!/bin/sh\n[ "$4" != /dev/sda4 ] || cat "$T/mounts"\n')
        exe(self.t / "bin/mkdir", '#!/bin/sh\necho "mkdir $*" >>"$T/drive-log"\n')
        exe(self.t / "bin/mount", f'#!/bin/sh\necho "mount $*" >>"$T/drive-log"\nexit {mount_rc}\n')

    def drive_log(self):
        p = self.t / "drive-log"
        lines = [ln for ln in p.read_text().splitlines() if ln.startswith(("mkdir ", "mount ")) or re.match(r"e2label \S+ \S", ln)] if p.exists() else []
        p.unlink(missing_ok=True)
        return lines

    def test_a_key_mount_is_not_the_drives(self):
        """systemd-cryptsetup's read-only mount of the drive, left after the
        boot (g3, CentOS, 2026-12-14): another mount is taken, in any order."""
        (self.t / "drive/backshot1/keys").mkdir(parents=True)
        (self.t / "drive/backshot1/keys/label-mode").write_text("mybig512\n")
        at = str(self.t / "drive")
        for mounts in ((self.KEY[0], at), (at, self.KEY[0]), (*self.KEY, at)):
            with self.subTest(mounts=mounts):
                self.key_mounts(*mounts)
                r = self.go("status", "bs1-g3", "-")
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "LABEL=bs1-g3\nMODE=mybig512\n", ""))
                self.assertEqual(self.drive_log(), [])

    def test_only_key_mounts(self):
        """The drive's own mount is made, after one remount read-write; a
        remount that fails (its umount service was quicker) tries the next."""
        own = ["mkdir -p /mnt/bs1-backup", "mount -t ext4 /dev/sda4 /mnt/bs1-backup"]
        self.key_mounts(*self.KEY)
        r = self.go("status", "bs1-g3", "-")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.drive_log(), [f"mount -o remount,rw {self.KEY[0]}", *own])
        self.key_mounts(*self.KEY, mount_rc=32)
        self.assertEqual(self.go("status", "bs1-g3", "-").returncode, 1)
        self.assertEqual(self.drive_log(), [f"mount -o remount,rw {k}" for k in self.KEY] + own)

    def test_relabel_with_only_key_mounts(self):
        """The label is written to a file system that is read-write again."""
        self.key_mounts(self.KEY[0])
        self.go("mybig512", "bs1-g3", "-")      # it stops at the empty drive, after both
        self.assertEqual(self.drive_log(), [f"mount -o remount,rw {self.KEY[0]}", "e2label /dev/sda4 mybig512",
                                            "mkdir -p /mnt/bs1-backup", "mount -t ext4 /dev/sda4 /mnt/bs1-backup"])

    def test_xfs_isnt_relabelled(self):
        r = self.go("mybig512", "bs1-g3", "-", lsblk=STICK_DISK.replace('"@LABEL@" FSTYPE="ext4"', '"@LABEL@" FSTYPE="xfs"'))
        self.assertEqual(r.returncode, 4)
        self.assertFalse((self.t / "drive-log").exists())


class PutRun(Case):
    def test_if_missing(self):
        self.machine("a100.local", A100)
        self.saved_copy()
        r, log = self.go("put-run", "--if-missing", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("root@a100.local put", log)
        self.assertTrue((self.drive / "runs" / RUN / "layout.json").exists())
        r, log = self.go("put-run", "--if-missing", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("on the drive already", r.stderr)
        self.assertNotIn("root@a100.local put", log)
        # No copy here is no matter when the drive has it.
        shutil.rmtree(self.t / f"backotter-work/backshot1-runs/{A100}")
        r, _ = self.go("put-run", "--if-missing", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_usage(self):
        self.machine("a100.local", A100)
        for args in (["put-run", "--if-missing"], ["put-run", "--if-missing", "a/b"]):
            r, _ = self.go(*args)
            self.assertIn(r.returncode, (1, 2))


class Restart(Case):
    def test_restart(self):
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/boot_id").write_text("1\n")
        (self.t / "m/a100.local/hostname").write_text("a100\n")
        r, log = self.go("restart")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], "a100")
        release = min(i for i, ln in enumerate(log) if "sh -s -- 'bs1-a100'" in ln)
        boot = min(i for i, ln in enumerate(log) if "systemctl reboot" in ln)
        self.assertLess(release, boot)
        self.assertEqual((self.t / "m/a100.local/boot_id").read_text(), "2\n")

    def test_the_same_boot(self):
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/boot_id").write_text("1\n")
        (self.t / "no-reboot").touch()
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        r, _ = self.go("restart")
        self.assertEqual(r.returncode, 1)
        self.assertIn("still in the same boot", r.stderr)

    def test_reboot_other(self):
        """As restart: the drive let go by bs1-release, then the next boot."""
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/boot_id").write_text("1\n")
        (self.t / "m/a100.local/hostname").write_text("a100\n")
        r, log = self.go("reboot-other")
        self.assertEqual(r.returncode, 0, r.stderr)
        release = min(i for i, ln in enumerate(log) if "sh -s -- 'bs1-a100'" in ln)
        boot = min(i for i, ln in enumerate(log) if " --reboot-other" in ln)
        self.assertLess(release, boot)
        self.assertFalse([ln for ln in log if "umount" in ln])

    def test_reboot_other_that_never_was(self):
        self.machine("a100.local", A100)
        (self.t / "m/a100.local/boot_id").write_text("1\n")
        (self.t / "no-reboot").touch()
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        r, _ = self.go("reboot-other")
        self.assertEqual(r.returncode, 1)
        self.assertIn("still in the same boot 5 min", r.stderr)

    def test_ssh_failed_once_but_no_reboot(self):
        """One refused connection isn't a reboot: wait-host's is checked too."""
        self.machine("a100.local", A100)
        for step in ("restart", "reboot-other"):
            with self.subTest(step=step):
                (self.t / "m/a100.local/boot_id").write_text("1\n")
                (self.t / "no-reboot").touch()
                (self.t / "drop-once").touch()
                r, _ = self.go(step)
                self.assertEqual(r.returncode, 1, r.stderr)
                self.assertIn("it never restarted", r.stderr)


class Attended(Case):
    """to-stick's and wait-host's waits: BS1_WAIT_STICK and BS1_WAIT_HOST,
    and 1800 s for an attended run (BS1_ATTENDED, STATE/attended from phase
    1's UNLOCK= or phase2's run), the unattended defaults otherwise."""

    def setUp(self):
        super().setUp()
        # Phase 1's UNLOCK= line, T/unlock's, in both its outputs.
        s = (self.t / "bin/ssh").read_text()
        for was in ('echo "RUN=$RUN"; if [ -e "$T/hang" ]', 'echo "RUN=$RUN" ;;'):
            assert was in s, was
            s = s.replace(was, '[ ! -e "$T/unlock" ] || echo "UNLOCK=$(cat "$T/unlock")"; ' + was, 1)
        exe(self.t / "bin/ssh", s)

    def fast_clock(self, step=60):
        exe(self.t / "bin/date", f'#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * {step}))\n')

    def mark(self, why="phase 1 r: UNLOCK=attended"):
        (self.state(A100) / "attended").write_text(why + "\n")

    def wait_host(self, **env):
        (self.t / "looks").unlink(missing_ok=True)
        r, _ = self.go("wait-host", BS1_HOST="a100.local", **env)
        self.assertEqual(r.returncode, 1)
        return r

    def test_wait_host(self):
        self.fast_clock()
        self.assertIn("didn't answer within 600 seconds", self.wait_host().stderr)
        self.mark()
        r = self.wait_host()
        self.assertIn("didn't answer within 1800 seconds", r.stderr)
        self.assertIn("attended (phase 1 r: UNLOCK=attended): waiting up to 1800 s", r.stderr)
        self.assertIn("didn't answer within 900 seconds", self.wait_host(BS1_WAIT_HOST="900").stderr)
        self.assertIn("didn't answer within 600 seconds", self.wait_host(BS1_ATTENDED="no").stderr)
        (self.state(A100) / "attended").unlink()
        r = self.wait_host(BS1_ATTENDED="yes")
        self.assertIn("didn't answer within 1800 seconds", r.stderr)
        self.assertIn("attended (BS1_ATTENDED=yes)", r.stderr)
        for bad in ({"BS1_ATTENDED": "maybe"}, {"BS1_WAIT_HOST": "soon", "BS1_ATTENDED": "yes"}):
            with self.subTest(env=bad):
                r, log = self.go("wait-host", **bad)
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn("is yes or no" if "BS1_WAIT_HOST" not in bad else "BS1_WAIT_HOST is seconds", r.stderr)

    def to_stick(self, **env):
        for m in (self.t / "m").iterdir():
            shutil.rmtree(m)
        self.machine("a100.local", A100)
        (self.t / "stays").touch()      # the machine stays up: no stick comes
        (self.t / "looks").unlink(missing_ok=True)
        r, log = self.go("to-stick", **env)
        self.assertEqual(r.returncode, 1, r.stdout)
        return r, log

    def test_to_stick(self):
        self.fast_clock(300)
        for env, mark, want in (({}, False, 420), ({}, True, 1800), ({"BS1_WAIT_STICK": "120"}, True, 120),
                                ({"BS1_ATTENDED": "no"}, True, 420), ({"BS1_ATTENDED": "yes"}, False, 1800)):
            with self.subTest(env=env, mark=mark):
                (self.state(A100) / "attended").unlink(missing_ok=True)
                if mark:
                    self.mark()
                r, log = self.to_stick(**env)
                self.assertIn(f"the stick didn't answer within {want} seconds", r.stderr)
                self.assertEqual("attended (" in r.stderr, want == 1800, r.stderr)
                self.assertTrue([ln for ln in log if "bs1-to-stick" in ln])

    def test_to_stick_refuses_a_limit_that_isnt_seconds(self):
        """Before the machine leaves its system."""
        for bad in ("0", "7m", "-1"):
            with self.subTest(bad=bad):
                r, log = self.to_stick(BS1_WAIT_STICK=bad)
                self.assertIn("BS1_WAIT_STICK is seconds", r.stderr)
                self.assertFalse([ln for ln in log if "bs1-to-stick" in ln], log)

    def test_phase1_marks_and_clears(self):
        self.machine("a100.local", A100)
        f = self.state(A100) / "attended"
        for args in (["phase1"], ["phase1", "--detach"]):
            with self.subTest(args=args):
                (self.t / "unlock").write_text("attended")
                r, _ = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(f.read_text(), f"phase 1 {RUN}: UNLOCK=attended\n")
                (self.t / "unlock").write_text("drive")
                r, _ = self.go(*args)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertFalse(f.exists())
        # No UNLOCK= line: as it was.
        self.mark()
        (self.t / "unlock").unlink()
        self.assertEqual(self.go("phase1")[0].returncode, 0)
        self.assertTrue(f.exists())

    def test_phase2_by_the_runs_copy(self):
        copy = self.saved_copy()
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")
        f = self.state(A100) / "attended"
        (copy / "baseline/unlock.txt").write_text("attended:luks\n")
        r, _ = self.go("phase2", RUN)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(f.read_text(), f"phase2 {RUN}: its baseline's unlock.txt says attended\n")
        (copy / "baseline/unlock.txt").write_text("none\n")
        self.assertEqual(self.go("phase2", RUN)[0].returncode, 0)
        self.assertFalse(f.exists())
        # No copy here (its repository on the drive): phase 1's mark stands.
        self.mark()
        shutil.rmtree(copy)
        self.go("phase2", RUN)
        self.assertTrue(f.exists())

    def test_cycle_waits_as_unattended(self):
        self.saved_copy()
        self.machine("a100.local", A100)
        (self.t / "arp").write_text(f"? (192.0.2.54) at {A100_MAC} [ether] on eth0\n")
        (self.t / "restored-as").write_text("a100.local")
        self.mark()
        r, _ = self.go("cycle", RUN, "1", "--erase-serial", A100)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("attended (", r.stderr)
        r, log = self.go("cycle", RUN, "1", "--erase-serial", A100, BS1_ATTENDED="sometimes")
        self.assertEqual(r.returncode, 1)
        self.assertIn("BS1_ATTENDED is yes or no", r.stderr)
        self.assertFalse([ln for ln in log if "bs1-to-stick" in ln])


# The FreeBSD lane's restarts (README.md, "FreeBSD: the a100-bsd lane").
BSD_RESTART = "sync; (sleep 2; shutdown -r now) </dev/null >/dev/null 2>&1 &"
BSD_MORE = r"""
*'(sleep 2; shutdown -r now) </dev/null >/dev/null 2>&1 &'*) [ -e "$T/no-reboot" ] || echo 2 >"$M/boot_id" ;;
"""
# A Linux system that lets backotter in but hasn't the stick's marker (M/no-marker).
LINUX_MARKER = r"""'test -e /cdrom/.disk/backotter.json') echo "$who marker?" >>"$T/log"; [ ! -e "$M/no-marker" ]; exit ;;
"""


class RebootByWhatAnswers(Case):
    """reboot: the stick and the installed system may have one address (the
    FreeBSD lane's one MAC and DHCP lease, BS1_HOST): which is up is told by
    what answers, never by the address."""

    IP = "192.0.2.54"

    def setUp(self):
        super().setUp()
        s = (self.t / "bin/ssh").read_text()
        i = s.index("case $l in\n*kernel/hostname*)") + len("case $l in\n")
        s = s[:i] + BSD_MORE.lstrip("\n") + s[i:]
        s = s.replace("case $l in\n'test ! -e /cdrom/.disk/backotter.json')", "case $l in\n" + LINUX_MARKER + "'test ! -e /cdrom/.disk/backotter.json')", 1)
        exe(self.t / "bin/ssh", s)
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\n')
        (self.t / "restored-as").write_text("gone")
        self.bsd = self.conf(LANE_OS="freebsd", LANE_SERIAL="L", STICK_SERIAL="T", BACKUP_LABEL="BS1BSD")

    def at_the_address(self, what):
        """The stick, the installed system (backotter refused) or nothing."""
        for m in (self.t / "m").iterdir():
            shutil.rmtree(m)
        (self.t / "sleeps").write_text("")
        (self.state(A100) / "rescue-ip").write_text(self.IP + "\n")
        for f in ("rescue-gone", "stick-last"):
            (self.state(A100) / f).unlink(missing_ok=True)
        if what:
            self.machine(self.IP, A100)
            m = self.t / "m" / self.IP
            (m / "boot_id").write_text("1\n")
            (m / "hostname").write_text("a100\n")
            if what == "installed":
                (m / "installed").touch()

    def reboot(self, *args, conf=None):
        return self.go("reboot", *args, conf=conf or self.bsd, BS1_HOST=self.IP)

    def test_the_installed_system_at_the_sticks_address(self):
        """Restarted as restart does: the drive let go, the restart, its next boot."""
        for conf, restart in ((None, BSD_RESTART), ("a100", "systemctl reboot || reboot")):
            with self.subTest(conf=conf):
                self.at_the_address("installed")
                r, log = self.reboot(conf=conf)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertIn(f"root@{self.IP} is a100's installed system, not its stick", r.stderr)
                release = min(i for i, ln in enumerate(log) if ln.startswith(f"root@{self.IP} sh -s -- 'BS1BSD'")
                              or ln.startswith(f"root@{self.IP} sh -s -- 'bs1-a100'"))
                boot, = [i for i, ln in enumerate(log) if restart in ln]
                self.assertLess(release, boot)
                self.assertTrue(log[boot].startswith(f"root@{self.IP} "), log[boot])
                self.assertEqual((self.t / "m" / self.IP / "boot_id").read_text(), "2\n")
                # backotter tried once (refused), never the stick's restart.
                self.assertEqual([ln for ln in log if ln.startswith("backotter@")], [f"backotter@{self.IP} denied"])
                # It was found up: no stick was restarted.
                self.assertTrue((self.state(A100) / "stick-last").exists())
                self.assertFalse((self.state(A100) / "rescue-gone").exists())

    def test_the_stick(self):
        self.at_the_address("stick")
        r, log = self.reboot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log[-1], f"backotter@{self.IP} mdo sh -c '{BSD_RESTART}'")
        self.assertFalse([ln for ln in log if ln.startswith("root@")], log)
        self.assertTrue((self.state(A100) / "rescue-gone").exists())
        # --stick: the same.
        self.at_the_address("stick")
        r, log = self.reboot("--stick")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(log[-1], f"backotter@{self.IP} mdo sh -c '{BSD_RESTART}'")

    def test_stick_only_leaves_the_installed_system(self):
        self.at_the_address("installed")
        r, log = self.reboot("--stick")
        self.assertEqual(r.returncode, 1)
        self.assertIn("can't tell which of a100's systems is up", r.stderr)
        self.assertIn("nothing done", r.stderr)
        self.assertFalse([ln for ln in log if ln.startswith("root@")], log)
        self.assertEqual((self.t / "m" / self.IP / "boot_id").read_text(), "1\n")
        self.assertEqual(len((self.t / "sleeps").read_text().splitlines()), 3)

    def test_nothing_up(self):
        for conf in (None, "a100"):
            with self.subTest(conf=conf):
                self.at_the_address(None)
                r, log = self.reboot(conf=conf)
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn(f"backotter@{self.IP} isn't its rescue stick (exit 255), and root@{self.IP} isn't its installed system; "
                              "not restarting either", r.stderr)
                self.assertFalse((self.state(A100) / "rescue-gone").exists())
        (self.state(A100) / "rescue-ip").unlink()
        r, log = self.reboot()
        self.assertEqual((r.returncode, log), (1, []))
        self.assertIn("no rescue stick of a100's found yet (find-rescue)", r.stderr)

    def test_another_testbeds_stick_at_once(self):
        self.at_the_address("stick")
        (self.t / "m" / self.IP / "serials").write_text(X13 + "\n")
        r, log = self.reboot()
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"has no disk {A100}, so it isn't a100", r.stderr)
        self.assertEqual(log, [f"backotter@{self.IP} check"])

    def test_linux_without_the_marker_isnt_the_stick(self):
        """backotter gets in, but no /cdrom/.disk/backotter.json: the installed system."""
        self.at_the_address("stick")
        (self.t / "m" / self.IP / "no-marker").touch()
        r, log = self.reboot(conf="a100")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("not the rescue stick", r.stderr)
        self.assertFalse([ln for ln in log if "sudo -n systemctl reboot" in ln], log)
        self.assertTrue([ln for ln in log if ln.startswith(f"root@{self.IP} ") and "systemctl reboot || reboot" in ln], log)

    def test_restart_on_the_freebsd_lane(self):
        self.at_the_address("installed")
        r, log = self.go("restart", conf=self.bsd, BS1_HOST=self.IP)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertTrue([ln for ln in log if ln == f"root@{self.IP} {BSD_RESTART}"], log)
        self.assertEqual((self.t / "m" / self.IP / "boot_id").read_text(), "2\n")

    def test_usage(self):
        for args in (["--host"], ["--stick", "x"]):
            with self.subTest(args=args):
                r, log = self.reboot(*args)
                self.assertEqual((r.returncode, log), (2, []))
                self.assertIn("usage: backshot1 reboot [--stick]", r.stderr)


# A slow sshd (GhostBSD's: its UseDNS lookup asks mdns, ~10 s before the
# banner): M/slow-banner holds how many connections time out in the banner
# exchange, as OpenSSH says it.  Every ConnectTimeout is logged, and every
# old login (no IdentitiesOnly).
SLOW_BANNER = r"""n=$(cat "$M/slow-banner" 2>/dev/null || echo 0)
for a; do case $a in ConnectTimeout=*) echo "${a#ConnectTimeout=}" >>"$T/timeouts" ;; esac; done
case "$*" in *IdentitiesOnly*) ;; *) echo "$who" >>"$T/old-logins" ;; esac
[ "$n" -eq 0 ] || { echo $((n - 1)) >"$M/slow-banner"; echo "$who slow" >>"$T/log"
    echo "Connection timed out during banner exchange" >&3; echo "Connection to ${who#*@} port 22 timed out" >&3; exit 255; }
"""


class SlowBanner(Case):
    """A slow sshd banner (GhostBSD on the A100, F13): ssh's ConnectTimeout
    is the conf's SSH_CONNECT_TIMEOUT (10 s unless it says; a100-bsd.conf's
    30), and a banner that times out never sends adopt or stage to the old
    login, whose known_hosts has no entry for the testbed ("Host key
    verification failed.", 2026-12-18)."""

    IP = "192.0.2.54"

    def setUp(self):
        super().setUp()
        s = (self.t / "bin/ssh").read_text()
        at = '[ -d "$M" ] || { echo "ssh: $who: no route" >&3; exit 255; }\n'
        assert s.count(at) == 1
        exe(self.t / "bin/ssh", s.replace(at, at + SLOW_BANNER, 1))
        self.bsd = dict(LANE_OS="freebsd", LANE_SERIAL="L", STICK_SERIAL="T", BACKUP_LABEL="BS1BSD")
        self.machine(self.IP, A100)
        (self.t / "m" / self.IP / "installed").touch()

    def slow(self, n):
        for f in ("timeouts", "old-logins"):
            (self.t / f).unlink(missing_ok=True)
        (self.t / "m" / self.IP / "slow-banner").write_text(f"{n}\n")

    def lines(self, name):
        p = self.t / name
        return p.read_text().splitlines() if p.exists() else []

    def adopt(self, **kv):
        return self.go("adopt", conf=self.conf(**self.bsd, **kv), BS1_HOST=self.IP)

    def test_the_conf_s_timeout(self):
        for kv, want in (({}, "10"), ({"SSH_CONNECT_TIMEOUT": "30"}, "30")):
            with self.subTest(kv=kv):
                self.slow(0)
                r, _ = self.adopt(**kv)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(set(self.lines("timeouts")), {want})
        # The Linux lane's too.
        self.slow(0)
        self.machine("a100.local", A100)
        r, _ = self.go("release-drive", conf=self.conf(SSH_CONNECT_TIMEOUT="25"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(set(self.lines("timeouts")), {"25"})

    def test_a_bad_timeout_is_refused_before_any_ssh(self):
        for v in ("0", "x", "301", "1.5", "-3", ""):
            with self.subTest(v=v):
                self.slow(0)
                r, log = self.adopt(SSH_CONNECT_TIMEOUT=v)
                if v == "":
                    # Set but empty: the default, as an unset one.
                    self.assertEqual(r.returncode, 0, r.stderr)
                    continue
                self.assertEqual((r.returncode, log), (1, []))
                self.assertIn(f"SSH_CONNECT_TIMEOUT is seconds, 1 to 300, not \"{v}\"", r.stderr)

    def test_not_from_the_environment(self):
        self.slow(0)
        r, _ = self.go("adopt", conf=self.conf(**self.bsd), BS1_HOST=self.IP, SSH_CONNECT_TIMEOUT="99")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(set(self.lines("timeouts")), {"10"})

    def test_the_a100_bsd_lane_waits_30_s(self):
        r = subprocess.run(["sh", "-euc", f'. "{TB.BS1 / "a100-bsd.conf"}"; echo "$SSH_CONNECT_TIMEOUT"'],
                           capture_output=True, text=True, timeout=10)
        self.assertEqual((r.returncode, r.stdout), (0, "30\n"), r.stderr)
        for n in ("a100", "x13", "g3"):
            self.assertNotIn("SSH_CONNECT_TIMEOUT", (TB.BS1 / f"{n}.conf").read_text(), n)

    def test_one_slow_banner_is_asked_again_with_the_pinned_login(self):
        # adopt on the FreeBSD lane, stage on the Linux lane's: one old_login_if_new.
        for step, kv in ((["adopt"], self.bsd), (["stage", "TOOLS"], {})):
            with self.subTest(step=step):
                self.slow(1)
                r, log = self.go(*step, conf=self.conf(**kv), BS1_HOST=self.IP)
                self.assertEqual(r.returncode, 0, r.stderr)
                self.assertEqual(self.lines("old-logins"), [])
                self.assertEqual(log[0], f"root@{self.IP} slow")
                self.assertNotIn("Host key verification", r.stderr)

    def test_two_slow_banners_keep_the_pinned_login(self):
        self.slow(2)
        r, log = self.adopt()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"root@{self.IP}'s sshd answers, but sent no banner within 10 s, twice (SSH_CONNECT_TIMEOUT in c.conf): "
                      "keeping the pinned login", r.stderr)
        self.assertEqual(self.lines("old-logins"), [])
        self.assertTrue([ln for ln in log if "bs1-adopt" in ln], log)

    def test_a_banner_that_never_comes_is_the_timeout_s_complaint(self):
        """machine_check says it can't check, after ssh's own words: the
        banner's timeout, never the old login's host key."""
        self.slow(9)
        r, log = self.adopt()
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.lines("old-logins"), [])
        self.assertIn("Connection timed out during banner exchange", r.stderr)
        self.assertIn(f"can't check that root@{self.IP} is a100, the machine with disk {A100} (exit 255): nothing done", r.stderr)
        self.assertFalse([ln for ln in log if "bs1-adopt" in ln], log)

    def test_a_refusal_still_tries_the_old_login(self):
        """Not adopted yet (the old login alone): as before."""
        self.slow(0)
        (self.t / "m" / self.IP / "old-login").touch()
        r, log = self.adopt()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"root@{self.IP}", self.lines("old-logins"))
        self.assertTrue([ln for ln in log if "bs1-adopt" in ln], log)


BOOTSTRAP = """#!/bin/bash
echo "args: $*"
[ -z "${FAIL:-}" ] || exit 3
cat "$2" >/dev/null
echo BKO-TEST-INSTALL-OK
"""


class Bootstrap(Case):
    def setUp(self):
        super().setUp()
        exe(self.repo / "testvm/realworld/test-bootstrap.sh", BOOTSTRAP)
        (self.repo / "testvm/tool").mkdir()
        (self.repo / "testvm/tool/plan.py").write_text("print(1)\n")
        (self.t / "farm/srv/in").mkdir(parents=True)
        (self.t / "farm/srv/in/os.iso").write_bytes(b"ISO" * 1000)
        self.hosts = self.t / "hosts.json"
        self.hosts.write_text(json.dumps({"hosts": [{"name": "chopin", "ssh": "m@chopin.local", "enabled": True},
                                                    {"name": "bigfoot", "ssh": "m@bigfoot.local", "enabled": True},
                                                    {"name": "choubox", "ssh": "m@choubox.local", "enabled": False}]}))
        (self.t / "stage-for-real").touch()   # the fake says where the drive is
        self.machine("192.0.2.54", A100)
        (self.state(A100) / "rescue-ip").write_text("192.0.2.54\n")

    def boot(self, *extra, args=("{SERIAL}", "{INPUT:os.iso}", "{KEYS}", "{HOST}", "{DIR}"), **env):
        return self.go("bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--with", "testvm/tool/plan.py",
                       "--input", "chopin:/srv/in/os.iso", "--ok", "BKO-TEST-INSTALL-OK", *extra, "--", *args,
                       BS1_HOSTS_JSON=str(self.hosts), **env)

    def test_a_run(self):
        r, log = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        row = self.drive / "bootstrap/bs-test"
        self.assertEqual((row / "test-bootstrap.sh").read_text(), BOOTSTRAP)
        self.assertEqual((row / "plan.py").read_text(), "print(1)\n")
        self.assertEqual((row / "os.iso").read_bytes(), b"ISO" * 1000)
        d = str(self.t / "drive")
        want = f"args: {A100} {row}/os.iso {d}/backshot1/keys a100 {row}"
        self.assertEqual((self.state(A100) / "bootstrap-bs-test.log").read_text(), f"{want}\nBKO-TEST-INSTALL-OK\n")
        self.assertEqual((row / "bs-test.log").read_text(), f"{want}\nBKO-TEST-INSTALL-OK\n")
        self.assertIn(want, r.stdout)
        self.assertIn("backotter@192.0.2.54 start", log)
        self.assertEqual((self.t / "runbs/bs-test.exit").read_text(), "0\n")
        # The input read where it is, then copied; nothing asked of Bigfoot.
        self.assertIn("m@chopin.local sha256sum /srv/in/os.iso", log)
        self.assertIn("m@chopin.local cat /srv/in/os.iso", log)
        self.assertFalse([ln for ln in log if "bigfoot" in ln])
        # Again: the input is on the drive already.
        r, log = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("os.iso is on the drive already", r.stderr)
        self.assertNotIn("m@chopin.local cat /srv/in/os.iso", log)

    def test_a_failure(self):
        r, _ = self.boot(FAIL="1")
        # FAIL reaches only the fake's environment through the run file? no:
        # the run file runs in the fake ssh's environment, which has it.
        self.assertEqual(r.returncode, 1)
        self.assertIn("exited 3", r.stderr)
        self.assertTrue((self.state(A100) / "bootstrap-bs-test.log").exists())

    def test_the_wrong_last_line(self):
        r, _ = self.boot("--ok", "SOMETHING-ELSE")
        self.assertEqual(r.returncode, 1)
        self.assertIn("its last line isn't SOMETHING-ELSE", r.stderr)

    def test_inputs_missing_or_short(self):
        (self.t / "farm-cut").touch()
        r, log = self.boot()
        self.assertEqual(r.returncode, 4)
        self.assertIn("short or wrong", r.stderr)
        self.assertNotIn("backotter@192.0.2.54 start", log)
        self.assertFalse((self.drive / "bootstrap/bs-test/os.iso").exists())
        self.assertFalse((self.drive / "bootstrap/bs-test/os.iso.part").exists())
        (self.t / "farm-cut").unlink()
        (self.t / "farm/srv/in/os.iso").unlink()
        r, log = self.boot()
        self.assertEqual(r.returncode, 4)
        self.assertIn("isn't there", r.stderr)
        self.assertNotIn("backotter@192.0.2.54 start", log)

    def test_a_local_input(self):
        iso = self.t / "local/os.iso"
        iso.parent.mkdir()
        iso.write_bytes(b"LOCAL")
        r, _ = self.go("bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--input", str(iso), "--",
                       "{SERIAL}", "{INPUT:os.iso}")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.drive / "bootstrap/bs-test/os.iso").read_bytes(), b"LOCAL")

    def test_the_limit(self):
        (self.t / "no-start").touch()
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 60))\n')
        r, _ = self.boot("--limit", "2")
        self.assertEqual(r.returncode, 5)
        self.assertIn("within 2 min", r.stderr)

    def test_only_on_its_stick(self):
        # The installed system, by name, and at the stick's old address (one lease).
        self.machine("a100.local", A100)
        (self.t / "m/192.0.2.54/installed").touch()
        r, log = self.boot()
        self.assertEqual(r.returncode, 3)
        self.assertIn("installed system is up", r.stderr)
        shutil.rmtree(self.t / "m/a100.local")
        shutil.rmtree(self.t / "m/192.0.2.54")
        r, log = self.boot()
        self.assertEqual(r.returncode, 3)
        self.assertIn("isn't on its stick", r.stderr)
        # Another testbed's stick at its address: not on its own stick.
        self.machine("192.0.2.54", X13)
        r, log = self.boot()
        self.assertEqual(r.returncode, 3)
        self.assertIn("isn't on its stick", r.stderr)
        self.assertFalse([ln for ln in log if " bs " in ln or ln.endswith(" start")])

    def test_usage_before_anything(self):
        bad = (
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "{SERIAL}"],                        # no --
            ["bs/x", "test-bootstrap.sh", "--erase-serial", A100, "--"],
            ["bs-test", "nope.sh", "--erase-serial", A100, "--"],
            ["bs-test", "../test-bootstrap.sh", "--erase-serial", A100, "--"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--", "{NOPE}"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--", "{INPUT:other.iso}"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--with", "../etc/passwd", "--"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--input", "bigfoot:/srv/in/os.iso", "--"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--input", "choubox:/srv/in/os.iso", "--"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--input", "chopin:/srv/../os.iso", "--"],
            ["bs-test", "test-bootstrap.sh", "--erase-serial", A100, "--limit", "0", "--"],
        )
        for args in bad:
            with self.subTest(args=args):
                r, log = self.go("bootstrap", *args, BS1_HOSTS_JSON=str(self.hosts))
                self.assertEqual((r.returncode, [ln for ln in log if not ln.endswith(" check")]), (2, []), r.stderr)

    def test_the_serial(self):
        r, log = self.go("bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", X13, "--")
        self.assertEqual(r.returncode, 1)
        self.assertIn(f"--erase-serial {A100}", r.stderr)
        self.assertEqual([ln for ln in log if not ln.endswith(" check")], [])


KEXEC = """#!/bin/bash
echo "args: $*"
echo started >>"$T/started"
[ -z "${FAIL:-}" ] || exit 3
echo "${LAST:-BKO-TEST-KEXEC}"
[ -z "${GONE:-}" ] || mv "$T/m/192.0.2.54" "$T/gone"
"""
EFIBOOTMGR = """#!/bin/sh
case "$*" in
"") echo "BootCurrent: 0001"; [ ! -e "$T/bootnext" ] || echo "BootNext: 0007"; echo "BootOrder: 0001,0007"
    echo 'Boot0001* stick  HD(2)/\\\\EFI\\\\boot'; echo 'Boot0007* CentOS Stream  HD(1)/\\\\EFI\\\\centos\\\\shimx64.efi' ;;
"-q -N") [ ! -e "$T/efi-fails" ] || exit 5; [ -e "$T/efi-keeps" ] || rm "$T/bootnext" ;;
*) exit 2 ;;
esac
"""


class Kexec(Case):
    """bootstrap --kexec and wait-install, on g3: the installer is booted in
    the stick's place and restarts the machine by itself."""
    OLD, NEW = "install-20261201-101010", "install-20261214-112035"

    def setUp(self):
        super().setUp()
        exe(self.repo / "testvm/realworld/test-bootstrap.sh", KEXEC)
        exe(self.t / "drivebin/efibootmgr", EFIBOOTMGR)
        exe(self.t / "drivebin/sleep", "#!/bin/sh\nexit 0\n")      # the stick's; on-sleep is the controller's
        (self.here / "bs1-stick-switch").unlink()
        exe(self.here / "bs1-stick-switch", '#!/bin/bash\necho "switched $*" >>"$T/log"\n[ ! -e "$T/switch-fails" ] || exit 1\n')
        # A clock of 20 s a look, so that every limit ends.
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 20))\n')
        self.row = self.drive / "bootstrap/bs-test"
        self.results(self.OLD, "BKO-TEST-INSTALL-OK")       # an earlier install of the row, which passed
        self.stick("1")
        (self.state(G3) / "rescue-ip").write_text("192.0.2.54\n")
        (self.state(G3) / "net").write_text("192.0.2.9/24\n")

    def results(self, name, result):
        (self.row / name).mkdir(parents=True, exist_ok=True)
        if result is not None:
            (self.row / name / "RESULT").write_text(result + "\n")

    def stick(self, boot):
        self.machine("192.0.2.54", G3)
        (self.t / "m/192.0.2.54/boot_id").write_text(boot + "\n")

    def boot(self, *extra, **env):
        return self.go("bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", G3, "--ok", "BKO-TEST-KEXEC", "--kexec",
                       *extra, "--", "{SERIAL}", conf="g3", **env)

    def wait(self, *extra, **env):
        return self.go("wait-install", "bs-test", "--result", "BKO-TEST-INSTALL-OK", *extra, conf="g3", **env)

    def handed_over(self):
        r, _ = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("KEXEC=seen", r.stdout)

    def later(self, *steps):
        """What the machine has become at each of wait-install's looks: shell, one per sleep."""
        (self.t / "sleeps").unlink(missing_ok=True)
        exe(self.t / "on-sleep", '#!/bin/sh\necho x >>"$T/sleeps"\ncase $(wc -l <"$T/sleeps" | tr -d " ") in\n'
            + "".join(f"{i}) {s} ;;\n" for i, s in enumerate(steps, 1)) + "esac\n")

    GONE = 'mv "$T/m/192.0.2.54" "$T/gone"'

    def up(self, name="g3.local"):
        """Shell: the installed system is up as NAME."""
        return f'mkdir "$T/m/{name}" && echo {G3} >"$T/m/{name}/serials" && echo g3 >"$T/m/{name}/hostname" && touch "$T/m/{name}/installed"'

    def restick(self):
        """Shell: the stick is up again, in another boot, its /run empty."""
        return 'rm -rf "$T/runbs"; mv "$T/gone" "$T/m/192.0.2.54"; echo 2 >"$T/m/192.0.2.54/boot_id"'

    def started(self):
        return (self.t / "started").exists()

    # bootstrap --kexec
    def test_the_hand_over(self):
        (self.t / "bootnext").touch()
        r, log = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("KEXEC=seen", r.stdout)
        self.assertEqual((self.state(G3) / "bootstrap-bs-test.log").read_text().splitlines()[:2], [f"args: {G3}", "BKO-TEST-KEXEC"])
        self.assertTrue((self.state(G3) / "rescue-gone").exists())
        # The switch, then BootNext, then the script; nothing of the log on the drive, the installer's now.
        what = [ln for ln in log if ln.startswith("switched") or ln.endswith((" efibootmgr", " start"))]
        self.assertEqual(what, ["switched internal", "backotter@192.0.2.54 efibootmgr", "backotter@192.0.2.54 start"])
        self.assertFalse((self.t / "bootnext").exists())
        self.assertIn("deleted a BootNext still pending", r.stderr)
        self.assertIn("Boot0007* CentOS Stream", r.stderr)
        self.assertFalse((self.row / "bs-test.log").exists())
        self.assertEqual((self.state(G3) / "kexec-bs-test").read_text(), f"BOOT=1\nDIR={self.OLD}\n")
        self.assertFalse([ln for ln in log if ln.startswith("root@192.0.2.54")])

    def test_one_remote_call_waits_and_answers(self):
        """The status and the log come in the call that was waiting: no second one in the 3 s."""
        r, log = self.boot()
        after = log[log.index("backotter@192.0.2.54 start") + 1:]
        self.assertEqual(len([ln for ln in after if ln.startswith("backotter@192.0.2.54 bs ")]), 1, after)

    def test_without_a_switch(self):
        conf = self.conf("c.conf", SOURCE_HOST="g3", INTERNAL_SERIAL=G3, BACKUP_LABEL="x")
        r, log = self.go("bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", G3, "--ok", "BKO-TEST-KEXEC", "--kexec",
                         "--", conf=conf)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("switched internal", log)
        self.assertNotIn("BootNext", r.stderr)

    def test_nothing_starts_unless_all_is_ready(self):
        for flag, why in (("switch-fails", "the stick's switch isn't set"), ("efi-fails", "BootNext"), ("efi-keeps", "BootNext")):
            with self.subTest(flag=flag):
                (self.t / "bootnext").touch()
                (self.t / flag).touch()
                r, log = self.boot()
                (self.t / flag).unlink()
                self.assertEqual(r.returncode, 1)
                self.assertIn(why, r.stderr)
                self.assertIn("not started, nothing erased", r.stderr)
                self.assertFalse(self.started())
                self.assertNotIn("backotter@192.0.2.54 start", log)
                r, _ = self.wait()
                self.assertIn("no bootstrap --kexec of bs-test recorded", r.stderr)

    def test_the_script_fails_before_the_kexec(self):
        r, _ = self.boot(FAIL="1")
        self.assertEqual(r.returncode, 1)
        self.assertIn("exited 3", r.stderr)
        self.assertIn("its installer wasn't started", r.stderr)
        self.assertNotIn("KEXEC=", r.stdout)
        self.assertFalse((self.state(G3) / "rescue-gone").exists())
        self.assertTrue((self.row / "bs-test.log").exists())        # the stick is still up: as without --kexec
        r, _ = self.boot(LAST="BKO-TEST-KEXEC-DRY")
        self.assertEqual(r.returncode, 1)
        self.assertIn("its last line isn't BKO-TEST-KEXEC", r.stderr)
        self.assertFalse((self.state(G3) / "rescue-gone").exists())

    def test_the_hand_over_unseen(self):
        r, _ = self.boot(GONE="1")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("KEXEC=unseen", r.stdout)
        self.assertNotIn("KEXEC=seen", r.stdout)
        self.assertIn("wasn't seen", r.stderr)
        self.assertTrue((self.state(G3) / "rescue-gone").exists())
        # Judged by RESULT.
        self.later("", self.up())
        self.results(self.NEW, "BKO-TEST-INSTALL-OK")
        r, _ = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)

    def test_a_lost_connection_is_made_again(self):
        exe(self.t / "on-remote", '#!/bin/sh\ncase $1 in *BS1-LOG-END*) [ -e "$T/cut" ] || { touch "$T/cut"; echo 2 >"$T/m/192.0.2.54/drops"; } ;; esac\n')
        r, log = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("KEXEC=seen", r.stdout)

    def test_half_an_answer_doesnt_count(self):
        (self.t / "cut-reply").touch()
        r, _ = self.boot()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("KEXEC=seen", r.stdout)
        self.assertFalse((self.t / "cut-reply").exists())

    def test_the_limit(self):
        (self.t / "no-start").touch()
        r, _ = self.boot("--limit", "2")
        self.assertEqual(r.returncode, 5)
        self.assertIn("within 2 min", r.stderr)

    def test_usage(self):
        for args in (["bootstrap", "bs-test", "test-bootstrap.sh", "--erase-serial", G3, "--kexec", "--"],     # no --ok
                     ["wait-install"], ["wait-install", "bs-test"], ["wait-install", "bs/x", "--result", "X"],
                     ["wait-install", "bs-test", "--result", "X", "--limit", "0"]):
            with self.subTest(args=args):
                r, log = self.go(*args, conf="g3")
                self.assertEqual((r.returncode, log), (2, []), r.stderr)

    # wait-install
    def test_the_installed_system(self):
        self.handed_over()
        self.later(self.GONE, "", "", self.up())
        self.results(self.NEW, "BKO-TEST-INSTALL-OK")
        r, log = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(r.stdout.splitlines(), [f"INSTALL_DIR=backshot1/bootstrap/bs-test/{self.NEW}", "RESULT=BKO-TEST-INSTALL-OK", "g3"])
        # Again, after an interruption: the same answer, nothing started.
        self.later()
        r, log = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("backotter@192.0.2.54 start", log)

    def test_the_installed_system_at_the_sticks_address(self):
        """One MAC, one DHCP lease: only the sweep finds it, and backotter is refused."""
        self.handed_over()
        (self.t / "arp").write_text("? (192.0.2.54) at e0:51:d8:20:b1:d5 [ether] on eth0\n")
        (self.state(G3) / "rescue-gone").unlink()      # as a killed bootstrap leaves it
        self.later(self.GONE, self.up("192.0.2.54"))
        self.results(self.NEW, "BKO-TEST-INSTALL-OK")
        r, log = self.wait()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("up at 192.0.2.54", r.stderr)

    def test_the_result_decides(self):
        for name, result, says in ((self.NEW, "FAILED-LEAK: the passphrase is in a log", 'RESULT is "FAILED-LEAK: the passphrase'),
                                   (self.NEW, None, "left no RESULT"),
                                   (self.NEW, "BKO-TEST-INSTALL-OK-NOT", "INSTALL-OK-NOT"),
                                   (None, None, "left no new install-* directory")):
            with self.subTest(says=says):
                shutil.rmtree(self.t / "m/g3.local", ignore_errors=True)
                shutil.rmtree(self.row / self.NEW, ignore_errors=True)
                shutil.rmtree(self.t / "gone", ignore_errors=True)
                if not (self.t / "m/192.0.2.54").exists():
                    self.stick("1")
                self.later()
                self.handed_over()
                self.later(self.GONE, self.up())
                if name:
                    self.results(name, result)
                r, _ = self.wait()
                self.assertEqual(r.returncode, 1, r.stdout)
                self.assertIn("the installer didn't pass", r.stderr)
                self.assertIn(says, r.stderr)

    def test_two_new_directories(self):
        self.handed_over()
        self.later(self.GONE, self.up())
        self.results(self.NEW, "BKO-TEST-INSTALL-OK")
        self.results("install-20261214-120000", "BKO-TEST-INSTALL-OK")
        r, _ = self.wait()
        self.assertEqual(r.returncode, 1)
        self.assertIn("2 new directories", r.stderr)

    def test_back_on_the_stick(self):
        for result, says in (("FAILED", 'RESULT is "FAILED"'), (None, "left no new install-* directory"),
                             ("BKO-TEST-INSTALL-OK", "the installer passed")):
            with self.subTest(result=result):
                shutil.rmtree(self.row / self.NEW, ignore_errors=True)
                shutil.rmtree(self.t / "m/192.0.2.54")
                self.stick("1")
                self.later()
                self.handed_over()
                self.later(self.GONE, "", self.restick())
                if result:
                    self.results(self.NEW, result)
                r, log = self.wait()
                self.assertEqual(r.returncode, 1)
                self.assertIn("on its stick", r.stderr)
                self.assertIn(says, r.stderr)
                self.assertFalse((self.state(G3) / "rescue-gone").exists())

    def test_the_kexec_never_happened(self):
        self.handed_over()
        (self.t / "m/g3.local").symlink_to(self.t / "m/192.0.2.54")     # the name reaches the stick too
        r, log = self.wait()
        self.assertEqual(r.returncode, 1)
        self.assertIn("the kexec never happened", r.stderr)
        self.assertNotIn("STILL LOADED", r.stderr)
        # No try as root while the stick answers: its sshd would refuse us.
        self.assertFalse([ln for ln in log if ln.startswith("root@")])
        (self.t / "kexec_loaded").write_text("1\n")
        r, _ = self.wait()
        self.assertIn("STILL LOADED", r.stderr)

    def test_the_script_still_runs(self):
        """An unseen hand-over of a script that had not ended: waited for, up to the limit."""
        self.handed_over()
        (self.t / "runbs/bs-test.exit").unlink()
        (self.t / "runbs/bs-test.pid").write_text(f"{os.getpid()}\n")
        r, _ = self.wait("--limit", "10")
        self.assertEqual(r.returncode, 1)
        self.assertIn("within 10 min", r.stderr)
        (self.t / "runbs/bs-test.exit").write_text("4\n")
        r, _ = self.wait()
        self.assertIn('script ended with "4"', r.stderr)

    def test_nothing_answers(self):
        self.handed_over()
        self.later(self.GONE)
        r, _ = self.wait("--limit", "10")
        self.assertEqual(r.returncode, 1)
        self.assertIn("within 10 min", r.stderr)

    def test_another_machine_isnt_it(self):
        self.handed_over()
        self.later(self.GONE, self.up().replace(G3, X13))
        self.results(self.NEW, "BKO-TEST-INSTALL-OK")
        r, _ = self.wait("--limit", "10")
        self.assertEqual(r.returncode, 1)
        self.assertIn("within 10 min", r.stderr)


# bs1-xcheck, run here against a fake system root (BS1_XCHECK_ROOT) and
# fakes for its commands.
GUID = "8be4df61-93ca-11d2-aa0d-00e098032b8c"
LUKS_UUID = "11111111-2222-4333-8444-555555555555"


def load_option(label):
    return b"\x07\0\0\0" + b"\x01\0\0\0" + b"\x04\0" + (label + "\0").encode("utf-16-le") + b"\x7f\xff\x04\0"


class XCheck(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-xcheck-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        self.d = self.t / "drive/backshot1"
        self.run_ = self.d / "runs" / RUN
        (self.run_ / "baseline").mkdir(parents=True)
        (self.run_ / "restores/20261214-100000").mkdir(parents=True)
        shutil.copy(BS1 / "bs1-xcheck", self.d)
        self.root = self.t / "root"
        self.root.mkdir()
        (self.t / "bin").mkdir()
        self.layout({})
        (self.run_ / "baseline/manifest.tsv").write_text("")

    def layout(self, storage):
        (self.run_ / "layout.json").write_text(json.dumps({"storage": storage}))

    def fake(self, name, text):
        exe(self.t / "bin" / name, "#!/bin/sh\n" + text)

    def go(self, *args):
        r = subprocess.run([sys.executable, "-B", str(self.d / "bs1-xcheck"), RUN, *args], capture_output=True, text=True,
                           timeout=60, env={"PATH": f"{self.t}/bin:/usr/bin:/bin", "BS1_XCHECK_ROOT": str(self.root), "T": str(self.t)})
        res = {}
        for ln in r.stdout.splitlines():
            m = re.match(r"XCHECK (\S+) (PASS|FAIL|NA)(?: (.*))?$", ln)
            if m:
                res[m.group(1)] = (m.group(2), m.group(3) or "")
        return r, res

    def test_unknown_ids(self):
        for args in (["nope"], [], ["--half", "C", "zpool"], ["zpool", "nvram-entry="]):
            r, res = self.go(*args)
            self.assertEqual((r.returncode, res), (2, {}))

    def test_na_where_it_doesnt_apply(self):
        r, res = self.go("luks-uuid", "zpool", "zfs-keystore", "subvols", "default-subvol", "deployments", "raw-volume",
                         "recovery", "zbm-bes", "nixos-gen", "boot-entries-initrd", "ukis", "selinux")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual({k: v[0] for k, v in res.items()}, {k: "NA" for k in res})
        self.assertEqual(len(res), 13)

    def test_luks_uuid(self):
        self.layout({"disks": [{"partitions": [{"content": {"type": "crypto_LUKS", "usage": "crypto", "uuid": LUKS_UUID, "version": "2"}}]}]})
        dev = self.root / f"dev/disk/by-uuid/{LUKS_UUID}"
        dev.parent.mkdir(parents=True)
        dev.write_bytes(b"LUKS\xba\xbe\x00\x02" + b"\0" * 100)
        r, res = self.go("luks-uuid")
        self.assertEqual((r.returncode, res["luks-uuid"][0]), (0, "PASS"), r.stdout)
        dev.write_bytes(b"LUKS\xba\xbe\x00\x01" + b"\0" * 100)
        r, res = self.go("luks-uuid")
        self.assertEqual((r.returncode, res["luks-uuid"][0]), (1, "FAIL"))
        self.assertIn("LUKS1, the source's LUKS2", res["luks-uuid"][1])
        dev.unlink()
        r, res = self.go("luks-uuid")
        self.assertEqual(res["luks-uuid"], ("FAIL", f"{LUKS_UUID}: no device"))

    def plan(self, text):
        (self.run_ / "restores/20261214-100000/plan.txt").write_text(text)

    def test_plan_fresh_and_rlm(self):
        head = "# bko-holt load plan\n\n"
        fresh = head + "# ---- partition ----\n# vda -> /dev/sdq: clear\nwipefs --all /dev/sdq\n# ---- format ----\nmkfs.ext4 /dev/sdq2\n"
        rlm = head + ("# ---- partition ----\nudevadm settle\n# volume group rlm deactivated (rlm-root)\n"
                      "vgchange --devicesfile '' --devices /dev/sdq3 --activate n rlm\nudevadm settle\nwipefs --all /dev/sdq\n")
        other = rlm.replace(" rlm\n", " vg0\n")
        done = head + "# ---- partition: done already\n# ---- format ----\n"
        for text, half, want in ((fresh, "B", ("PASS", "PASS")), (rlm, "B", ("FAIL", "PASS")), (other, "B", ("FAIL", "FAIL")),
                                 (done, "B", ("FAIL", "FAIL")), (other, "A", ("NA", "NA")), (other, "R", ("NA", "NA")),
                                 (fresh, None, ("PASS", "PASS"))):
            with self.subTest(text=text, half=half):
                self.plan(text)
                _, res = self.go(*(["--half", half] if half else []), "plan-fresh", "plan-rlm")
                self.assertEqual((res["plan-fresh"][0], res["plan-rlm"][0]), want, res)

    def test_the_newest_attempt(self):
        (self.run_ / "restores/20261214-090000").mkdir()
        (self.run_ / "restores/20261214-090000/plan.txt").write_text("# ---- partition: done already\n")
        self.plan("# ---- partition ----\nwipefs --all /dev/sdq\n")
        _, res = self.go("plan-fresh")
        self.assertEqual(res["plan-fresh"][0], "PASS")

    def test_nvram_entry(self):
        v = self.root / "sys/firmware/efi/efivars"
        v.mkdir(parents=True)
        (v / f"Boot0003-{GUID}").write_bytes(load_option("Alpine Linux"))
        (v / f"Boot0004-{GUID}").write_bytes(load_option("Puppy Linux - Grub2"))
        (v / f"BootOrder-{GUID}").write_bytes(b"\x07\0\0\0\x03\0")
        r, res = self.go("nvram-entry=Alpine Linux", "nvram-entry=Puppy Linux - Grub2", "nvram-entry=Debian")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(res["nvram-entry=Alpine%20Linux"][0], "PASS")
        self.assertEqual(res["nvram-entry=Puppy%20Linux%20-%20Grub2"][0], "PASS")
        self.assertEqual(res["nvram-entry=Debian"][0], "FAIL")
        # The id one word, as bs1-all's reader splits it.
        self.assertIn("XCHECK nvram-entry=Alpine%20Linux PASS Boot0003", r.stdout)

    def esp(self):
        e = self.root / "boot/efi"
        (e / "loader/entries").mkdir(parents=True)
        (e / "EFI/nixos").mkdir(parents=True)
        return e

    def test_nixos_gen_and_initrds(self):
        e = self.esp()
        for n in (1, 2):
            (e / f"loader/entries/nixos-generation-{n}.conf").write_text(
                f"title NixOS\nlinux /EFI/nixos/k{n}.efi\ninitrd /EFI/nixos/i{n}.efi\n")
            (e / f"EFI/nixos/k{n}.efi").touch()
            (e / f"EFI/nixos/i{n}.efi").touch()
        r, res = self.go("nixos-gen", "boot-entries-initrd")
        self.assertEqual(r.returncode, 0, r.stdout)
        (e / "EFI/nixos/i1.efi").unlink()
        r, res = self.go("nixos-gen", "boot-entries-initrd")
        self.assertEqual((res["nixos-gen"][0], res["boot-entries-initrd"][0]), ("FAIL", "FAIL"))
        self.assertIn("nixos-generation-1.conf: /EFI/nixos/i1.efi", res["nixos-gen"][1])

    def test_ukis(self):
        e = self.esp()
        (e / "EFI/Linux").mkdir()
        (e / "EFI/Linux/arch-linux.efi").touch()
        self.fake("bootctl", 'case "$1" in list) echo "  source: /efi/EFI/Linux/arch-linux.efi" ;; *) exit 1 ;; esac\n')
        _, res = self.go("ukis")
        self.assertEqual(res["ukis"][0], "PASS")
        (e / "EFI/Linux/arch-linux-fallback.efi").touch()
        _, res = self.go("ukis")
        self.assertEqual(res["ukis"][0], "FAIL")
        self.assertIn("arch-linux-fallback.efi", res["ukis"][1])

    def test_efibootmgr_and_ro_root(self):
        self.fake("findmnt", 'echo "ro,relatime"\n')
        # No efibootmgr: the fakes alone on the PATH that bs1-xcheck makes
        # itself, system directories and all, since this host may have one.
        x, at = self.d / "bs1-xcheck", "\n# Tests only: the running system's root"
        text = x.read_text()
        self.assertEqual(text.count(at), 1)
        x.write_text(text.replace(at, f"\nos.environ['PATH'] = {str(self.t / 'bin')!r}{at}"))
        r, res = self.go("efibootmgr", "ro-root")
        self.assertEqual((res["efibootmgr"][0], res["ro-root"][0]), ("FAIL", "PASS"))
        x.write_text(text)
        self.fake("efibootmgr", "exit 0\n")
        self.fake("findmnt", 'echo "rw,relatime"\n')
        r, res = self.go("efibootmgr", "ro-root")
        self.assertEqual((res["efibootmgr"][0], res["ro-root"][0]), ("PASS", "FAIL"))

    def test_zpool(self):
        self.layout({"zfs": {"tools": {"imported_pools": [{"name": "zpcachyos"}]}}})
        self.fake("zpool", 'case "$1" in status) echo "all pools are healthy" ;; list) cat "$T/pools" ;; esac\n')
        (self.t / "pools").write_text("zpcachyos\n")
        _, res = self.go("zpool")
        self.assertEqual(res["zpool"][0], "PASS")
        (self.t / "pools").write_text("rpool_bko\n")
        _, res = self.go("zpool")
        self.assertEqual(res["zpool"][0], "FAIL")
        self.assertIn("rpool_bko", res["zpool"][1])

    def test_zfs_keystore(self):
        self.layout({"zfs": {"tools": {"datasets": [
            {"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm", "encryptionroot": "rpool"},
            {"name": "rpool/ROOT/ubuntu", "type": "filesystem", "encryption": "aes-256-gcm", "encryptionroot": "rpool"},
            {"name": "rpool/keystore", "type": "volume", "encryption": "off", "encryptionroot": None}]}}})
        self.fake("zfs", 'cat "$T/zfs"\n')
        (self.t / "zfs").write_text("rpool\tfilesystem\trpool\nrpool/ROOT/ubuntu\tfilesystem\trpool\nrpool/keystore\tvolume\t-\n")
        _, res = self.go("zfs-keystore")
        self.assertEqual(res["zfs-keystore"][0], "PASS", res)
        (self.t / "zfs").write_text("rpool\tfilesystem\trpool\nrpool/ROOT/ubuntu\tfilesystem\trpool/ROOT\n")
        _, res = self.go("zfs-keystore")
        self.assertEqual(res["zfs-keystore"][0], "FAIL")
        self.assertIn("no keystore zvol rpool/keystore", res["zfs-keystore"][1])

    def test_subvols_and_default(self):
        self.layout({"btrfs": [{"uuid": "u1", "default_subvolume": {"id": 266, "path": "@/.snapshots/1/snapshot"},
                                "subvolumes": [{"path": "<FS_TREE>/@"}, {"path": "<FS_TREE>/@home"}, {"path": "@/.snapshots/1/snapshot"}]}]})
        self.fake("findmnt", 'echo /\n')
        self.fake("btrfs", 'case "$2" in list) cat "$T/subvols" ;; get-default) cat "$T/default" ;; esac\n')
        (self.t / "subvols").write_text("ID 256 gen 1 top level 5 path <FS_TREE>/@\nID 257 gen 1 top level 5 path <FS_TREE>/@home\n")
        (self.t / "default").write_text("ID 270 gen 9 top level 269 path @/.snapshots/1/snapshot\n")
        _, res = self.go("subvols", "default-subvol")
        self.assertEqual((res["subvols"][0], res["default-subvol"][0]), ("PASS", "PASS"), res)
        (self.t / "subvols").write_text("ID 256 gen 1 top level 5 path <FS_TREE>/@\n")
        (self.t / "default").write_text("ID 5 (FS_TREE)\n")
        _, res = self.go("subvols", "default-subvol")
        self.assertEqual((res["subvols"][0], res["default-subvol"][0]), ("FAIL", "FAIL"), res)
        self.assertIn("no @home", res["subvols"][1])

    def test_selinux(self):
        (self.root / "etc/selinux").mkdir(parents=True)
        (self.root / "etc/selinux/config").write_text("SELINUX=enforcing\nSELINUXTYPE=targeted\n")
        (self.root / "sys/fs/selinux").mkdir(parents=True)
        (self.root / "sys/fs/selinux/enforce").write_text("1")
        self.fake("ausearch", "exit 1\n")      # not this host's own audit log
        self.fake("journalctl", 'cat "$T/journal"\n')
        (self.t / "journal").write_text("kernel: something\n")
        _, res = self.go("selinux")
        self.assertEqual(res["selinux"][0], "PASS", res)
        (self.t / "journal").write_text('audit: type=1400 avc:  denied  { read } for pid=1 comm="x"\n')
        _, res = self.go("selinux")
        self.assertEqual(res["selinux"][0], "FAIL")
        (self.t / "journal").write_text("")
        (self.root / "sys/fs/selinux/enforce").write_text("0")
        _, res = self.go("selinux")
        self.assertEqual(res["selinux"], ("FAIL", "SELinux is permissive, /etc/selinux/config says enforcing"))

    def test_selinux_ultramarines_own_denials(self):
        """The two its image has at every boot pass there alone, and hide no other."""
        (self.root / "etc/selinux").mkdir(parents=True)
        (self.root / "etc/selinux/config").write_text("SELINUX=enforcing\n")
        (self.root / "sys/fs/selinux").mkdir(parents=True)
        (self.root / "sys/fs/selinux/enforce").write_text("1")
        self.fake("ausearch", 'cat "$T/audit"\n')
        ctx = "scontext=system_u:system_r:init_t:s0 tcontext=system_u:system_r:udev_t:s0-s0:c0.c1023"
        head = "type=AVC msg=audit(1798305547.972:74): avc:  denied  "
        nnp = head + '{ nnp_transition } for  pid=2131 comm="(udevadm)" ' + ctx + " tclass=process2 permissive=0\n"
        con = head + ('{ connectto } for  pid=2131 comm="udevadm" path="/run/udev/io.systemd.Udev" ' + ctx
                      + " tclass=unix_stream_socket permissive=0\n")

        def verdict(os_id, text):
            (self.root / "etc/os-release").write_text(f'NAME="x"\nID={os_id}\nVERSION_ID=45\n')
            (self.t / "audit").write_text("----\ntime->Sat Dec 26 18:19:07 2026\n" + text)
            return self.go("selinux")[1]["selinux"]

        self.assertEqual(verdict("ultramarine", nnp + con)[0], "PASS")
        self.assertIn("2 of the OS's own", verdict("ultramarine", nnp + con)[1])
        self.assertEqual(verdict("fedora", nnp + con)[0], "FAIL")
        for bad in (nnp.replace("(udevadm)", "(sshd)"), con.replace("io.systemd.Udev", "other"),
                    con.replace("udev_t", "unconfined_t"), nnp.replace("nnp_transition", "nosuid_transition"),
                    nnp.replace("init_t", "unlabeled_t"),
                    head + '{ read } for  pid=1 comm="x" ' + ctx + " tclass=file permissive=0\n"):
            got = verdict("ultramarine", nnp + con + bad)
            self.assertEqual(got[0], "FAIL", bad)
            self.assertTrue(got[1].startswith("1 AVC denials"), got)

    def test_selinux_bazzites_own_denial(self):
        """tuned's chcon passes on Bazzite alone, and hides no other."""
        (self.root / "etc/selinux").mkdir(parents=True)
        (self.root / "etc/selinux/config").write_text("SELINUX=enforcing\n")
        (self.root / "sys/fs/selinux").mkdir(parents=True)
        (self.root / "sys/fs/selinux/enforce").write_text("1")
        self.fake("ausearch", 'cat "$T/audit"\n')
        own = ('type=AVC msg=audit(1798772918.683:202): avc:  denied  { mac_admin } for  pid=1331 comm="chcon" capability=33  '
               "scontext=system_u:system_r:tuned_t:s0 tcontext=system_u:system_r:tuned_t:s0 tclass=capability2 permissive=0\n")

        def verdict(os_id, text):
            (self.root / "etc/os-release").write_text(f'NAME="x"\nID={os_id}\nVERSION_ID=44\n')
            (self.t / "audit").write_text("----\ntime->Fri Jan  1 03:08:38 2027\n" + text)
            return self.go("selinux")[1]["selinux"]

        got = verdict("bazzite", own * 2)
        self.assertEqual(got[0], "PASS", got)
        self.assertIn("2 of the OS's own", got[1])
        for other in ("fedora", "ultramarine"):
            self.assertEqual(verdict(other, own * 2)[0], "FAIL", other)
        for bad in (own.replace('"chcon"', '"cp"'), own.replace("mac_admin", "mac_override"), own.replace("capability=33", "capability=32"),
                    own.replace("scontext=system_u:system_r:tuned_t", "scontext=system_u:system_r:init_t"),
                    own.replace("tcontext=system_u:system_r:tuned_t", "tcontext=system_u:object_r:unlabeled_t"),
                    own.replace("tclass=capability2", "tclass=file")):
            got = verdict("bazzite", own * 2 + bad)
            self.assertEqual(got[0], "FAIL", bad)
            self.assertTrue(got[1].startswith("1 AVC denials"), got)

    def test_snapper(self):
        (self.run_ / "baseline/manifest.tsv").write_text(
            ".snapshots\t0o40750\t0\t0\t0\t0\t-\t-\n.snapshots/1/info.xml\t0o100640\t0\t0\t1\t1\tab\t-\t-\t-\n"
            ".snapshots/2/info.xml\t0o100640\t0\t0\t1\t1\tab\t-\t-\t-\n")
        self.fake("snapper", 'cat "$T/snaps"\n')
        (self.t / "snaps").write_text(" # | Type   | Pre # | Date\n---+--------+-------+-----\n0  | single |       |\n"
                                      "1* | single |       | x\n2  | pre    |       | y\n3  | post   | 2     | z\n")
        _, res = self.go("snapper")
        self.assertEqual(res["snapper"][0], "PASS", res)
        (self.t / "snaps").write_text("0  | single |  |\n1* | single |  | x\n")
        _, res = self.go("snapper")
        self.assertEqual(res["snapper"][0], "FAIL")
        self.assertIn("2 aren't there", res["snapper"][1])

    def test_zbm_bes(self):
        self.layout({"zfs": {"tools": {"datasets": [
            {"name": "zroot/ROOT/void", "type": "filesystem", "mountpoint": "/"},
            {"name": "zroot/ROOT/void-old", "type": "filesystem", "mountpoint": "/"},
            {"name": "zroot/home", "type": "filesystem", "mountpoint": "/home"}]}}})
        hostid = b"\x01\x02\x03\x04"
        (self.root / "etc").mkdir()
        (self.root / "etc/hostid").write_bytes(hostid)
        (self.run_ / "baseline/manifest.tsv").write_text(
            f"etc/hostid\t0o100644\t0\t0\t4\t1\t{hashlib.sha256(hostid).hexdigest()}\t-\t-\t-\n")
        self.fake("zfs", 'cat "$T/zfs"\n')
        (self.t / "zfs").write_text("zroot\nzroot/ROOT\nzroot/ROOT/void\nzroot/ROOT/void-old\nzroot/home\n")
        _, res = self.go("zbm-bes")
        self.assertEqual(res["zbm-bes"][0], "PASS", res)
        (self.root / "etc/hostid").write_bytes(b"\0\0\0\0")
        (self.t / "zfs").write_text("zroot\nzroot/ROOT/void\n")
        _, res = self.go("zbm-bes")
        self.assertEqual(res["zbm-bes"][0], "FAIL")
        self.assertIn("no boot environment zroot/ROOT/void-old", res["zbm-bes"][1])
        self.assertIn("/etc/hostid's SHA-256", res["zbm-bes"][1])

    def test_no_such_run(self):
        shutil.rmtree(self.run_)
        r, res = self.go("zpool")
        self.assertEqual((r.returncode, res), (1, {}))


if __name__ == "__main__":
    unittest.main()
