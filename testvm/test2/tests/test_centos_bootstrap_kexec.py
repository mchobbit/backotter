"""centos-bootstrap-qemu.sh's BS1_KEXEC (docs/design/centos.md, "The driver's
rehearsal"): BackShot1's real driver against the rehearsal's VM.

Here without a VM: the script's own functions run the real `backshot1` of
this tree in the world drv_setup makes for it, behind its ssh wrapper
test_bs1_steps's fake ssh, whose machine 127.0.0.1 is first the stick, then
the installed system, then the stick again.  So what each check looks for is
what the driver says.  And the row's arguments against bs1-all's own dry run,
QEMU's command line, its events from a fake QMP, and the refusals."""

import json
import os
import re
import shlex
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_bs1_steps as S  # noqa: E402  (its root guard, Case and fakes)
import shtools  # noqa: E402

# centos-bootstrap-qemu.sh is bash 4.4's (mapfile, an array element's +=), as
# the farm's hosts have it; the Mac's /bin/bash is 3.2.
BASH44 = shtools.bash(4, 4)
BASH = BASH44 or shutil.which("bash")
NEW_BASH = unittest.skipUnless(BASH44, "centos-bootstrap-qemu.sh needs bash 4.4 or newer (on a Mac, Homebrew's bash)")
REALWORLD = HERE.parents[1] / "realworld"
QEMU = REALWORLD / "centos-bootstrap-qemu.sh"
BS1ALL = REALWORLD / "backshot1/bs1-all/bs1-all"
QTEXT = QEMU.read_text()
ISO = "CentOS-Stream-10-20261207.0-x86_64-dvd1.iso"
SERIAL, OLD, NEW = "BKOCENTEST", "install-20200101-000000", "install-20261214-112035"
exe = S.exe


def between(a, b):
    i = QTEXT.index(a)
    return QTEXT[i:QTEXT.index(b, i)]


def function(name):
    return re.search(rf"^{name}\(\) \{{(?: [^\n]*\}}$|.*?^\}}$)", QTEXT, re.M | re.S).group(0) + "\n"


ROW_SH = between("# BS1_KEXEC: BackShot1All's row, run by", "# KEEP_SCREEN_ON, checked by centos-bootstrap.sh's own rule")
DRIVER_SH = between("# --- BS1_KEXEC: BackShot1's driver", "trap 'typer_stop; drv_stop;")
EFIBOOTMGR = r"""#!/bin/sh
case "$*" in
"") echo "BootCurrent: 0002"; [ ! -e "$T/bootnext" ] || echo "BootNext: $(cat "$T/bootnext")"; echo "BootOrder: 0000,0001,0002"
    echo 'Boot0002* UEFI QEMU QEMU USB HARDDRIVE  PciRoot(0x0)' ;;
"-q -n 0002") echo 0002 >"$T/bootnext" ;;
"-q -N") rm "$T/bootnext" ;;
*) exit 2 ;;
esac
"""
# Before the fake ssh: -F is drv_setup's wrapper's; the stick takes no root.
STICK = """[ "$1" = -F ] || exit 98
shift 2
case " $* " in *" root@127.0.0.1 "*) [ ! -d "$T/m/127.0.0.1" ] || [ -e "$T/m/127.0.0.1/installed" ] || { echo "root@127.0.0.1: Permission denied" >&2; exit 255; } ;; esac
"""
NVRAM = """BootCurrent: 0005
BootOrder: 0005,0000,0001,0002
Boot0002* UEFI QEMU QEMU USB HARDDRIVE\tPciRoot(0x0)
Boot0005* CentOS Stream\tHD(1,GPT,0f1e2d3c)/\\EFI\\centos\\shimx64.efi
"""


