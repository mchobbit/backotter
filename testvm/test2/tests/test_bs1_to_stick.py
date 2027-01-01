"""bs1-to-stick stops before any boot variable changes unless the stick's
BACKOTTER partition has the SSH keys that make it start sshd
(stick/layer/usr/lib/backotter/key-access): a reflashed stick had none,
booted with SSH off, and the controller waited 7 min for nothing, twice
(2026-11-21).  No root, no firmware: the whole script runs against a fake
bs1-common, /sys under a temporary directory, and fake blkid, lsblk, mount,
umount, efibootmgr and python3 (for bs1-efi).  Needs bash (3.2, the Mac's,
will do) and ssh-keygen.  Its reboot can't reach the machine: it runs in the
background, after the script has exited, so the copy here calls the fake
systemctl and reboot by path, PATH has no directory of the system's (only
the fakes, and the system's tools less every one that reboots, halts or
powers off), and each test waits for it before its fakes go (it rebooted
the Thinkpad, run as root there, 2026-11-22; no bs1 test runs as root
now)."""

import json
import os
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from pathlib import Path

if os.geteuid() == 0:
    # These run BackShot1's scripts against fakes.  As root, on a real
    # machine, one slip reaches its disks, its firmware or its reboot: a
    # background reboot outlived test_bs1_to_stick's fakes and rebooted the
    # Thinkpad (2026-11-22).
    raise unittest.SkipTest("BackShot1's tests don't run as root")

TESTS = Path(__file__).resolve().parent
BS1 = TESTS.parent.parent / "realworld" / "backshot1"
REPO = TESTS.parents[2]


def esp_cfg():
    """The ESP's boot/grub/grub.cfg as stick/make-img.sh writes it."""
    text = (REPO / "stick" / "make-img.sh").read_text()
    return re.search(r"^IFS= read -r -d '' ESP_CFG <<'EOF' \|\| true\n(.*?)^EOF\n", text, re.M | re.S).group(1).encode()


def switch_text(name):
    """bs1-stick-switch's snippet or exit_cfg, the bytes it writes."""
    text = (BS1 / "bs1-stick-switch").read_text()
    return re.search(rf"^{name}\(\) \{{\n    cat <<'EOF'\n(.*?)^EOF\n\}}", text, re.M | re.S).group(1).encode()


def boot_rs():
    """holt/src/stick/boot.rs's BOOT_DEFAULTS, BOOT_ALIASES and LR3_PATHS (the ids `bko-holt
    stick --boot-default` takes), ENV_HEADER and ENV_BLOCK_BYTES, read from it, so
    bs1-to-stick's boot.env is checked against what that writes."""
    text = (REPO / "holt" / "src" / "stick" / "boot.rs").read_text()
    ids = "".join(re.search(rf"pub const {n}: &\[&str\] = &\[(.*?)\];", text, re.S).group(1)
                  for n in ("BOOT_DEFAULTS", "BOOT_ALIASES", "LR3_PATHS"))
    header = re.search(r'pub const ENV_HEADER: &str = "(.*?)";', text).group(1).replace("\\n", "\n")
    size = int(re.search(r"pub const ENV_BLOCK_BYTES: usize = (\d+);", text).group(1))
    return re.findall(r'"([^"]+)"', ids), header, size


def grub_envblk(b):
    """GRUB's environment block B, as grub-editenv and load_env read it: its variables, or
    AssertionError.  Header first, then NAME=VALUE lines, then '#' to the block's end."""
    _, header, size = boot_rs()
    assert len(b) == size, f"{len(b)} bytes, not {size}"
    assert b.startswith(header.encode()), "no GRUB header"
    body = b[len(header):].decode("ascii")
    lines, pad = body.rsplit("\n", 1)
    assert pad == "#" * len(pad), f"padding isn't all '#': {pad[:20]!r}"
    env = {}
    for ln in lines.split("\n"):
        name, _, value = ln.partition("=")
        assert name and _ and value == value.rstrip() and "\\" not in value, f"bad line {ln!r}"
        env[name] = value
    return env


def newest_bash():
    """The newest bash here: the laptops run 5, but the script keeps to 3.2."""
    best = None
    for b in ("/opt/homebrew/bin/bash", "/usr/local/bin/bash", "bash", "/bin/bash"):
        try:
            out = subprocess.run([b, "-c", "echo ${BASH_VERSINFO[0]}"], capture_output=True, text=True, timeout=10)
        except (OSError, subprocess.SubprocessError):
            continue
        v = out.stdout.strip()
        if out.returncode == 0 and v.isdigit() and (best is None or int(v) > best[0]):
            best = (int(v), b)
    return best and best[1]


BASH = newest_bash()
KEYGEN = shutil.which("ssh-keygen")
# What the script could reboot, halt or power off with; never on its PATH.
NEVER = {"systemctl", "reboot", "shutdown", "halt", "poweroff", "init", "telinit", "kexec", "loginctl",
         "efibootmgr", "launchctl", "pmset"}
REBOOT = "(sleep 2; systemctl reboot -i || reboot) >/dev/null 2>&1 </dev/null &"


def system_tools(into):
    """INTO: a link to each of the system's tools, but none of NEVER."""
    into.mkdir()
    for d in ("/usr/sbin", "/usr/bin", "/sbin", "/bin"):
        try:
            names = os.listdir(d)
        except OSError:
            continue
        for n in names:
            src = os.path.join(d, n)
            if n in NEVER or (into / n).exists() or not os.access(src, os.X_OK) or os.path.isdir(src):
                continue
            os.symlink(src, into / n)


