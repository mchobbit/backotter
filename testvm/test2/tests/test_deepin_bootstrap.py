"""deepin-bootstrap.sh (testvm/realworld: deepin 25.3.0 community, the
immutable deepin-immutable system, on the Thinkpad, the Lenovo A100, from the
rescue stick, with deepin's own installer backend in a chroot of the ISO's
live root) and its QEMU rehearsal: the arguments, the pins, and the
installer's rules as the script's own functions run them from its text: the
partition plan deepin's GUI writes for deepin-installer-parted (full disk,
and full disk encryption: LUKS2 "System" holding one VG with SWAP, Roota and
_dde_data), the swap size, the settings the GUI's pages set, the oem hook
04_set_kernel's rewrite, root's home from the installed fstab, crypttab's
one line, the passphrase file's shape.  The rehearsal: its arguments, its
port, its drive, its checks.  No root, no disk: the script stops at its root
check.  Runs on bash 3.2.  Not yet rehearsed (docs/design/deepin.md)."""

import json
import math
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("deepin-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "deepin-bootstrap.sh"
QEMU = TESTVM / "realworld" / "deepin-bootstrap-qemu.sh"
BASH = shutil.which("bash")
TEXT = SCRIPT.read_text()
QTEXT = QEMU.read_text()
ISO = "/mnt/bs1-backup/backshot1/deepin/deepin-desktop-community-25.3.0-amd64.iso"
KEYS = "/mnt/bs1-backup/backshot1/keys"
MIB = 1024 * 1024


def function(name, text=TEXT):
    """NAME's text from a bash file: one line `NAME() { ...; }`, or from
    `NAME() {` to the first `}` alone on a line (a heredoc's PY line ends a
    heredoc, not the function, so those run to `^}` after it)."""
    m = (re.search(rf"^{re.escape(name)}\(\) {{ .*; }}\n", text, re.M)
         or re.search(rf"^{re.escape(name)}\(\) {{[^\n]*\n(?:.*?<<'PY'\n.*?^PY\n)?.*?^}}\n", text, re.M | re.S))
    assert m, f"no function {name}"
    return m.group(0)


def pinned(name):
    m = re.search(rf"^{name}=(\S+)$", TEXT, re.M)
    assert m, f"no {name}= in deepin-bootstrap.sh"
    return m.group(1)


CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("EFI_MIB", "BOOT_MIB", "ROOTA_MIB", "SWAP_MAX_MIB", "CRYPT_MAP"))
FUNCTIONS = ["die", "check_passphrase", "swap_mib", "partition_policy", "installer_settings", "set_kernel_rewrite",
             "root_home", "crypttab_ok"]


class Base(unittest.TestCase):
    def sh(self, body, stdin=None):
        script = "set -euo pipefail\n" + CONSTANTS + "".join(function(f) for f in FUNCTIONS) + body
        r = subprocess.run([BASH, "-c", script], capture_output=True, text=True, input=stdin, timeout=60)
        return r.returncode, r.stdout, r.stderr

    def out(self, body, stdin=None):
        rc, out, err = self.sh(body, stdin)
        self.assertEqual(rc, 0, err)
        return out


class Arguments(unittest.TestCase):
    """Everything before the root check: a good command line gets as far as
    "run it as root", a bad one stops with its reason first."""

    def run_script(self, *args):
        r = subprocess.run([BASH, str(SCRIPT), *args], capture_output=True, text=True, timeout=30)
        return r.returncode, r.stdout + r.stderr

    def accepted(self, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertIn("run it as root", out)

    def refused(self, want, *args):
        rc, out = self.run_script(*args)
        self.assertEqual(rc, 1, out)
        self.assertNotIn("run it as root", out)
        self.assertIn(want, out)

    def test_good_command_lines(self):
        self.accepted("S7XMNF0Y787118", ISO, KEYS)
        self.accepted("--luks", "S7XMNF0Y787118", ISO, KEYS, "thinkpad")
        self.accepted("--luks", "BKODEEPINTEST", ISO, KEYS, "deepintest", "Asia/Shanghai")
        self.accepted("BKODEEPINTEST", ISO, KEYS, "deepintest", "America/Argentina/Buenos_Aires")

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "--luks")
        self.refused("usage:", "S7XMNF0Y787118", ISO)
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS, "thinkpad", "Europe/Paris", "extra")
        self.refused("isn't a disk serial", "S7X MNF", ISO, KEYS)
        self.refused("isn't a disk serial", "S7X;rm", ISO, KEYS)
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "Thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "-thinkpad")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "think.pad")
        self.refused("isn't a time zone's name", "S7XMNF0Y787118", ISO, KEYS, "thinkpad", "../etc")
        self.refused("isn't a time zone's name", "S7XMNF0Y787118", ISO, KEYS, "thinkpad", "Europe/Paris;x")
        self.refused("not deepin-desktop-community-25.3.0-amd64.iso", "S7XMNF0Y787118", "/x/deepin-25.2.iso", KEYS)