class Driver(S.Case):
    def setUp(self):
        super().setUp()
        self.w = self.t / "w"
        self.k = self.w / "keys"
        self.k.mkdir(parents=True)
        for n in ("id_ed25519", "ssh_host_ed25519_key"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(self.k / n)], check=True)
        (self.k / "disk-passphrase").write_text("abc123def456ghi789jkl012")
        exe(self.repo / "testvm/realworld/centos-bootstrap.sh",
            '#!/bin/bash\necho "args: $*"\n[ ! -e "$T/script-fails" ] || exit 3\necho BKO-CENTOS-KEXEC\n')
        exe(self.t / "drivebin/efibootmgr", EFIBOOTMGR)
        exe(self.t / "drivebin/sleep", "#!/bin/sh\nexit 0\n")
        exe(self.t / "bin/date", '#!/bin/sh\necho x >>"$T/looks"; echo $(($(wc -l <"$T/looks") * 20))\n')
        # drv_setup's env -i leaves the fakes no T.
        (self.t / "wbin").mkdir()
        for f in ("ssh", "sleep", "date", "lsblk"):
            exe(self.t / "wbin" / f, f"#!/bin/sh\nexport T={self.t} SLEEP={shutil.which('sleep')}\n"
                + (STICK if f == "ssh" else "") + f'exec {self.t}/bin/{f} "$@"\n')
        self.row = self.drive / "bootstrap/bs-centos"
        self.row.mkdir(parents=True)
        for d in (self.row, self.t / "isos"):
            d.mkdir(exist_ok=True)
            (d / ISO).write_text("ISO")
        self.machine("127.0.0.1", SERIAL)
        (self.t / "m/127.0.0.1/boot_id").write_text("1\n")
        self.result("BKO-CENTOS-INSTALL-OK")

    def result(self, text):
        """What the installer will leave on the drive."""
        (self.t / "result").write_text(text + "\n")

    M = '"$T/m/127.0.0.1"'
    KEXEC = f'mv {M} "$T/gone"; echo "INFO anaconda" >"$T/w/anaconda-rescue.log"'
    RESET = 'echo "1765700000 RESET guest guest-reset" >>"$T/w/resets-rescue.log"; "$SLEEP" 1'
    UP = (f'mkdir -p "$T/drive/backshot1/bootstrap/bs-centos/{NEW}" {M}; cp "$T/result" "$T/drive/backshot1/bootstrap/bs-centos/{NEW}/RESULT"; '
          f'echo {SERIAL} >{M}/serials; printf "centest\\nCentOS Stream 10 (Coughlan)\\n" >{M}/hostname; touch {M}/installed')

    def later(self, *steps):
        """The machine at each of the driver's sleeps past the hand-over."""
        exe(self.t / "on-sleep", '#!/bin/sh\n[ -e "$T/w/driver/state/kexec-bs-centos" ] || exit 0\necho x >>"$T/sleeps"\n'
            'case $(wc -l <"$T/sleeps" | tr -d " ") in\n' + "".join(f"{i}) {s} ;;\n" for i, s in enumerate(steps, 1)) + "esac\n")

    def script(self, body, **env):
        """BODY after the script's driver part, with a VM that is a sleep."""
        text = f"""set -euo pipefail
export T={self.t}
HERE={self.repo}/testvm/realworld W={self.w} K={self.k} PASS={self.k}/disk-passphrase PORT=2994
SERIAL={SERIAL} HOST=centest BIG=mybig512 B={self.t}/drive P=x GUEST_OUT= ISO={self.t}/isos/{ISO} INSTALL_TIMEOUT=${{INSTALL_TIMEOUT:-60}}
fails=() qemu_pid= off_clean=0
die() {{ echo "die: $*" >&2; exit 1; }}
sleep() {{ command sleep 0.1; }}
typer() {{ echo "typer $*" >>"$T/typed"; }}
typer_stop() {{ :; }}
shots() {{ :; }}
shots_stop() {{ :; }}
shot() {{ :; }}
no_ssh() {{ echo "evidence of $1"; }}
on() {{
    case $* in
    *kexec_loaded*) return 0 ;;
    "root efibootmgr -v") cat "$T/nvram" ;;
    *poweroff*) kill "$qemu_pid" ;;
    backotter*) PATH=$T/drivebin:$PATH bash -c "$2" ;;
    *) echo "on: $*" >&2; return 9 ;;
    esac
}}
vm() {{
    command sleep 300 &
    qemu_pid=$!
    [[ $2 == stick ]] || return 0
    rm -rf "$T/m/127.0.0.1"
    mv "$T/gone" "$T/m/127.0.0.1"
    echo 2 >"$T/m/127.0.0.1/boot_id"
    rm -rf "$T/runbs"
}}
{function("check")}{function("vm_kill")}{function("vm_off")}{ROW_SH}{DRIVER_SH}
trap 'drv_stop; vm_kill' EXIT
PATH=$T/wbin:$PATH drv_setup
vm rescue kexec
echo watching >"$W/resets-rescue.log"
echo vars >"$W/vars.fd"
{body}
echo "failed: ${{#fails[@]}}"
"""
        (self.t / "nvram").write_text(NVRAM)
        r = subprocess.run([BASH, "-c", text], capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL,
                           env={**os.environ, "BS1_KEXEC": "1", "BS1_HOST": "g3.local", "BS1_STATE": "/nonexistent", "BS1_CONF": "g3",
                                "BS1_KEYS": "/nonexistent", "BS1_LOCK_DIR": "/nonexistent",
                                # Were they read, they would say so (the driver's world has its own).
                                "FARM_CLAIM_HOST": "nowhere.invalid", "TESTBED_CLAIM_DIR": "/nonexistent", **env})
        return r

    ALL = ("drv_refusals\n((${#fails[@]})) || drv_install\n((${#fails[@]})) || drv_after\nvm_kill\n"
           "((${#fails[@]})) || drv_stick\nvm_kill\ndrv_clean")

    @NEW_BASH
    def test_the_whole_part(self):
        self.later(self.KEXEC, "", self.RESET, self.UP)
        r = self.script(self.ALL)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotIn("FAIL", r.stdout)
        self.assertTrue(r.stdout.endswith("failed: 0\n"), r.stdout + r.stderr)
        self.assertGreaterEqual(r.stdout.count("  ok    "), 25)
        # Typed once the installer had restarted the VM, not before.
        self.assertEqual((self.t / "typed").read_text(), "typer rescue 30 45 60 80 100 130 160 200 240\n")
        logs = sorted(p.name for p in (self.w / "driver/logs/bs-centos").iterdir())
        self.assertEqual(logs, ["01-wait-install.log", "02-bootstrap.log", "03-bootstrap.log", "04-wait-install.log", "05-wait-install.log",
                                "06-wait-install.log", "07-bootstrap.log", "08-wait-install.log"])
        self.assertEqual((self.w / "vars.fd").read_text(), "vars\n")
        # The script had the row's arguments, filled in, and no installer sshd.
        args = (self.w / "bootstrap.log").read_text().splitlines()[0]
        self.assertEqual(args, f"args: --keep-screen-on HDMI-A-1,HDMI-A-2 {SERIAL} {self.row}/{ISO} {self.drive}/keys centest")
        calls = set((self.w / "driver/ssh-calls.log").read_text().splitlines())
        self.assertEqual(calls, {"root@127.0.0.1", "backotter@127.0.0.1"})

    @NEW_BASH
    def test_a_failed_install(self):
        self.result("FAILED")
        self.later(self.KEXEC, self.RESET, self.UP)
        r = self.script(self.ALL)
        self.assertIn("  FAIL  wait-install passes: exit 1", r.stdout)
        self.assertIn('its RESULT is "FAILED"', r.stdout)
        self.assertIn("evidence of rescue", r.stdout)
        self.assertNotIn("== stick", r.stdout)
        self.assertIn("failed: 1", r.stdout)

    @NEW_BASH
    def test_the_script_fails(self):
        (self.t / "script-fails").touch()
        self.later()
        r = self.script(self.ALL)
        self.assertIn("  FAIL  bootstrap --kexec exits 0", r.stdout)
        self.assertIn("evidence of rescue", r.stdout)
        self.assertNotIn("the installer: waiting", r.stdout)

    @NEW_BASH
    def test_an_installer_that_never_restarts_is_bounded(self):
        self.later(self.KEXEC, *["\"$SLEEP\" 1"] * 60)
        r = self.script(self.ALL + '\necho "driver: ${drv_pid:-gone}"', INSTALL_TIMEOUT="3")
        self.assertIn("  FAIL  wait-install passes: exit none: the installer hasn't restarted the VM within 3 s", r.stdout)
        self.assertIn("  FAIL  the installer ran after the kexec", r.stdout)
        self.assertIn("driver: gone", r.stdout)
        self.assertFalse((self.t / "typed").exists())

    @NEW_BASH
    def test_the_drivers_world(self):
        """Nothing of the caller's BS1_*, and no machine but the VM."""
        r = self.script('printf "%s\\n" "${DRV_ENV[@]}"; for x in root@g3.local backotter@192.168.68.54 m@chopin.local "-p 22 root@127.0.0.1"; do\n'
                        'env -i "${DRV_ENV[@]}" ssh -o BatchMode=yes -i /k $x true </dev/null || echo "rc=$?"; done\n'
                        'env -i "${DRV_ENV[@]}" ping -c 1 192.168.68.1 || echo "ping=$?"; env -i "${DRV_ENV[@]}" scp a b:c || echo "scp=$?"')
        self.assertEqual(r.returncode, 0, r.stderr)
        env = dict(x.split("=", 1) for x in r.stdout.splitlines() if x.startswith(("BS1_", "HOME=", "TMPDIR=", "FARM_CLAIM_", "TESTBED_CLAIM_")))
        # The testbed's claim is in the run's directory, never on Chopin.
        self.assertEqual((env.pop("FARM_CLAIM_HOST"), env.pop("FARM_CLAIM_ID")), ("local", "qemu"))
        self.assertEqual((env.pop("BS1_HOST"), env.pop("BS1_PREFIX"), env.pop("BS1_HOSTS_JSON"), env.pop("BS1_RESTORE_LIMIT")),
                         ("127.0.0.1", "127.0.0", "/dev/null", "90"))
        self.assertEqual(set(env), {"BS1_KEYS", "BS1_STATE", "BS1_LOCK_DIR", "BS1_RUNS_DIR", "HOME", "TMPDIR", "TESTBED_CLAIM_DIR"})
        for k, v in env.items():
            self.assertTrue(v.startswith(f"{self.w}/driver/"), (k, v))
        self.assertEqual((r.stdout.count("rc=255"), r.stdout.count("ping=1"), r.stdout.count("scp=255")), (4, 1, 1), r.stdout)
        self.assertEqual(r.stderr.count("isn't this run's VM: refused"), 4, r.stderr)
        conf = (self.w / "driver/centest.conf").read_text()
        self.assertNotIn("\nSTICK_SWITCH", conf)
        for line in (f"INTERNAL_SERIAL={SERIAL}", "BACKUP_LABEL=mybig512", "BACKUP_FSTYPE=xfs", "SOURCE_HOST=centest"):
            self.assertIn(line + "\n", conf)
        # The real ssh reads the config: the port for the VM, a dead end else.
        for host, want in (("127.0.0.1", "port 2994"), ("g3.local", "proxycommand false")):
            g = subprocess.run(["ssh", "-F", str(self.w / "driver/ssh_config"), "-G", host], capture_output=True, text=True, timeout=20)
            self.assertIn(want + "\n", g.stdout, g.stderr)

    def test_a_serial_of_a_real_testbed_is_not_here(self):
        for f in ("g3.conf", "x13.conf", "a100.conf", "a100-bsd.conf", "x13-bsd.conf"):
            self.assertNotIn(SERIAL, (REALWORLD / "backshot1" / f).read_text())

    def test_nvram_and_result(self):
        def ok(fn, text, log=False):
            (self.t / "f").write_text(text)
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nROW=bs-centos OLD_INSTALL={OLD} MARKS=(A OK) drv_log={self.t}/f\n"
                                + function(fn) + f"{fn} {self.t}/f"], capture_output=True, text=True, timeout=20)
            self.assertEqual(r.stderr, "")
            return r.returncode == 0
        self.assertTrue(ok("nvram_ok", NVRAM))
        self.assertFalse(ok("nvram_ok", NVRAM.replace("BootCurrent: 0005", "BootCurrent: 0002")))
        self.assertFalse(ok("nvram_ok", NVRAM.replace("BootOrder: 0005,", "BootOrder: 0002,0005,")))
        self.assertFalse(ok("nvram_ok", "BootNext: 0002\n" + NVRAM))
        self.assertFalse(ok("nvram_ok", NVRAM.replace("shimx64", "grubx64")))
        self.assertFalse(ok("nvram_ok", ""))
        good = f"INSTALL_DIR=backshot1/bootstrap/bs-centos/{NEW}\nRESULT=OK\n"
        self.assertTrue(ok("new_result", good))
        for bad in (good.replace(NEW, OLD), good.replace("RESULT=OK", "RESULT=FAILED"), good + good, "RESULT=OK\n"):
            self.assertFalse(ok("new_result", bad), bad)