def exe(path, text):
    Path(path).write_text(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def keygen(path, comment):
    subprocess.run([KEYGEN, "-q", "-t", "ed25519", "-N", "", "-C", comment, "-f", str(path)], check=True)


class StickFakes(unittest.TestCase):
    """The fakes and helpers both classes use."""

    def setUp(self):
        self.t = Path(tempfile.mkdtemp(prefix="bs1-to-stick-"))
        self.addCleanup(shutil.rmtree, self.t, True)
        t = self.t
        # The controller's keys (make-keys), and a stranger's.
        self.ctl = t / "ctl"
        self.ctl.mkdir()
        keygen(self.ctl / "id_ed25519", "backshot1-controller")
        keygen(self.ctl / "ssh_host_ed25519_key", "root@bs1-thinkpad")
        keygen(self.ctl / "other", "someone-else")
        # The drive's backshot1/, as `backshot1 stage` leaves it.
        self.here = t / "backshot1"
        (self.here / "keys").mkdir(parents=True)
        shutil.copy(self.ctl / "id_ed25519.pub", self.here / "keys" / "authorized_keys")
        shutil.copy(self.ctl / "ssh_host_ed25519_key", self.here / "keys")
        shutil.copy(self.ctl / "ssh_host_ed25519_key.pub", self.here / "keys")
        b = self.bin = t / "bin"
        b.mkdir()
        self.sys_bin = t / "sysbin"
        system_tools(self.sys_bin)
        text = (BS1 / "bs1-to-stick").read_text().replace("/sys/", f"{t}/sys/")
        # The reboot, by the fakes' paths: gone with them, it is "not found".
        self.assertIn(REBOOT, text)
        text = text.replace(REBOOT, REBOOT.replace("systemctl reboot", f"{b}/systemctl reboot")
                            .replace("|| reboot", f"|| {b}/reboot"))
        exe(self.here / "bs1-to-stick", text)
        (self.here / "bs1-common").write_text(f"""set -uo pipefail
HERE={self.here}
LOG=/dev/null STEP=to-stick INTERNAL_SERIAL=X
say() {{ printf '%s\\n' "$*"; }}
die() {{ say "STOPPED: $*"; exit 1; }}
internal_disk() {{ cat {t}/internal 2>/dev/null || echo nvme0n1; }}
disk_of() {{ case $1 in /dev/sdy*) echo sdy ;; *) echo sdz ;; esac; }}
DISK_SYS={t.resolve()}/sys
STICK_SWITCH=${{STICK_SWITCH:-}}
is_systemd_booted() {{ return 1; }}
""" + "".join(common_function(f) for f in ("disk_serial", "stick_words", "find_stick", "same_bytes")))
        # g3's switch (bs1-stick-switch), which only STICK_SWITCH=yes runs.
        shutil.copy(BS1 / "bs1-stick-switch", self.here)
        (t / "sys/firmware/efi/efivars").mkdir(parents=True)
        (t / "sys/class/block/sdz2").mkdir(parents=True)
        (t / "sys/class/block/sdz2/partition").write_text("2\n")
        # The stick's BACKOTTER, as the reflash left it, keys added by each test.
        self.part = t / "backotter-part" / "backotter"
        self.part.mkdir(parents=True)
        (self.part / "settings.toml").write_text("")
        # Its ESP, with the grub.cfg of stick/make-img.sh.
        self.esp = t / "esp-part"
        (self.esp / "EFI/BOOT").mkdir(parents=True)
        (self.esp / "EFI/BOOT/BOOTX64.EFI").touch()
        self.grub = self.esp / "boot" / "grub"
        self.grub.mkdir(parents=True)
        (self.grub / "grub.cfg").write_bytes(esp_cfg())
        (t / "tmp").mkdir()
        # Every BACKOTTER partition: the stick's, another stick's when a test
        # writes {t}/second-stick, and a second one on the stick when it writes
        # {t}/second-partition.
        exe(b / "blkid", f"""#!/bin/sh
[ "$*" = "-c /dev/null -o device -t LABEL=BACKOTTER" ] || exit 2
echo /dev/sdz3
[ ! -e {t}/second-stick ] || echo /dev/sdy3
[ ! -e {t}/second-partition ] || echo /dev/sdz5
""")
        exe(b / "lsblk", """#!/bin/sh
case "$*" in
"-dno TRAN /dev/sdz") echo usb ;;
"-dno MODEL /dev/sdz") echo "SanDisk Ultra  " ;;
"-dno SERIAL /dev/sdz") echo " STICKZ " ;;
"-dno MODEL /dev/sdy") echo "Kingston DT" ;;
"-dno SERIAL /dev/sdy") echo STICKY ;;
"-dno TRAN /dev/sdy") echo usb ;;
"-lnpo NAME,FSTYPE,LABEL /dev/sdz") [ ! -e T/no-esp ] || exit 0
    printf '/dev/sdz1 iso9660 BKO\\n/dev/sdz2 vfat ESP\\n/dev/sdz3 vfat BACKOTTER\\n' ;;
*) exit 1 ;;
esac
""".replace("T/", f"{t}/"))
        # BACKOTTER is mounted already (a desktop's udisks) where mounted-at
        # says; the ESP (ZimaOS's automount) where esp-mounted-at says.
        exe(b / "findmnt", f"""#!/bin/sh
case "$*" in
*"-S /dev/sdz3"*) [ -e {t}/mounted-at ] || exit 1; cat {t}/mounted-at ;;
*"-S /dev/sdz2"*) [ -e {t}/esp-mounted-at ] || exit 1; cat {t}/esp-mounted-at ;;
esac
exit 0
""")
        # A read-write mount of BACKOTTER is copied back at its umount (the
        # stick keeps what was written); rw-mount-fails fails only those, and
        # corrupt-readback spoils boot.env on every read-only one.  The ESP the
        # same: esp-mount-fails, and esp-corrupt names the file to spoil;
        # esp-ro-mount-fails-once and esp-umount-fails-once (the read-write
        # one's) are used up.  Mounted elsewhere, it can't be mounted read-only.
        exe(b / "mount", f"""#!/bin/sh
echo "mount $*" >>{t}/mounts
for a; do dev=$tgt; tgt=$a; done
case "$*" in *"-o ro,"* | *"-o ro "*) rw= ;; *) rw=1 ;; esac
case $dev in
/dev/sdz3) [ ! -e {t}/mount-fails ] || exit 32
    [ -z "$rw" ] || [ ! -e {t}/rw-mount-fails ] || exit 32
    cp -R {t}/backotter-part/. "$tgt"/
    [ -z "$rw" ] || echo "$tgt" >{t}/rw-at
    [ -n "$rw" ] || [ ! -e {t}/corrupt-readback ] || [ ! -e "$tgt/backotter/boot.env" ] ||
        printf x >>"$tgt/backotter/boot.env" ;;
/dev/sdz2) [ ! -e {t}/esp-mount-fails ] || exit 32
    [ -n "$rw" ] || [ ! -e {t}/esp-mounted-at ] || exit 32
    if [ -z "$rw" ] && [ -e {t}/esp-ro-mount-fails-once ]; then rm {t}/esp-ro-mount-fails-once; exit 32; fi
    cp -R {t}/esp-part/. "$tgt"/
    [ -z "$rw" ] || echo "$tgt" >{t}/esp-rw-at
    [ -n "$rw" ] || [ ! -e {t}/esp-corrupt ] || printf x >>"$tgt/boot/grub/$(cat {t}/esp-corrupt)" ;;
*) exit 32 ;;
esac
""")
        exe(b / "umount", f"""#!/bin/sh
echo "umount $*" >>{t}/mounts
# Busy, the first time only.
if [ -e {t}/umount-fails-once ]; then rm {t}/umount-fails-once; exit 32; fi
if [ -e {t}/rw-at ] && [ "$(cat {t}/rw-at)" = "$1" ]; then
    rm -rf {t}/backotter-part && mkdir {t}/backotter-part && cp -R "$1"/. {t}/backotter-part/ && rm {t}/rw-at
fi
if [ -e {t}/esp-rw-at ] && [ "$(cat {t}/esp-rw-at)" = "$1" ]; then
    if [ -e {t}/esp-umount-fails-once ]; then rm {t}/esp-umount-fails-once; exit 32; fi
    rm -rf {t}/esp-part && mkdir {t}/esp-part && cp -R "$1"/. {t}/esp-part/ && rm {t}/esp-rw-at
fi
find "$1" -mindepth 1 -delete
""")
        exe(b / "python3", f"""#!/bin/sh
echo "$*" >>{t}/efivarfs.log
[ ! -e {t}/efi-fails ] || exit 1
[ ! -e {t}/real-efi ] || exec {sys.executable} "$@"
case "$*" in *" list") echo "BootNext: 0002"; echo "BootOrder: 0001" ;; esac
""")
        exe(b / "efibootmgr", f"""#!/bin/sh
[ $# -eq 0 ] || echo "$*" >>{t}/efi.log
case "$*" in *--create*) ls {t}/esp-part/boot/grub >{t}/grub-at-create
    [ ! -e {t}/create-fails ] || exit 1; : >{t}/created ;; esac
echo "BootCurrent: 0001"
echo "BootOrder: 0001"
echo "Boot0001* Linux"
[ ! -e {t}/created ] || echo "Boot0002* BKO rescue"
""")
        for stub in ("systemctl", "reboot", "sleep"):
            exe(b / stub, f'#!/bin/sh\necho "{stub} $*" >>{t}/reboot.log\n')

    def stick_keys(self, auth=True, host=True, auth_text=None, host_from=None):
        if auth:
            text = auth_text if auth_text is not None else (self.ctl / "id_ed25519.pub").read_text()
            (self.part / "authorized_keys").write_text(text)
        if host:
            shutil.copy(host_from or self.ctl / "ssh_host_ed25519_key", self.part / "ssh_host_ed25519_key")
            # FAT has no modes: anyone may read it.
            os.chmod(self.part / "ssh_host_ed25519_key", 0o644)

    def run_it(self, **extra):
        env = {"PATH": f"{self.bin}:{self.sys_bin}", "LC_ALL": "C", "TMPDIR": str(self.t / "tmp"), **extra}
        r = subprocess.run([BASH, str(self.here / "bs1-to-stick")], capture_output=True, text=True,
                           timeout=30, env=env)
        if "rebooting into the stick" in r.stdout:
            # The background reboot: waited for, so it runs while the fakes are here.
            for _ in range(100):
                if "systemctl reboot -i" in self.reboots():
                    break
                time.sleep(0.1)
            self.assertIn("systemctl reboot -i", self.reboots(), "the reboot never ran")
        return r

    def reboots(self):
        p = self.t / "reboot.log"
        return p.read_text() if p.exists() else ""

    def grub_dir(self):
        return {p.name: p.read_bytes() for p in self.grub.iterdir()}

    def efi_calls(self, log="efi.log"):
        p = self.t / log
        return p.read_text() if p.exists() else ""

    def mounts(self):
        p = self.t / "mounts"
        return p.read_text().splitlines() if p.exists() else []

    def assert_no_temp(self):
        self.assertEqual(list((self.t / "tmp").iterdir()), [], "temporary files left")

    def assert_clean(self):
        mounts = self.mounts()
        self.assertEqual(sum(m.startswith("mount ") for m in mounts),
                         sum(m.startswith("umount ") for m in mounts), mounts)
        self.assertIn("mount -t vfat -o ro,nosuid,nodev,noexec /dev/sdz3", mounts[0])
        self.assert_no_temp()

    def assert_stopped(self, r, *why):
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(self.efi_calls(), "", "efibootmgr changed something")
        self.assertIn("BootNext is left alone", r.stdout)
        self.assertIn("stick/add-ssh-key.sh --host-key ~/.ssh/backshot1/ssh_host_ed25519_key /dev/<stick> "
                      "~/.ssh/backshot1/id_ed25519.pub", r.stdout)
        self.assertIn("/dev/sdz", r.stdout)
        for w in why:
            self.assertIn(w, r.stdout)
        self.assert_clean()


@unittest.skipUnless(BASH and KEYGEN and shutil.which("readlink"), "needs bash and ssh-keygen")
class ToStick(StickFakes):
    def test_keys_present_proceeds(self):
        self.stick_keys()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("has the SSH keys", r.stdout)
        self.assertNotIn("not checking", r.stdout)
        calls = self.efi_calls()
        self.assertIn("--create --disk /dev/sdz --part 2 --label BKO rescue", calls)
        self.assertIn("--bootnext 0002", calls)
        self.assertIn("rebooting into the stick", r.stdout)
        self.assert_clean()
        self.assertEqual(grub_envblk((self.part / "boot.env").read_bytes()),
                         {"bko_default": "advanced>bko-rescue", "bko_timeout": "10"})
        self.assertFalse((self.part / "boot.env.new").exists())
        self.assertIn("now boots advanced>bko-rescue after 10 s by itself", r.stdout)
        # Keys read-only; boot.env on a flush mount; read back read-only.
        self.assertEqual([m.split(" /dev/")[0] for m in self.mounts() if m.startswith("mount ") and "/dev/sdz3" in m],
                         ["mount -t vfat -o ro,nosuid,nodev,noexec",
                          "mount -t vfat -o flush,nosuid,nodev,noexec",
                          "mount -t vfat -o ro,nosuid,nodev,noexec"])

    # The stick's boot default (boot-menu.md, "Headless boxes"): a release
    # image's menu waits for a key, and to-stick's 7-min wait needs it to boot
    # the rescue menu by itself, as entry 0 did after 10 s before 2026-12-11.
    def test_boot_env_is_what_bko_holt_writes(self):
        """The id is one GRUB takes (boot.rs and make-img.sh's regexps agree: a harmless id, or
        an old path the menu makes one, boot-menu.md's "Ids as built"), the timeout in 1..3600,
        and the bytes boot.rs's env_block gives for them."""
        ids, header, size = boot_rs()
        self.stick_keys()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        b = (self.part / "boot.env").read_bytes()
        env = grub_envblk(b)
        self.assertIn(env["bko_default"], ids)
        mk = (REPO / "stick" / "make-img.sh").read_text()
        v = env["bko_default"]
        for pat, pre in re.findall(r"""regexp --set=1:bko_leaf '([^']*)' "\$bko_default"; then\n\s*"""
                                   r'set bko_default="([^"$]*)\$bko_leaf"', mk):
            leaf = re.search(pat, v)
            if leaf:
                v = pre + leaf[1]
                break
        harmless = re.search(r"""^if regexp '([^']*)' "\$bko_default"; then$""", mk, re.M).group(1)
        self.assertRegex(v, harmless)
        self.assertTrue(1 <= int(env["bko_timeout"]) <= 3600)
        want = f"{header}bko_default={env['bko_default']}\nbko_timeout={env['bko_timeout']}\n".encode()
        self.assertEqual(b, want.ljust(size, b"#"))

    def test_boot_env_already_there_is_left_alone(self):
        self.stick_keys()
        self.run_it()
        before = (self.part / "boot.env").read_bytes()
        (self.t / "mounts").unlink()
        if self.reboots():
            (self.t / "reboot.log").unlink()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("by itself already", r.stdout)
        self.assertEqual((self.part / "boot.env").read_bytes(), before)
        self.assertEqual([m.split(" /dev/")[0] for m in self.mounts() if "/dev/sdz3" in m],
                         ["mount -t vfat -o ro,nosuid,nodev,noexec"], self.mounts())
        self.assert_clean()

    def test_another_boot_env_is_replaced(self):
        self.stick_keys()
        (self.part / "boot.env").write_bytes(
            b"# GRUB Environment Block\nbko_default=bko-restore-ram\nbko_timeout=1\n".ljust(1024, b"#"))
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(grub_envblk((self.part / "boot.env").read_bytes())["bko_default"], "advanced>bko-rescue")
        self.assert_clean()

    def test_no_keys_writes_no_boot_env(self):
        self.stick_keys(auth=False, host=False)
        r = self.run_it()
        self.assert_stopped(r, "no backotter/authorized_keys")
        self.assertFalse((self.part / "boot.env").exists())

    def test_boot_env_mount_failure_stops_before_efibootmgr(self):
        self.stick_keys()
        (self.t / "rw-mount-fails").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("to write backotter/boot.env: BootNext is left alone", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assertEqual(self.reboots(), "")
        self.assert_clean()

    def test_boot_env_read_back_differs_stops(self):
        self.stick_keys()
        (self.t / "corrupt-readback").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("read back, isn't what was written", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assert_clean()

    def test_two_sticks_stop_naming_both(self):
        self.stick_keys()
        (self.t / "second-stick").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("2 BackOtter sticks are plugged in: /dev/sdz (SanDisk Ultra, serial STICKZ) holding /dev/sdz3, "
                      "/dev/sdy (Kingston DT, serial STICKY) holding /dev/sdy3.  Unplug all but the rescue stick", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assertEqual(self.mounts(), [])
        self.assert_no_temp()

    def test_two_backotter_partitions_on_one_stick_are_one_stick(self):
        self.stick_keys()
        (self.t / "second-partition").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("--create --disk /dev/sdz --part 2", self.efi_calls())
        self.assert_clean()

    def test_two_sticks_stick_serial_picks_one(self):
        self.stick_keys()
        (self.t / "second-stick").touch()
        r = self.run_it(STICK_SERIAL="STICKZ")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("--create --disk /dev/sdz --part 2", self.efi_calls())
        self.assert_clean()

    def test_stick_serial_from_sysfs_when_lsblk_has_none(self):
        # EasyOS 7.5.3 on the A100: lsblk's SERIAL empty for USB disks; the
        # USB device's iSerial, as udev's usb_id reads it, instead.
        self.stick_keys()
        (self.t / "second-stick").touch()
        lsblk = self.bin / "lsblk"
        lsblk.write_text(lsblk.read_text().replace('"-dno SERIAL /dev/sdz") echo " STICKZ " ;;', '"-dno SERIAL /dev/sdz") echo ;;'))
        sys_ = self.t.resolve() / "sys"
        usb = sys_ / "devices/pci0000:00/0000:00:14.0/usb1/1-4/1-4.1"
        scsi = usb / "1-4.1:1.0/host0/target0:0:0/0:0:0:0"
        scsi.mkdir(parents=True)
        for name, text in (("idVendor", "0bda"), ("idProduct", "9210"), ("serial", "STICKZ")):
            (usb / name).write_text(text + "\n")
        (sys_ / "block/sdz").mkdir(parents=True)
        (sys_ / "block/sdz/device").symlink_to(scsi)
        r = self.run_it(STICK_SERIAL="STICKZ")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("--create --disk /dev/sdz --part 2", self.efi_calls())
        self.assert_clean()
        (usb / "serial").unlink()
        r = self.run_it(STICK_SERIAL="STICKZ")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("/dev/sdz (SanDisk Ultra, serial none) holding /dev/sdz3", r.stdout)

    def test_stick_serial_matching_none_stops(self):
        self.stick_keys()
        r = self.run_it(STICK_SERIAL="NOSUCH")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("none of the BackOtter sticks plugged in has serial NOSUCH (bs1.conf's STICK_SERIAL): "
                      "/dev/sdz (SanDisk Ultra, serial STICKZ) holding /dev/sdz3", r.stdout)
        self.assertEqual(self.efi_calls(), "")

    def test_windows_line_ends_and_comments_count(self):
        pub = (self.ctl / "id_ed25519.pub").read_text().strip()
        self.stick_keys(auth_text=f"# BackShot1\r\n{pub}\r\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("--bootnext", self.efi_calls())

    def test_no_authorized_keys_stops_before_efibootmgr(self):
        self.stick_keys(auth=False)
        self.assert_stopped(self.run_it(), "no backotter/authorized_keys with a public key in it")

    def test_authorized_keys_without_a_key_line_stops(self):
        self.stick_keys(auth_text="# nothing here\n\n")
        self.assert_stopped(self.run_it(), "no backotter/authorized_keys with a public key in it")

    def test_no_host_key_stops(self):
        self.stick_keys(host=False)
        r = self.run_it()
        self.assert_stopped(r, "no backotter/ssh_host_ed25519_key holding an OpenSSH private key")
        self.assertNotIn("authorized_keys with", r.stdout)

    def test_reflashed_stick_names_both(self):
        self.stick_keys(auth=False, host=False)
        self.assert_stopped(self.run_it(), "no backotter/authorized_keys", "no backotter/ssh_host_ed25519_key")

    def test_not_the_controllers_key_stops(self):
        self.stick_keys(auth_text=(self.ctl / "other.pub").read_text())
        self.assert_stopped(self.run_it(), "hasn't the controller's key")

    def test_not_the_pinned_host_key_stops(self):
        self.stick_keys(host_from=self.ctl / "other")
        self.assert_stopped(self.run_it(), "isn't the host key the controller pins")

    def test_no_keys_on_the_drive_checks_only_presence(self):
        shutil.rmtree(self.here / "keys")
        self.stick_keys(auth_text=(self.ctl / "other.pub").read_text(), host_from=self.ctl / "other")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("not checking that the stick lets the controller's key in", r.stdout)
        self.assertIn("not checking the stick's host key against the pinned one", r.stdout)
        self.assertIn("--bootnext", self.efi_calls())

    def desktop_mounted(self):
        """BACKOTTER read-write under /run/media, where findmnt -r writes a space as \\x20."""
        at = self.t / "run" / "media" / "m e" / "BACKOTTER"
        shutil.copytree(self.part.parent, at)
        (self.t / "mounted-at").write_text(str(at).replace(" ", "\\x20") + "\n")
        return at

    def test_desktop_mounted_stick_is_read_where_it_is(self):
        self.stick_keys()
        at = self.desktop_mounted()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"is mounted at {at} already", r.stdout)
        self.assertIn("has the SSH keys", r.stdout)
        self.assertFalse([m for m in self.mounts() if "sdz3" in m or str(at) in m], self.mounts())
        self.assertTrue((at / "backotter" / "authorized_keys").exists(), "the desktop's mount was touched")
        self.assertIn("--bootnext 0002", self.efi_calls())
        self.assertIn("writing backotter/boot.env there", r.stdout)
        self.assertEqual(grub_envblk((at / "backotter" / "boot.env").read_bytes())["bko_default"],
                         "advanced>bko-rescue")
        self.assert_no_temp()

    def test_desktop_mounted_stick_without_keys_stops(self):
        self.stick_keys(auth=False, host=False)
        at = self.desktop_mounted()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("BootNext is left alone", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assertFalse([m for m in self.mounts() if "sdz3" in m or str(at) in m], self.mounts())
        self.assertTrue((at / "backotter" / "settings.toml").exists(), "the desktop's mount was touched")
        self.assert_no_temp()

    def esp_mounted(self):
        """The ESP read-write where ZimaOS mounts it, first of its three
        places (findmnt -r writes a space as \\x20)."""
        at = self.t / "media" / "E S P"
        (at / "EFI" / "BOOT").mkdir(parents=True)
        (at / "EFI" / "BOOT" / "BOOTX64.EFI").write_bytes(b"")
        (self.t / "esp-mounted-at").write_text(
            str(at).replace(" ", "\\x20") + "\n" + str(self.t / "DATA" / ".media" / "ESP") + "\n")
        return at

    def test_mounted_esp_is_read_where_it_is(self):
        # ZimaOS 1.8.1: /dev/sda2 on /media/ESP rw, so a read-only mount of it
        # fails ("would change RO state"): the loader is read there instead.
        self.stick_keys()
        at = self.esp_mounted()
        bat = self.desktop_mounted()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"the stick's ESP (/dev/sdz2) is mounted at {at} already: reading it there", r.stdout)
        self.assertFalse([m for m in self.mounts() if "sdz2" in m or str(at) in m or "sdz3" in m],
                         self.mounts())
        self.assertTrue((at / "EFI" / "BOOT" / "BOOTX64.EFI").exists(), "the ESP's mount was touched")
        self.assertTrue((bat / "backotter" / "boot.env").exists())
        calls = self.efi_calls()
        self.assertIn("--create --disk /dev/sdz --part 2 --label BKO rescue --loader \\EFI\\BOOT\\BOOTX64.EFI",
                      calls)
        self.assertIn("--bootnext 0002", calls)
        self.assert_no_temp()
        # bs1-efi gets the same loader path, relative to the mount that's there.
        (self.t / "efi.log").unlink()
        r = self.run_it(BS1_EFI="efivarfs")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(" oneshot BKO rescue /dev/sdz2 \\EFI\\BOOT\\BOOTX64.EFI", self.efi_calls("efivarfs.log"))
        self.assertFalse([m for m in self.mounts() if "sdz2" in m or str(at) in m], self.mounts())
        self.assertTrue((at / "EFI" / "BOOT" / "BOOTX64.EFI").exists(), "the ESP's mount was touched")

    def test_mounted_esp_without_a_loader_stops(self):
        self.stick_keys()
        at = self.esp_mounted()
        (at / "EFI" / "BOOT" / "BOOTX64.EFI").unlink()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("/dev/sdz2 has no BOOTX64.EFI", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assertFalse([m for m in self.mounts() if "sdz2" in m or str(at) in m], self.mounts())
        self.assertTrue((at / "EFI" / "BOOT").is_dir(), "the ESP's mount was touched")

    def test_unmounted_esp_is_mounted_read_only_and_unmounted(self):
        self.stick_keys()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("the stick's ESP", r.stdout)
        esp = [m for m in self.mounts() if "sdz2" in m]
        self.assertEqual(len(esp), 1, self.mounts())
        self.assertTrue(esp[0].startswith("mount -o ro /dev/sdz2 "), esp)
        tgt = esp[0].split()[-1]
        self.assertIn(f"umount {tgt}", self.mounts())
        self.assertIn("--loader \\EFI\\BOOT\\BOOTX64.EFI", self.efi_calls())
        self.assert_clean()

    def test_mount_failure_stops_and_cleans_up(self):
        self.stick_keys()
        (self.t / "mount-fails").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("can't mount /dev/sdz3, the stick's BACKOTTER partition", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        self.assert_no_temp()

    def test_busy_unmount_stops_and_the_trap_unmounts(self):
        self.stick_keys()
        (self.t / "umount-fails-once").touch()
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("can't unmount /dev/sdz3", r.stdout)
        self.assertEqual(self.efi_calls(), "")
        mounts = self.mounts()
        self.assertEqual(sum(m.startswith("umount ") for m in mounts), 2, mounts)
        self.assert_no_temp()

    def test_efivarfs_no_keys_stops_before_bs1_efi(self):
        self.stick_keys(auth=False, host=False)
        r = self.run_it(BS1_EFI="efivarfs")
        self.assert_stopped(r, "no backotter/authorized_keys", "no backotter/ssh_host_ed25519_key")
        self.assertEqual(self.efi_calls("efivarfs.log"), "", "bs1-efi ran")

    def test_efivarfs_keys_present_proceeds(self):
        self.stick_keys()
        r = self.run_it(BS1_EFI="efivarfs")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.efi_calls(), "")
        self.assertIn(" oneshot BKO rescue /dev/sdz2 \\EFI\\BOOT\\BOOTX64.EFI", self.efi_calls("efivarfs.log"))
        self.assert_clean()


@unittest.skipUnless(BASH and KEYGEN and shutil.which("readlink"), "needs bash and ssh-keygen")
class ToStickSwitch(StickFakes):
    """bs1-to-stick on a testbed with STICK_SWITCH=yes (g3), and on the others."""

    def test_set_before_the_boot_entry(self):
        (self.grub / "bs1-internal.cfg").write_bytes(switch_text("exit_cfg"))
        (self.grub / "grub.cfg").write_bytes(switch_text("snippet") + esp_cfg())
        self.stick_keys()
        r = self.run_it(STICK_SWITCH="yes")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('the stick\'s switch (/dev/sdz2) is at "stick"', r.stdout)
        self.assertEqual((self.t / "grub-at-create").read_text().split(), ["bs1-internal.off", "grub.cfg"])
        self.assertEqual(sorted(self.grub_dir()), ["bs1-internal.off", "grub.cfg"])
        self.assertIn("--bootnext 0002", self.efi_calls())
        # "stick" leaves the firmware's variables to bs1-to-stick.
        self.assertEqual(self.efi_calls("efivarfs.log"), "")
        self.assert_clean()

    def test_a_failed_switch_stops_before_efibootmgr(self):
        self.stick_keys()
        for f, text in (("esp-mount-fails", ""), ("esp-corrupt", "grub.cfg"), ("no-esp", "")):
            with self.subTest(f):
                (self.t / f).write_text(text)
                r = self.run_it(STICK_SWITCH="yes")
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn("can't set the stick's switch to \"stick\" (above): no reboot, and no new BootNext", r.stdout)
                # Nor can it go back, and it says so.
                self.assertIn('the stick\'s switch may still be at "stick"', r.stdout.splitlines()[-1])
                self.assertEqual((self.efi_calls(), self.efi_calls("efivarfs.log"), self.reboots()), ("", "", ""))
                self.assert_clean()
                (self.t / f).unlink()

    def test_a_switch_failing_after_its_rename_goes_back(self):
        self.stick_keys()
        rest = {"grub.cfg": switch_text("snippet") + esp_cfg(), "bs1-internal.cfg": switch_text("exit_cfg")}
        for f, why in (("esp-umount-fails-once", "can't unmount /dev/sdz2"),
                       ("esp-ro-mount-fails-once", "can't mount /dev/sdz2 again to read the switch back")):
            with self.subTest(f):
                for name, b in rest.items():
                    (self.grub / name).write_bytes(b)
                (self.t / f).touch()
                r = self.run_it(STICK_SWITCH="yes")
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertFalse((self.t / f).exists())
                self.assertIn(why, r.stdout)
                self.assertIn('is at "internal"', r.stdout.splitlines()[-1])
                self.assertEqual(self.grub_dir(), rest)
                self.assertEqual((self.efi_calls(), self.reboots()), ("", ""))
                self.assert_no_temp()

    def test_esp_mounted_already(self):
        """A desktop's read-write mount of the ESP: the switch is set and the
        loader found there, with no mount of its own."""
        self.stick_keys()
        at = self.t / "run" / "media" / "m e" / "ESP"
        shutil.copytree(self.esp, at)
        (self.t / "esp-mounted-at").write_text(str(at).replace(" ", "\\x20") + "\n")
        r = self.run_it(STICK_SWITCH="yes")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse([m for m in self.mounts() if "sdz2" in m or str(at) in m], self.mounts())
        self.assertIn("--loader \\EFI\\BOOT\\BOOTX64.EFI", self.efi_calls())
        self.assertTrue((at / "boot/grub/grub.cfg").read_bytes().startswith(switch_text("snippet")))
        self.assert_no_temp()

    def test_a_second_stick(self):
        """Refused even with the rescue stick's serial named: the firmware
        could start the other, which has no switch."""
        self.stick_keys()
        (self.t / "second-stick").touch()
        before = self.grub_dir()
        r = self.run_it(STICK_SWITCH="yes", STICK_SERIAL="STICKZ")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("2 BackOtter sticks are plugged in", r.stdout)
        self.assertIn("unplug all but /dev/sdz (SanDisk Ultra, serial STICKZ)", r.stdout)
        self.assertEqual((self.mounts(), self.efi_calls(), self.reboots(), self.grub_dir()), ([], "", "", before))

    def test_no_keys_leaves_the_switch(self):
        self.stick_keys(auth=False)
        before = self.grub_dir()
        self.assert_stopped(self.run_it(STICK_SWITCH="yes"), "no backotter/authorized_keys")
        self.assertEqual(self.grub_dir(), before)

    def test_a_later_failure_puts_it_back(self):
        self.stick_keys()
        (self.t / "create-fails").touch()
        r = self.run_it(STICK_SWITCH="yes")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("can't make a boot entry", r.stdout)
        self.assertIn('is at "internal"', r.stdout.splitlines()[-1])
        self.assertEqual(self.grub_dir()["bs1-internal.cfg"], switch_text("exit_cfg"))
        self.assertEqual(self.reboots(), "")
        self.assert_clean()

    def test_off(self):
        """a100 and x13: the ESP is only read, and the script isn't needed."""
        (self.here / "bs1-stick-switch").unlink()
        self.stick_keys()
        before = self.grub_dir()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.grub_dir(), before)
        self.assertEqual([m.rsplit(" ", 1)[0] for m in self.mounts() if "/dev/sdz2" in m], ["mount -o ro /dev/sdz2"])

    def test_another_value(self):
        self.stick_keys()
        r = self.run_it(STICK_SWITCH="no")
        self.assertEqual(r.returncode, 1)
        self.assertIn('STICK_SWITCH is yes or unset, not "no": nothing done', r.stdout)
        self.assertEqual((self.mounts(), self.efi_calls()), ([], ""))


@unittest.skipUnless(BASH and KEYGEN and shutil.which("readlink"), "needs bash and ssh-keygen")
class Switch(StickFakes):
    """bs1-stick-switch itself."""

    def switch(self, *args, **extra):
        env = {"PATH": f"{self.bin}:{self.sys_bin}", "LC_ALL": "C", "TMPDIR": str(self.t / "tmp"), "STICK_SWITCH": "yes", **extra}
        return subprocess.run([BASH, str(self.here / "bs1-stick-switch"), *args], capture_output=True, text=True, timeout=30, env=env)

    def ok(self, *args, **extra):
        r = self.switch(*args, **extra)
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        self.assert_no_temp()
        return r

    def refused(self, why, *args, **extra):
        r = self.switch(*(args or ("internal",)), **extra)
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(why, r.stdout)
        mounts = self.mounts()
        self.assertEqual(sum(m.startswith("mount ") for m in mounts),
                         sum(m.startswith("umount ") for m in mounts), mounts)
        self.assert_no_temp()
        self.assertEqual((self.efi_calls(), self.reboots()), ("", ""))
        return r

    def test_a_new_stick_both_ways(self):
        """The snippet once, at the top, the rest byte for byte, even without a
        last newline; the state by bs1-internal.cfg; and nothing else there."""
        for old in (esp_cfg(), b"set x=1\r\n# no newline"):
            shutil.rmtree(self.grub)
            self.grub.mkdir()
            (self.grub / "grub.cfg").write_bytes(old)
            cfg, leave = switch_text("snippet") + old, switch_text("exit_cfg")
            for state, want in (("stick", {"grub.cfg": cfg}), ("stick", {"grub.cfg": cfg}),
                                ("internal", {"grub.cfg": cfg, "bs1-internal.cfg": leave}),
                                ("internal", {"grub.cfg": cfg, "bs1-internal.cfg": leave}),
                                ("stick", {"grub.cfg": cfg, "bs1-internal.off": leave}),
                                ("internal", {"grub.cfg": cfg, "bs1-internal.cfg": leave})):
                with self.subTest(state=state):
                    r = self.ok(state)
                    self.assertEqual(self.grub_dir(), want)
                    self.assertIn(f'the stick\'s switch (/dev/sdz2) is at "{state}"', r.stdout)

    def test_internal_on_a_new_stick(self):
        self.ok("internal")
        self.assertEqual(self.grub_dir(), {"grub.cfg": switch_text("snippet") + esp_cfg(), "bs1-internal.cfg": switch_text("exit_cfg")})

    def test_mounts(self):
        """Written on a flush mount, read back from a read-only one."""
        self.ok("stick")
        self.assertEqual([m.split(" /dev/")[0] for m in self.mounts() if m.startswith("mount ")],
                         ["mount -t vfat -o flush,nosuid,nodev,noexec", "mount -t vfat -o ro,nosuid,nodev,noexec"])
        self.assertEqual(len([m for m in self.mounts() if m.startswith("umount ")]), 2)

    def test_mounted_already(self):
        at = self.t / "run" / "media" / "m e" / "ESP"
        shutil.copytree(self.esp, at)
        (self.t / "esp-mounted-at").write_text(str(at).replace(" ", "\\x20") + "\n")
        r = self.ok("internal")
        self.assertIn(f"is mounted at {at} already", r.stdout)
        self.assertEqual(self.mounts(), [])
        self.assertEqual((at / "boot/grub/bs1-internal.cfg").read_bytes(), switch_text("exit_cfg"))

    def test_refusals(self):
        before = self.grub_dir()
        (self.t / "second-stick").touch()
        self.refused("2 BackOtter sticks are plugged in")
        self.refused("none of the BackOtter sticks plugged in has serial NOSUCH", STICK_SERIAL="NOSUCH")
        self.refused("unplug all but /dev/sdz (SanDisk Ultra, serial STICKZ)", STICK_SERIAL="STICKZ")
        (self.t / "second-stick").unlink()
        (self.t / "internal").write_text("sdz\n")
        self.refused("the stick can't be the internal disk")
        (self.t / "internal").unlink()
        (self.t / "no-esp").touch()
        self.refused("has no vfat partition labelled ESP")
        (self.t / "no-esp").unlink()
        self.refused("bs1.conf has no STICK_SWITCH=yes", STICK_SWITCH="")
        self.assertEqual(self.mounts(), [])
        (self.t / "esp-mount-fails").touch()
        self.refused("can't mount /dev/sdz2, the stick's ESP")
        (self.t / "esp-mount-fails").unlink()
        self.assertEqual(self.grub_dir(), before)
        self.ok("stick", STICK_SERIAL="STICKZ")

    def test_not_a_backotter_esp(self):
        (self.grub / "grub.cfg").unlink()
        self.refused("has no boot/grub/grub.cfg", "stick")
        self.assertEqual(self.grub_dir(), {})

    def test_another_switch(self):
        (self.grub / "grub.cfg").write_bytes(b"# mine\n" + switch_text("snippet"))
        before = self.grub_dir()
        self.refused("has another switch than this script's")
        self.assertEqual(self.grub_dir(), before)

    def test_a_full_esp(self):
        """A write that stops halfway leaves the old file whole, and no .new."""
        cp = shutil.which("cp")
        exe(self.bin / "cp", f"""#!/bin/sh
case "$2" in */boot/grub/*) head -c 99 "$1" >"$2"; exit 1 ;; esac
exec {cp} "$@"
""")
        new = {"grub.cfg": esp_cfg()}
        stale = {"grub.cfg": switch_text("snippet") + esp_cfg(), "bs1-internal.cfg": b"an older one\n"}
        for state, before, f in (("stick", new, "grub.cfg"), ("internal", new, "grub.cfg"), ("internal", stale, "bs1-internal.cfg")):
            with self.subTest(state=state, f=f):
                for name, b in before.items():
                    (self.grub / name).write_bytes(b)
                self.refused(f"can't write boot/grub/{f} on /dev/sdz2", state)
                self.assertEqual(self.grub_dir(), before)

    def test_read_back(self):
        for state, f in (("stick", "grub.cfg"), ("internal", "grub.cfg"), ("internal", "bs1-internal.cfg"), ("stick", "bs1-internal.cfg")):
            with self.subTest(state=state, f=f):
                (self.t / "esp-corrupt").write_text(f)
                r = self.refused("read back", state)
                self.assertIn(f"boot/grub/{f}", r.stdout)
                # BootNext isn't touched either.
                self.assertEqual(self.efi_calls("efivarfs.log"), "")

    def test_usage(self):
        for args in ((), ("on",), ("stick", "internal"), ("",)):
            self.assertEqual(self.switch(*args).returncode, 2, args)
        self.assertEqual(self.mounts(), [])

    def test_boot_next(self):
        """With "internal", the "BKO rescue" entry goes, and a BootNext that
        names it; bs1-restore's BootNext stays.  "stick" changes neither."""
        self.assertIn('\nLABEL="BKO rescue"', (BS1 / "bs1-stick-switch").read_text())
        self.assertIn('\nLABEL="BKO rescue"\n', (BS1 / "bs1-to-stick").read_text())
        (self.t / "real-efi").touch()
        sys_ = self.t / "sys"
        (self.here / "bs1-efi").write_text((BS1 / "bs1-efi").read_text().replace('SYS = "/sys"', f'SYS = "{sys_}"'))
        v = self.t / "efivars"
        v.mkdir()
        var = lambda n: v / f"{n}-8be4df61-93ca-11d2-aa0d-00e098032b8c"
        num = lambda n: struct.pack("<IH", 7, n)
        for state, nxt, after, left in (("internal", 2, None, {1, 4}), ("internal", 4, 4, {1, 4}), ("internal", None, None, {1, 4}),
                                        ("stick", 2, 2, {1, 2, 4}), ("stick", 4, 4, {1, 2, 4})):
            with self.subTest(state=state, nxt=nxt):
                for f in v.iterdir():
                    f.unlink()
                for n, label in ((1, "debian"), (2, "BKO rescue"), (4, "BKO restored")):
                    var(f"Boot{n:04X}").write_bytes(struct.pack("<IIH", 7, 1, 4) + (label + "\0").encode("utf-16-le") + b"\x7f\xff\x04\x00")
                var("BootOrder").write_bytes(num(1))
                if nxt is not None:
                    var("BootNext").write_bytes(num(nxt))
                self.ok(state, BS1_EFIVARS=str(v))
                self.assertEqual(var("BootNext").read_bytes() if var("BootNext").exists() else None, None if after is None else num(after))
                self.assertEqual({n for n in (1, 2, 4) if var(f"Boot{n:04X}").exists()}, left)
                self.assertEqual(var("BootOrder").read_bytes(), num(1))

    def test_boot_next_unreachable(self):
        (self.t / "efi-fails").touch()
        self.refused('BootNext may still name "BKO rescue"')

    @unittest.skipUnless(shutil.which("grub-script-check"), "needs grub-script-check")
    def test_grubs_own_parser(self):
        self.ok("internal")
        for f in ("grub.cfg", "bs1-internal.cfg"):
            r = subprocess.run(["grub-script-check", str(self.grub / f)], capture_output=True, text=True, timeout=10)
            self.assertEqual((r.returncode, r.stderr), (0, ""), f)


def common_function(name):
    """NAME's definition in bs1-common."""
    text = (BS1 / "bs1-common").read_text()
    return re.search(rf"^{name}\(\) \{{\n.*?^\}}\n", text, re.M | re.S).group(0)


def bsd_function(name):
    """NAME's definition in bs1-common-freebsd."""
    text = (BS1 / "bs1-common-freebsd").read_text()
    return re.search(rf"^{name}\(\) \{{\n.*?^\}}\n", text, re.M | re.S).group(0)


FAKE_EFIBOOTMGR = r"""#!%(py)s
# FreeBSD's efibootmgr, on a state file: entries, BootOrder, BootNext.
import json, sys
st_path = %(state)r
st = json.load(open(st_path))
a = sys.argv[1:]
if a and a != ["-v"]:
    open(%(log)r, "a").write(" ".join(a) + "\n")
def arg(f):
    return a[a.index(f) + 1]
ents = st["entries"]
if "-B" in a:
    n = arg("-b")
    if n not in ents:
        sys.exit(1)
    del ents[n]
    st["order"] = [o for o in st["order"] if o != n]
elif "-c" in a:
    n = next("%%04X" %% i for i in range(0x10000) if "%%04X" %% i not in ents)
    ents[n] = {"desc": arg("-L"), "active": "-a" in a, "path": arg("-l")}
    if not st.get("drop-create"):
        st["order"].insert(0, n)
    else:
        del ents[n]
elif "-o" in a:
    st["order"] = arg("-o").split(",")
elif "-n" in a:
    st["next"] = arg("-b")
json.dump(st, open(st_path, "w"))
if a and a != ["-v"]:
    sys.exit(0)
print("BootCurrent: 0001")
print("Timeout    : 0 seconds")
if st.get("next"):
    print("BootNext : " + st["next"])
print("BootOrder  : " + ", ".join(st["order"]))
# As FreeBSD's does (print_boot_vars): BootOrder's entries; with -v, every
# entry's path, and the entries out of BootOrder after the rest.
def line(n, e, path):
    s = "%%sBoot%%s%%s %%s" %% ("+" if n == "0001" else " ", n, "*" if e.get("active", True) else " ", e["desc"])
    return s + (" HD(1,MBR,0x0,0x20,0x20000)/File(" + e.get("path", "x") + ")" if path else "")
for n in st["order"]:
    print(line(n, ents[n], a == ["-v"]))
if a != ["-v"]:
    sys.exit(0)
print("\n\nUnreferenced Variables:")
for n, e in sorted(ents.items()):
    if n not in st["order"]:
        print(line(n, e, True))
"""


@unittest.skipUnless(BASH and KEYGEN and shutil.which("readlink"), "needs bash and ssh-keygen")
class ToStickBsd(StickFakes):
    """The FreeBSD branch: base efibootmgr's options, the stick by
    /dev/msdosfs/BACKOTTER and its ident, the ESP by MBR slice 1, behind
    bs1-lane's guard, and the reboot by daemon(8) and shutdown -r."""

    def setUp(self):
        super().setUp()
        t, b = self.t, self.bin
        text = (BS1 / "bs1-to-stick").read_text()
        self.assertIn("BSD_CONFIG=/dev/msdosfs/BACKOTTER\n", text)
        text = text.replace("BSD_CONFIG=/dev/msdosfs/BACKOTTER\n", f"BSD_CONFIG={t}/dev/msdosfs/BACKOTTER\n")
        exe(self.here / "bs1-to-stick", text)
        (t / "dev/msdosfs").mkdir(parents=True)
        (t / "dev/msdosfs/BACKOTTER").touch()
        (self.here / "bs1-common").write_text(f"""set -uo pipefail
OSTYPE=freebsd15.0
HERE={self.here}
LOG=/dev/null STEP=to-stick INTERNAL_SERIAL=X STICK_SERIAL=STICK001
say() {{ printf '%s\\n' "$*"; }}
die() {{ say "STOPPED: $*"; exit 1; }}
same_bytes() {{ cmp -s "$1" "$2"; }}
internal_disk() {{ echo nda0; }}
disk_of() {{ echo da1; }}
bsd_umass() {{ [ ! -e {t}/not-usb ]; }}
bsd_ident() {{ cat {t}/ident 2>/dev/null || echo STICK001; }}
bsd_scheme() {{ echo MBR; }}
bsd_provider() {{ case $1 in */BACKOTTER) echo da1s3 ;; *) echo "${{1#/dev/}}" ;; esac; }}
bsd_mounts() {{ cat {t}/mount-p 2>/dev/null; }}
""" + bsd_function("bsd_entries_named"))
        exe(self.here / "bs1-lane", f'#!/bin/sh\necho "lane $*" >>{t}/lane.log\n[ ! -e {t}/guard-fails ]\n')
        for f in ("blkid", "lsblk", "findmnt", "python3"):
            (b / f).unlink()
        exe(b / "sysctl", f'#!/bin/sh\n[ "$*" = "-n machdep.bootmethod" ] && {{ cat {t}/bootmethod 2>/dev/null || echo UEFI; }}\n')
        exe(b / "fstyp", '#!/bin/sh\n[ "$1" = /dev/da1s1 ] && echo msdosfs\n')
        exe(b / "mount", f"""#!/bin/sh
echo "mount $*" >>{t}/mounts
for a; do dev=$tgt; tgt=$a; done
case $dev in
*/msdosfs/BACKOTTER) [ ! -e {t}/mount-fails ] || exit 32; cp -R {t}/backotter-part/. "$tgt"/ ;;
/dev/da1s1) mkdir -p "$tgt/EFI/BOOT" && : >"$tgt/EFI/BOOT/BOOTX64.EFI" ;;
/dev/da1s2a) [ ! -e {t}/ufs-fails ] || exit 32
    mkdir -p "$tgt/boot" && tail -c +{self.CONF_AT + 1} {t}/da1s2a | head -c "$(cat {t}/conf-size)" >"$tgt/boot/loader.conf" ;;
*) exit 32 ;;
esac
""")
        # The stick's slice 2, by its name in /dev, and what stands in for its UFS.
        exe(b / "python3", f"""#!/bin/sh
a=$1 dev=$2; shift 2
[ "$dev" = /dev/da1s2a ] || exit 9
exec {sys.executable} "$a" {t}/da1s2a "$@"
""")
        self.slice2(self.OLD_CONF)
        self.state = t / "efi-state.json"
        self.efi_state(entries={"0001": {"desc": "FreeBSD"}, "0000": {"desc": "UiApp"},
                                "0003": {"desc": "BKO rescue", "active": False},
                                "0004": {"desc": "BKO rescue"}},
                       order=["0001", "0003", "0000"])
        exe(b / "efibootmgr", FAKE_EFIBOOTMGR % {"py": sys.executable, "state": str(self.state), "log": str(t / "efi.log")})
        exe(b / "daemon", f'#!/bin/sh\necho "daemon $*" >>{t}/reboot.log\n')

    # Over a block's edge, and the value with it ("N" in one, "O" in the next).
    CONF_AT = 3 * 4096 - len('x="1"\nautoboot_delay="10"\nbko_menu_delay="N')
    OLD_CONF = b'x="1"\nautoboot_delay="10"\n'
    WAITS = b'x="1"\n' + (BS1.parents[2] / "stick/freebsd/boot-tail.release").read_bytes()

    def slice2(self, conf, more=b""):
        (self.t / "conf-size").write_text(str(len(conf)))
        (self.t / "da1s2a").write_bytes((b"\xa5" * self.CONF_AT + conf + b"\x5a" * (2 << 20) + more).ljust(3 << 20, b"\0"))

    def test_a_stick_that_waits_gets_a_countdown(self):
        self.stick_keys()
        self.slice2(self.WAITS)
        old = (self.t / "da1s2a").read_bytes()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("BackShot1 gave this stick a countdown of 10 s", r.stdout)
        self.assertIn("until the image is written to the stick anew", r.stdout)
        new = (self.t / "da1s2a").read_bytes()
        self.assertEqual(new, old.replace(b'bko_menu_delay="NO"', b'bko_menu_delay="10"'))
        self.assertEqual(sum(a != b for a, b in zip(old, new)), 2)
        self.assertEqual(self.st()["next"], "0002")
        self.assertNotIn("rw", "".join(m for m in self.mounts() if "da1s2a" in m))
        self.assert_clean()
        # Again: nothing to do.
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("counts down 10 s by itself already", r.stdout)
        self.assertEqual((self.t / "da1s2a").read_bytes(), new)

    def test_an_older_image_is_left_as_it_is(self):
        self.stick_keys()
        old = (self.t / "da1s2a").read_bytes()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("from before the menu that waits for a key.  Nothing written there", r.stdout)
        self.assertEqual((self.t / "da1s2a").read_bytes(), old)

    def test_the_countdown_can_t_be_set(self):
        self.stick_keys()
        mounted = f"/dev/da1s2a {self.t}/media ufs ro 0 0\n"
        for name, conf, more, mount_p, why in (
                ("another end", self.WAITS + b'y="2"\n', b"", "", "doesn't end as its image's does"),
                ("another value", self.WAITS.replace(b'"NO"', b'"no"'), b"", "", "doesn't end as its image's does"),
                ("in two places", self.WAITS, self.WAITS, "", "its text is in 2 places"),
                ("mounted", self.WAITS, b"", mounted, "unmount it")):
            with self.subTest(name):
                self.slice2(conf, more)
                if mount_p:
                    (self.t / "mount-p").write_text(mount_p)
                    (self.t / "media/boot").mkdir(parents=True)
                    (self.t / "media/boot/loader.conf").write_bytes(conf)
                old = (self.t / "da1s2a").read_bytes()
                r = self.run_it()
                self.stopped_unchanged(r, "BootNext is left alone")
                self.assertIn(why, r.stdout + r.stderr)
                self.assertEqual((self.t / "da1s2a").read_bytes(), old)
        (self.t / "mount-p").unlink()
        (self.t / "ufs-fails").touch()
        self.stopped_unchanged(self.run_it(), "can't mount /dev/da1s2a")

    def efi_state(self, **st):
        self.state.write_text(json.dumps(st))

    def st(self):
        return json.loads(self.state.read_text())

    def run_it(self, **extra):
        env = {"PATH": f"{self.bin}:{self.sys_bin}", "LC_ALL": "C", "TMPDIR": str(self.t / "tmp"), **extra}
        return subprocess.run([BASH, str(self.here / "bs1-to-stick")], capture_output=True, text=True,
                              timeout=30, env=env)

    def assert_clean(self):
        mounts = self.mounts()
        self.assertEqual(sum(m.startswith("mount ") for m in mounts),
                         sum(m.startswith("umount ") for m in mounts), mounts)
        self.assertIn(f"mount -t msdosfs -o ro,nosuid,noexec {self.t}/dev/msdosfs/BACKOTTER", mounts[0])
        self.assert_no_temp()

    def test_keys_present_proceeds(self):
        self.stick_keys()
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("has the SSH keys", r.stdout)
        self.assertEqual((self.t / "lane.log").read_text(), "lane guard --lane\n")
        st = self.st()
        # The stale entries gone, the new one at the lowest free number, active,
        # out of BootOrder, and BootNext.
        self.assertEqual(sorted(st["entries"]), ["0000", "0001", "0002"])
        new = st["entries"]["0002"]
        self.assertEqual(new["desc"], "BKO rescue")
        self.assertTrue(new["active"])
        self.assertTrue(new["path"].endswith("/EFI/BOOT/BOOTX64.EFI"), new)
        self.assertEqual(st["order"], ["0001", "0000"])
        self.assertEqual(st["next"], "0002")
        calls = self.efi_calls().splitlines()
        # Both stale ones, in BootOrder or not (only -v lists the latter).
        self.assertEqual(calls[:2], ["-B -b 0003", "-B -b 0004"])
        self.assertTrue(calls[2].startswith("-a -c -l ") and calls[2].endswith(" -L BKO rescue"), calls)
        self.assertEqual(calls[3:], ["-o 0001,0000", "-n -b 0002"])
        self.assertIn("BootNext : 0002", r.stdout)
        self.assertIn("rebooting into the stick (/dev/da1s1, \\EFI\\BOOT\\BOOTX64.EFI), once", r.stdout)
        self.assertEqual(self.reboots(), "daemon -f /bin/sh -c sleep 2; exec /sbin/shutdown -r now\n")
        self.assertIn("mount -t msdosfs -o ro /dev/da1s1", "\n".join(self.mounts()))
        self.assert_clean()

    def test_twice_makes_one_entry(self):
        self.stick_keys()
        for _ in range(3):
            self.assertEqual(self.run_it().returncode, 0)
        st = self.st()
        self.assertEqual([e["desc"] for e in st["entries"].values()].count("BKO rescue"), 1)
        self.assertEqual(st["order"], ["0001", "0000"])

    def stopped_unchanged(self, r, why):
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn(why, r.stdout)
        self.assertEqual(self.efi_calls(), "", "efibootmgr changed something")
        self.assertEqual(self.reboots(), "")
        self.assert_no_temp()

    def test_guard_refuses(self):
        self.stick_keys()
        (self.t / "guard-fails").touch()
        self.stopped_unchanged(self.run_it(), "bs1-lane's guard refused: BootNext is left alone")
        self.assertEqual(self.mounts(), [])

    def test_stick_switch_is_the_linux_lanes(self):
        self.stick_keys()
        self.stopped_unchanged(self.run_it(STICK_SWITCH="yes"), "STICK_SWITCH is the Linux lane's")
        self.assertFalse((self.t / "lane.log").exists())

    def test_not_uefi(self):
        (self.t / "bootmethod").write_text("BIOS\n")
        self.stopped_unchanged(self.run_it(), "this system wasn't booted by UEFI")
        self.assertFalse((self.t / "lane.log").exists())

    def test_not_the_sticks_ident(self):
        self.stick_keys()
        (self.t / "ident").write_text("012345678921\n")
        self.stopped_unchanged(self.run_it(), "whose ident 012345678921 isn't the stick's, STICK001")
        self.assertEqual(self.mounts(), [])

    def test_not_usb(self):
        self.stick_keys()
        (self.t / "not-usb").touch()
        self.stopped_unchanged(self.run_it(), "BACKOTTER is on da1, which isn't a USB disk")

    def test_reflashed_stick_stops(self):
        self.stick_keys(auth=False, host=False)
        r = self.run_it()
        self.stopped_unchanged(r, "BootNext is left alone")
        self.assertIn("no backotter/authorized_keys", r.stdout)
        self.assert_clean()

    def test_mounted_stick_and_esp_are_read_where_they_are(self):
        self.stick_keys()
        at = self.t / "media" / "B K O"
        shutil.copytree(self.part.parent, at)
        esp = self.t / "media" / "E S P"
        (esp / "efi/boot").mkdir(parents=True)
        (esp / "efi/boot/bootx64.efi").touch()
        enc = lambda p: str(p).replace(" ", "\\040")
        (self.t / "mount-p").write_text(f"/dev/da1s3\t{enc(at)}\tmsdosfs\trw\t0\t0\n/dev/da1s1\t{enc(esp)}\tmsdosfs\trw\t0\t0\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"is mounted at {at} already", r.stdout)
        self.assertEqual([m for m in self.mounts() if "-t ufs -o ro /dev/da1s2a" not in m and "umount" not in m], [])
        self.assertEqual(self.st()["entries"]["0002"]["path"], f"{esp}/efi/boot/bootx64.efi")
        self.assert_no_temp()

    def test_firmware_drops_the_new_entry(self):
        self.stick_keys()
        st = self.st()
        st["drop-create"] = True
        self.efi_state(**st)
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("the firmware didn't keep the new entry", r.stdout)
        self.assertNotIn("next", self.st())
        self.assertEqual(self.reboots(), "")
        self.assert_clean()


class RescueEntry(StickFakes):
    """bs1-rescue-entry, on the Linux stick at `backshot1 reboot` (no
    STICK_SWITCH): bs1-to-stick's "BKO rescue" entry for this stick's ESP
    deleted by bs1-efi delete LABEL PARTITION, the stick found as bs1-to-stick
    finds it; another entry of that description, and bs1-restore's BootNext,
    stay."""

    GUID = "4f6b0a52-6c1e-4d2b-9a77-0123456789ab"

    def setUp(self):
        super().setUp()
        t, b = self.t, self.bin
        text = (BS1 / "bs1-rescue-entry").read_text()
        self.assertIn("/sys/firmware/efi", text)
        exe(self.here / "bs1-rescue-entry", text.replace("/sys/", f"{t}/sys/"))
        (self.here / "bs1-efi").write_text((BS1 / "bs1-efi").read_text().replace('SYS = "/sys"', f'SYS = "{t}/sys"'))
        # sysfs as the kernel has it, for bs1-efi's HD() node: the stick sdz
        # and its ESP sdz2 (bs1-to-stick's /sys/class/block/sdz2/partition too).
        shutil.rmtree(t / "sys/class/block/sdz2")
        disk = t / "sys/devices/pci0000:00/usb1/sdz"
        (disk / "queue").mkdir(parents=True)
        (disk / "queue/logical_block_size").write_text("512\n")
        for f, v in (("partition", 2), ("start", 2048), ("size", 65536)):
            (disk / "sdz2").mkdir(exist_ok=True)
            (disk / "sdz2" / f).write_text(f"{v}\n")
        (t / "sys/class/block/sdz").symlink_to(disk)
        (t / "sys/class/block/sdz2").symlink_to(disk / "sdz2")
        (b / "lsblk").rename(b / "lsblk.stick")
        exe(b / "lsblk", f"""#!/bin/sh
case "$*" in
"-ndo PTTYPE,PARTUUID /dev/sdz2") echo "gpt {self.GUID}" ;;
*) exec {b}/lsblk.stick "$@" ;;
esac
""")
        self.vars = t / "efivars"
        self.vars.mkdir()

    def entry(self, n, label, guid=None, num=2):
        dp = b""
        if guid:
            dp = struct.pack("<BBHIQQ16sBB", 4, 1, 42, num, 2048, 65536, uuid.UUID(guid).bytes_le, 2, 2)
        dp += b"\x7f\xff\x04\x00"
        self.var(f"Boot{n:04X}").write_bytes(struct.pack("<IIH", 7, 1, len(dp)) + (label + "\0").encode("utf-16-le") + dp)

    def var(self, name):
        return self.vars / f"{name}-8be4df61-93ca-11d2-aa0d-00e098032b8c"

    def entry_run(self, *args, **extra):
        env = {"PATH": f"{self.bin}:{self.sys_bin}", "LC_ALL": "C", "TMPDIR": str(self.t / "tmp"),
               "BS1_EFIVARS": str(self.vars), **extra}
        return subprocess.run([BASH, str(self.here / "bs1-rescue-entry"), *args], capture_output=True, text=True, timeout=30, env=env)

    def test_bs1_efi_delete_for_the_sticks_esp(self):
        self.assertIn('\nLABEL="BKO rescue"', (BS1 / "bs1-rescue-entry").read_text())
        r = self.entry_run()
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        self.assertEqual(self.efi_calls("efivarfs.log"), f"{self.here}/bs1-efi delete BKO rescue /dev/sdz2\n")
        self.assertIn('no "BKO rescue" entry for the stick\'s ESP (/dev/sdz2) is left in the firmware', r.stdout)
        # It neither mounts nor writes anything of the stick's, nor reboots.
        self.assertEqual((self.mounts(), self.efi_calls(), self.reboots()), ([], "", ""))
        self.assert_no_temp()

    def test_the_firmware_after(self):
        """For real, through bs1-efi on a fake efivarfs."""
        (self.t / "real-efi").touch()
        num = lambda n: struct.pack("<IH", 7, n)
        self.entry(1, "debian")
        self.entry(2, "BKO rescue", self.GUID)                                       # this stick's
        self.entry(3, "BKO rescue", "0e5c3a61-0000-4000-8000-000000000001")          # another's
        self.entry(4, "BKO restored", self.GUID)
        self.entry(5, "BKO rescue", self.GUID, num=1)                                # its other partition
        self.var("BootOrder").write_bytes(num(1))
        self.var("BootNext").write_bytes(num(4))                                     # bs1-restore's
        r = self.entry_run()
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        self.assertIn("deleted Boot0002 (BKO rescue)", r.stdout)
        for n in (3, 5):
            self.assertIn(f"kept Boot000{n} (BKO rescue): it names another partition than /dev/sdz2", r.stdout)
        self.assertEqual(sorted(p.name.split("-")[0] for p in self.vars.iterdir()),
                         ["Boot0001", "Boot0003", "Boot0004", "Boot0005", "BootNext", "BootOrder"])
        self.assertEqual((self.var("BootOrder").read_bytes(), self.var("BootNext").read_bytes()), (num(1), num(4)))
        # Again: nothing left to delete, nothing changed.
        r = self.entry_run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertNotIn("deleted", r.stdout)

    def test_refusals(self):
        """Exit 1, saying why, and bs1-efi not run: no ESP, two sticks, STICK_SERIAL's not here."""
        for touch, extra, why in (("no-esp", {}, "/dev/sdz has no vfat partition labelled ESP: no entry deleted"),
                                  ("second-stick", {}, "2 BackOtter sticks are plugged in"),
                                  (None, {"STICK_SERIAL": "NOPE"}, "has serial NOPE")):
            with self.subTest(why=why):
                if touch:
                    (self.t / touch).touch()
                r = self.entry_run(**extra)
                if touch:
                    (self.t / touch).unlink()
                self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
                self.assertIn(why, r.stdout)
                self.assertEqual(self.efi_calls("efivarfs.log"), "")

    def test_bs1_efi_fails(self):
        (self.t / "efi-fails").touch()
        r = self.entry_run()
        self.assertEqual(r.returncode, 1)
        self.assertIn('the "BKO rescue" entry for /dev/sdz2 may still be in the firmware (bs1-efi, above)', r.stdout)

    def test_not_uefi(self):
        shutil.rmtree(self.t / "sys/firmware")
        r = self.entry_run()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("wasn't booted by UEFI: no boot entry to delete", r.stdout)
        self.assertEqual(self.efi_calls("efivarfs.log"), "")

    def test_usage(self):
        self.assertEqual(self.entry_run("now").returncode, 2)
        self.assertEqual(self.efi_calls("efivarfs.log"), "")


if __name__ == "__main__":
    unittest.main()