class Pins(unittest.TestCase):
    def test_iso(self):
        self.assertEqual(pinned("ISO_SHA256"), "580b40c25ab5c437581db27dbd0fa3157499145e76dfcfefa0ec3c69ff3fe4ef")
        self.assertEqual(pinned("ISO_NAME"), "deepin-desktop-community-25.3.0-amd64.iso")

    def test_installer_sizes_and_names(self):
        # default_settings.ini, configs/os/Desktop/x86.ini, the ISO's oem/settings.ini.
        self.assertEqual((pinned("EFI_MIB"), pinned("BOOT_MIB"), pinned("ROOTA_MIB"), pinned("SWAP_MAX_MIB")),
                         ("300", "4096", "23552", "16384"))
        self.assertEqual(pinned("CRYPT_MAP"), "luks_crypt0")
        self.assertEqual(pinned("KERNEL_SERIES"), "6.18")
        self.assertRegex(TEXT, r"(?m)^LIVE=/usr/lib/live/mount/medium +# the installer's DI_LIVE_DIR_ENV$")
        self.assertEqual(pinned("CONF"), "/etc/deepin-installer/deepin-installer.conf")
        self.assertIn('"DI_DISK_CRYPT_ALGORITHM_CONFIG:--pbkdf-memory 512000 --pbkdf pbkdf2 --key-size 256"', TEXT)

    def test_live_cmdline_is_the_isos_618_install_entry(self):
        m = re.search(r'^LIVE_CMDLINE="([^"]*)"$', TEXT, re.M)
        self.assertEqual(m.group(1), "BOOT_IMAGE=/live/vmlinuz.efi boot=live union=overlay livecd-installer "
                                     "locales=zh_CN.UTF-8 console=tty splash --")


class Swap(Base):
    def test_getswapsize(self):
        for kb in (8044960, 16 * 1024 * 1024, 4 * 1024 * 1024, 64 * 1024 * 1024, 1024):
            m = kb // 1024
            want = min(m + int(math.sqrt(m * 1024) + 0.5), 16384)
            self.assertEqual(self.out(f"swap_mib {kb} $SWAP_MAX_MIB"), f"{want}\n", kb)
        self.assertEqual(self.out("swap_mib 8044960 $SWAP_MAX_MIB"), "10692\n")
        self.assertEqual(self.out("swap_mib 67108864 $SWAP_MAX_MIB"), "16384\n")