class Script(unittest.TestCase):
    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="centos-kexec-"))
        self.addCleanup(shutil.rmtree, self.t, True)

    @NEW_BASH
    def test_the_rows_arguments_are_bs1_alls(self):
        # bs-centos waits for the laptop that replaces g3 for typed rows, and dry-run skips a waiting row: so a copy
        # of the committed rows.json where it doesn't wait.
        doc = json.loads((BS1ALL.parent / "rows.json").read_text())
        for r in doc["rows"]:
            if r["id"] == "bs-centos":
                r.pop("waiting", None)
        rows = self.t / "rows.json"
        rows.write_text(json.dumps(doc))
        # And g3 as when it is in use, whether it is out of use today or not.
        confs = self.t / "confs"
        confs.mkdir()
        (confs / "g3.conf").write_text(re.sub(r"(?m)^TESTBED_READY=.*$", "TESTBED_READY=yes", (REALWORLD / "backshot1" / "g3.conf").read_text()))
        out = subprocess.run([sys.executable, "-B", str(BS1ALL), "dry-run", "--rows", str(rows), "--lanes", "g3", "--only", "bs-centos"],
                             capture_output=True, text=True, timeout=60, env={**os.environ, "BS1ALL_HOME": str(self.t / "home"), "BS1ALL_RESOLVE": "*",
                                                                            "BS1ALL_CONF_DIR": str(confs)}).stdout
        theirs = {}
        for step in ("bootstrap", "wait-install"):
            line = re.search(rf"^ *I\.{step}: (.*?)(?:   # .*)?$", out, re.M).group(1)
            line = line.replace("<HOST>:/bkoscratch/rebuild-inputs/centos10/", "/isos/")
            words = shlex.split(line.replace("<", "'<'").replace(">", "'>'"))
            theirs[step] = words[words.index(step) + 1:]
        r = subprocess.run([BASH, "-c", "set -euo pipefail\ndie() { exit 1; }\nGUEST_OUT= KEEP_SCREEN_ON= BS1_KEXEC=1 B=/b "
                            f"HERE={REALWORLD} SERIAL=TTSMA259LX00914 ISO=/isos/{ISO}\n{ROW_SH}\n"
                            'printf "%s\\n" "${BOOT_ARGS[@]}"; echo ==; printf "%s\\n" "${WAIT_ARGS[@]}"; echo "== $P $KEEP_SCREEN_ON ${MARKS[*]}"'],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        boot, wait, rest = r.stdout.split("==")
        self.assertEqual(boot.split(), theirs["bootstrap"])
        self.assertEqual(wait.split(), theirs["wait-install"])
        self.assertEqual(rest.split(), ["/b/backshot1/bootstrap/bs-centos", "HDMI-A-1,HDMI-A-2", "BKO-CENTOS-KEXEC", "BKO-CENTOS-INSTALL-OK"])

    @NEW_BASH
    def test_refusals_before_anything_is_made(self):
        iso = f"/nonexistent/{ISO}"
        for env, iso, want in (({"BS1_KEXEC": "yes"}, iso, "BS1_KEXEC=yes: 1 or only"),
                               ({"BS1_KEXEC": "1", "GUEST_OUT": str(self.t / "centos")}, iso, "BS1_KEXEC isn't for GUEST_OUT"),
                               ({"BS1_KEXEC": "1", "KEEP_SCREEN_ON": "HDMI-A-1"}, iso, 'it is the row\'s, "HDMI-A-1,HDMI-A-2"'),
                               ({"BS1_KEXEC": "1"}, "/nonexistent/other.iso", "can't read bs-centos")):
            r = subprocess.run([BASH, str(QEMU), "/nonexistent.img", iso, str(self.t / "w")], capture_output=True, text=True, timeout=30,
                               env={**os.environ, **env})
            self.assertEqual(r.returncode, 1, env)
            self.assertIn(want, r.stderr)
            self.assertFalse((self.t / "w").exists())

    def qemu(self, *args):
        exe(self.t / "qemu-system-x86_64", f"#!/bin/sh\nprintf '%s\\n' \"$@\" >{self.t}/argv\n")
        r = subprocess.run([BASH, "-c", "set -euo pipefail\nW=/w OVMF=/o PORT=2994 INTERNAL=/i BIGRAW=/b SERIAL=S BIG_SERIAL=BKOMYBIG512 "
                            "TARGET_BUS=nvme GUEST_OUT= NIC_SLOT=0x10\n" + function("vm").replace("$W/qemu-", f"{self.t}/qemu-")
                            + 'vm "$@"\nwait', "x", *args], capture_output=True, text=True, timeout=30,
                           env={**os.environ, "PATH": f"{self.t}:{os.environ['PATH']}"})
        self.assertEqual(r.returncode, 0, r.stderr)
        return (self.t / "argv").read_text().splitlines()

    @NEW_BASH
    def test_qemu(self):
        rescue, kexec, stick, drive = (self.qemu("n", x) for x in ("rescue", "kexec", "stick", "drive"))
        boot = [[a for a in argv if "bootindex" in a] for argv in (rescue, kexec, stick, drive)]
        first = ["usb-storage,bus=usb.0,drive=big,serial=BKOMYBIG512,bootindex=1"]
        self.assertEqual(boot, [first, [], first, []])
        self.assertEqual([argv.count("-no-reboot") for argv in (rescue, kexec, stick, drive)], [1, 0, 0, 0])
        self.assertEqual([argv.count("-qmp") for argv in (rescue, kexec, stick, drive)], [1, 2, 1, 1])
        self.assertIn("virtserialport,chardev=alog,name=org.fedoraproject.anaconda.log.0", kexec)

    def test_events(self):
        """QEMU's own words: a guest's reset is one, the host's another."""
        w = shtools.sock_dir(self)     # (TMPDIR's is too long a socket path on a Mac)
        srv = socket.socket(socket.AF_UNIX)
        srv.bind(str(w / "events-rescue.sock"))
        srv.listen(1)
        self.addCleanup(srv.close)

        def serve():
            c, _ = srv.accept()
            f = c.makefile("rw")
            f.write('{"QMP": {"version": {}, "capabilities": []}}\n')
            f.flush()
            assert json.loads(f.readline())["execute"] == "qmp_capabilities"
            ts = '"timestamp": {"seconds": 5, "microseconds": 1}'
            f.write('{"return": {}}\n{%s, "event": "RTC_CHANGE", "data": {"offset": 0}}\n'
                    '{%s, "event": "RESET", "data": {"guest": false, "reason": "host-qmp-system-reset"}}\n'
                    '{%s, "event": "RESET", "data": {"guest": true, "reason": "guest-reset"}}\n' % (ts, ts, ts))
            f.flush()
            f.close()
            c.close()
        th = threading.Thread(target=serve, daemon=True)
        th.start()
        r = subprocess.run([BASH, "-c", f"set -euo pipefail\nW={w}\nev_pid=\n" + function("events") + function("resets_n")
                            + 'echo "$(resets_n none 2>/dev/null)"; events rescue; wait "$ev_pid"; cat "$W/resets-rescue.log"; resets_n rescue'],
                           capture_output=True, text=True, timeout=60)
        th.join(10)
        self.assertEqual(r.stdout, "\nwatching\n5 RESET host host-qmp-system-reset\n5 RESET guest guest-reset\n1\n", r.stderr)

    def test_opt_in(self):
        """Without BS1_KEXEC the install is run by hand over ssh, as ever; with it, never with --installer-sshd."""
        a = QTEXT.index('if [[ -n $BS1_KEXEC ]]; then\n    drv_refusals\n')
        b = QTEXT.index("\nfi\n", a)
        mine, theirs = QTEXT[a:b].split("\nelse\n")
        self.assertIn("$RUN $SERIAL $ARGS'\" >\"$W/bootstrap.log\"", theirs)
        self.assertNotIn("drv_", theirs)
        self.assertNotIn("$RUN", mine)
        self.assertIn("[[ -z $BS1_KEXEC ]] || RUN=${RUN/ --installer-sshd/}\n", QTEXT)
        self.assertNotIn("installer-sshd", DRIVER_SH)
        rows = json.loads((BS1ALL.parent / "rows.json").read_text())["rows"]
        for r in rows:
            self.assertNotIn("--installer-sshd", r.get("bootstrap", {}).get("args", []), r["id"])


if __name__ == "__main__":
    unittest.main()