class Policy(Base):
    def policy(self, mode, sectors, ss, swap=10692, vg="vg1765000000"):
        return json.loads(self.out(f"partition_policy {mode} /dev/nvme0n1 {sectors} {ss} "
                                   f"$EFI_MIB $BOOT_MIB {swap} $ROOTA_MIB {vg}"))

    def last_usable(self, sectors, ss):
        return sectors - 1 - (1 + (16384 + ss - 1) // ss)

    def check_parts(self, parts, sectors, ss, labels):
        self.assertEqual([p["label"] for p in parts], labels)
        mib = MIB // ss
        self.assertEqual(parts[0]["startPoint"], mib)
        for a, b in zip(parts, parts[1:]):
            self.assertEqual(b["startPoint"], a["endPoint"] + 1)
        for p in parts:
            self.assertEqual(p["startPoint"] % mib, 0, p["label"])
            self.assertEqual((p["type"], p["operate"], p["partType"], p["isneedformat"]), ("partition", "new", "primary", True))
            self.assertEqual((p["sectorSize"], p["device"], p["cryptPassword"]), (ss, "/dev/nvme0n1", ""))
        self.assertEqual(parts[-1]["endPoint"], self.last_usable(sectors, ss))
        self.assertEqual((parts[0]["filesystem"], parts[0]["mountPoint"], parts[0]["size"]), ("vfat", "/boot/efi", 300))
        self.assertEqual((parts[1]["filesystem"], parts[1]["mountPoint"], parts[1]["size"]), ("ext4", "/boot", 4096))
        self.assertEqual(parts[1]["endPoint"] + 1 - parts[1]["startPoint"], 4096 * mib)

    def test_full_disk_encryption(self):
        for ss in (512, 4096):
            sectors = 80 * 1024 * MIB // ss
            ops = self.policy(2, sectors, ss)
            self.assertEqual([o["type"] for o in ops], ["disk", "partition", "partition", "partition", "VG", "LVM", "LVM", "LVM"])
            self.assertEqual({k: ops[0][k] for k in ("operate", "device", "diskType")},
                             {"operate": "edit", "device": "/dev/nvme0n1", "diskType": "gpt"})
            parts = ops[1:4]
            self.check_parts(parts, sectors, ss, ["EFI", "Boot", "System"])
            self.assertEqual((parts[2]["filesystem"], parts[2]["mountPoint"]), ("crypto_luks", ""))
            vg = ops[4]
            self.assertEqual((vg["name"], vg["pv"], vg["size"]), ("vg1765000000", [parts[2]["id"]], parts[2]["size"]))
            lvs = ops[5:]
            self.assertEqual([(l["name"], l["label"], l["filesystem"], l["mountPoint"]) for l in lvs],
                             [("SWAP", "SWAP", "linux-swap", "swap"), ("Roota", "Roota", "ext4", "/"),
                              ("_dde_data", "_dde_data", "ext4", "/persistent")])
            self.assertEqual([l["vg"] for l in lvs], ["vg1765000000"] * 3)
            self.assertEqual((lvs[0]["size"], lvs[1]["size"]), (10692, 23552))
            self.assertEqual(sum(l["size"] for l in lvs), parts[2]["size"])
            ids = [o["id"] for o in ops[1:]]
            self.assertEqual(len(set(ids)), len(ids))
            self.assertTrue(all(re.fullmatch(r"\{[0-9a-f-]{36}\}", i) for i in ids))

    def test_full_disk(self):
        for ss in (512, 4096):
            sectors = 120 * 1024 * MIB // ss
            ops = self.policy(0, sectors, ss, vg="none")
            self.assertEqual([o["type"] for o in ops], ["disk"] + ["partition"] * 5)
            parts = ops[1:]
            self.check_parts(parts, sectors, ss, ["EFI", "Boot", "SWAP", "Roota", "_dde_data"])
            self.assertEqual([(p["filesystem"], p["mountPoint"], p["size"]) for p in parts[2:4]],
                             [("linux-swap", "swap", 10692), ("ext4", "/", 23552)])
            self.assertEqual((parts[4]["filesystem"], parts[4]["mountPoint"]), ("ext4", "/persistent"))

    def test_no_secret_in_the_plan(self):
        ops = self.policy(2, 80 * 1024 * MIB // 512, 512)
        self.assertTrue(all(o.get("cryptPassword", "") == "" for o in ops))
        self.assertTrue(all(not o.get("isCrypt", False) for o in ops))

    def test_refusals(self):
        rc, _, err = self.sh("partition_policy 1 /dev/sda 167772160 512 300 4096 10692 23552 vg1")
        self.assertNotEqual(rc, 0)
        self.assertIn("MODE is 0 or 2", err)
        for mode in (0, 2):
            rc, _, err = self.sh(f"partition_policy {mode} /dev/sda {30 * 1024 * MIB // 512} 512 300 4096 10692 23552 vg1")
            self.assertNotEqual(rc, 0, mode)
            self.assertIn("too small", err)


class Settings(Base):
    def test_installer_settings(self):
        lines = self.out("installer_settings 2 /dev/nvme0n1 thinkpad Europe/Paris bko").splitlines()
        kv = dict(l.split("\t", 1) for l in lines)
        self.assertEqual(len(kv), len(lines))
        self.assertEqual(lines[0], "DI_INSTALL_MODE\tauto-no-first-boot")
        self.assertEqual({k: kv[k] for k in ("DI_PARTITION_TYPE", "DI_DEVICE_LIST", "DI_HOSTNAME", "DI_TIMEZONE", "DI_USERNAME")},
                         {"DI_PARTITION_TYPE": "2", "DI_DEVICE_LIST": "/dev/nvme0n1", "DI_HOSTNAME": "thinkpad",
                          "DI_TIMEZONE": "Europe/Paris", "DI_USERNAME": "bko"})
        # The departures for the rescue's sake (docs/design/deepin.md).
        for k in ("DI_USE_RTC_TIME_CONFIG", "DI_IS_SAVE_AUTHORIZED_DATA_CONFIG", "DI_PASSWORD_ENCRYPTION_CONFIG",
                  "DI_IS_AUTO_DECRYPT"):
            self.assertEqual(kv[k], "false", k)
        self.assertEqual((kv["DI_IMMUTABLE_SYSTEM"], kv["DI_BOOTLOADER_IS_EFI"]), ("true", "true"))
        self.assertEqual(kv["DI_LAYOUT_VARIANT"], "")
        self.assertFalse([k for k in kv if "PASSWORD" in k and k != "DI_PASSWORD_ENCRYPTION_CONFIG"])

    def test_secrets_reach_the_config_on_stdin(self):
        self.assertIn("printf 'DI_PASSWORD\\t%s\\n'", TEXT)
        self.assertIn("printf 'DI_CRYPT_PASSWORD\\t%s\\n' \"$(base64 -w 0 <\"$KEY\")\"", TEXT)
        self.assertIn("| deepin_sh 'while IFS=$(printf \"\\t\") read -r k v; do installer_set \"$k\" \"$v\"; done'", TEXT)

    def test_hooks_run_in_the_guis_order(self):
        self.assertIn("find \"$d\" -mindepth 1 -maxdepth 1 ! -name '.*' | LC_ALL=C sort -f", TEXT)
        self.assertIn('bash "$DI_INSTALL_TOOLS_DIR_ENV/scripts/hook_manager.sh" "$job"', TEXT)
        self.assertIn("IFS=';' read -ra steps <<<\"$(installer_get DI_HOOKS_LIST)\"", TEXT)
        self.assertLess(TEXT.index("deepin_sh 'init_workspace; init_hookslist'"), TEXT.index("set_kernel_rewrite \"$KVER\""))
        self.assertLess(TEXT.index("set_kernel_rewrite \"$KVER\""), TEXT.index("in_r bash /run/bko-run-hooks.sh"))


class Kernel(Base):
    JOB = ("#!/bin/bash\nkernel=`uname -r`\nif [[ $kernel == 6.18* ]]; then\n"
           "    apt-get purge -y linux-image-6.6.159-amd64-desktop-hwe\nfi\n")

    def test_rewrite(self):
        out = self.out("set_kernel_rewrite 6.18.56-amd64-desktop-rolling", self.JOB)
        self.assertEqual(out, self.JOB.replace("kernel=`uname -r`", "kernel=6.18.56-amd64-desktop-rolling"))

    def test_not_the_isos_job(self):
        rc, _, err = self.sh("set_kernel_rewrite 6.18.56-amd64-desktop-rolling", "#!/bin/bash\nkernel=$(uname -r)\n")
        self.assertEqual(rc, 1)
        self.assertIn("not the ISO's", err)


class Tabs(Base):
    def test_root_home(self):
        fstab = ("UUID=1 / ext4 rw 0 1\nUUID=2 /persistent ext4 rw 0 2\n"
                 "/persistent/home /home none defaults,bind 0 0\n/persistent/root /root none defaults,bind 0 0\n")
        self.assertEqual(self.out("root_home", fstab), "/persistent/root\n")
        self.assertEqual(self.out("root_home", "UUID=1 / ext4 rw 0 1\n"), "/root\n")
        self.assertEqual(self.out("root_home", "/x /root none defaults 0 0\n"), "/root\n")

    def test_crypttab(self):
        u = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0"
        good = f"luks_crypt0 UUID={u}  none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n"
        self.assertEqual(self.sh("crypttab_ok $CRYPT_MAP", "# a comment\n\n" + good)[0], 0)
        for bad in (good.replace("luks_crypt0", "luks_crypt1"), good.replace("none", "/key"),
                    good.replace(",keyscript=/lib/usec-crypt-kit/usec-askpass", ""), good.replace(u, "x")):
            self.assertNotEqual(self.sh("crypttab_ok $CRYPT_MAP", bad)[0], 0, bad)

    def test_rehearsal_crypttab_pattern_is_the_scripts(self):
        mine = re.search(r'grep -qxE "(\$1 UUID=[^"]*)"', function("crypttab_ok")).group(1).replace("$1", "luks_crypt0")
        theirs = re.search(r"echo '\^([^']*)\$'", function("want_crypttab", QTEXT)).group(1)
        self.assertEqual(mine, theirs)


class Passphrase(Base):
    def check(self, data):
        with tempfile.NamedTemporaryFile("wb", delete=False) as f:
            f.write(data)
        self.addCleanup(os.unlink, f.name)
        rc, out, err = self.sh(f"check_passphrase {f.name}; echo good")
        return rc, out + err

    def test_good(self):
        for p in (b"abcdefgh", b"correct horse battery staple", b"~!@#$%^&*()_+ {}\"`"):
            self.assertEqual(self.check(p), (0, "good\n"), p)

    def test_bad(self):
        for p, want in ((b"", "--luks needs the passphrase"), (b"abcdefgh\n", "ends with a newline"),
                        ("abcdéfgh".encode(), "printable ASCII"), (b"abcd\tefgh", "printable ASCII"),
                        (b"abc'defgh", "has a '")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            if p:
                self.assertNotIn(p.decode("latin-1").strip(), out.replace("deepin-bootstrap:", ""))


class Guards(unittest.TestCase):
    """The order of the dangerous steps, as text."""

    def code(self):
        return "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))

    def test_namespace_after_root_before_any_mount(self):
        c = self.code()
        root = c.index("run it as root")
        ns = c.index("exec unshare --mount --propagation private")
        self.assertLess(root, ns)
        self.assertLess(ns, c.index("mount -t tmpfs"))
        self.assertLess(ns, c.index("wipefs -a"))

    def test_disk_by_serial_checked_before_the_erase(self):
        c = self.code()
        erase = c.index("wipefs -a")
        for guard in ("disks have serial $SERIAL", "is a USB disk", "something on $DISK is mounted",
                      "the disk to erase", "SHA-256 is $sum"):
            self.assertLess(c.index(guard), erase, guard)

    def test_no_kill_by_name(self):
        self.assertNotRegex(self.code(), r"\b(pkill|killall|pgrep)\b")
        self.assertNotRegex(QTEXT, r"^[^#]*\b(pkill|killall|pgrep)\b")

    def test_cleanup_closes_the_volume(self):
        fn = function("cleanup")
        self.assertIn('cryptsetup close "$CRYPT_MAP"', fn)
        self.assertIn('vgchange -an "$VG"', fn)
        self.assertLess(fn.index("vgchange -an"), fn.index("cryptsetup close"))

    def test_passphrase_scrubbed_and_checked(self):
        c = self.code()
        self.assertIn('deepin-installer-config set "/target$CONF" "" DI_CRYPT_PASSWORD ""', c)
        self.assertLess(c.index("DI_CRYPT_PASSWORD \"\""), c.index("the passphrase is in: $leaks"))
        self.assertNotIn('$(cat "$KEY")', c)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_not_yet_rehearsed_said(self):
        self.assertIn("NOT YET REHEARSED", TEXT)
        self.assertIn("NOT YET RUN", QTEXT)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: deepin-bootstrap-qemu.sh TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_and_run(self):
        self.assertIn("P=$B/backshot1/deepin", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("deepin-bootstrap.sh --luks $SERIAL", QTEXT)
        self.assertIn("BKO-DEEPIN-INSTALL-OK", QTEXT)
        self.assertIn("BKO-DEEPIN-INSTALL-OK", TEXT)
        self.assertIn("cmp-run.sh --reserve 10 16", QTEXT)
        self.assertIn("WEAR_TAG=deepin:rehearse", QTEXT)
        self.assertIn("pick-host --reserve 10 16", QTEXT)

    def test_rehearsal_ssh_is_timed(self):
        self.assertIn('timeout --foreground "${ON_TIMEOUT:-900}" ssh', function("on", QTEXT))

    def test_rehearsal_passphrase_never_on_a_command_line(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertNotIn('$(cat "$PASS")', code)
        self.assertNotRegex(code, r"\$\(<\s*\"?\$PASS")
        self.assertIn('grep -rlaF -f /dev/stdin $* 2>/dev/null" <"$PASS"', function("no_leak", QTEXT))

    def test_rehearsal_port_is_its_own(self):
        port = re.search(r"^PORT=\$\{4:-(\d+)\}", QTEXT, re.M).group(1)
        for other in (TESTVM / "realworld").glob("*-bootstrap-qemu.sh"):
            if other != QEMU:
                self.assertNotRegex(other.read_text(), rf"(?m)^PORT=\$\{{\d:-{port}\}}", other.name)
        self.assertIn("is taken (another session's VM?)", function("vm", QTEXT))


if __name__ == "__main__":
    unittest.main()
