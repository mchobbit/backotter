"""deepin-bootstrap.sh (testvm/realworld: deepin 25.3.0 community, the
immutable deepin-immutable system, on the A100, from the
rescue stick, with deepin's own installer backend in a chroot of the ISO's
live root) and its QEMU rehearsal: the arguments, the pins, and the
installer's rules as the script's own functions run them from its text: the
partition plan deepin's GUI writes for deepin-installer-parted (full disk,
and full disk encryption: LUKS2 "System" holding one VG with SWAP, Roota and
_dde_data), the swap size, the settings the GUI's pages set, the oem hook
04_set_kernel's rewrite, root's home from the installed fstab, crypttab's
one line, the passphrase file's shape.  The rehearsal: its arguments, its
port, its drive, its checks, and --plain (no encryption).  No root, no disk: the script stops at its root
check.  Runs on bash 3.2.  Rehearsed in QEMU (docs/design/deepin.md)."""

import importlib.util
import json
import math
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import shtools  # noqa: E402

if os.geteuid() == 0:
    # A run past the root check erases a disk.
    raise unittest.SkipTest("deepin-bootstrap.sh's tests don't run as root")

TESTVM = Path(__file__).resolve().parents[2]
SCRIPT = TESTVM / "realworld" / "deepin-bootstrap.sh"
QEMU = TESTVM / "realworld" / "deepin-bootstrap-qemu.sh"
BASH = shutil.which("bash")
# The hooks' ERR trap (BASH_ENV, set -E: BKO-ERR) fires in bash 4.4 and newer
# (deepin's 5), not in the Mac's 3.2.
BASH44 = shtools.bash(4, 4)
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


CRYPTTAB_LINE = "luks_crypt0 UUID=01234567-89ab-cdef-0123-456789abcdef  none luks,initramfs,keyscript=/lib/usec-crypt-kit/usec-askpass\n"
CONSTANTS = "".join(f"{n}={pinned(n)}\n" for n in ("EFI_MIB", "BOOT_MIB", "ROOTA_MIB", "SWAP_MAX_MIB", "CRYPT_MAP"))
FUNCTIONS = ["die", "check_passphrase", "swap_mib", "partition_policy", "installer_settings", "set_kernel_rewrite",
             "root_home", "crypttab_ok", "serial_disks", "swaps_outside", "swap_unit", "zram_forget",
             "host_swaps_off", "other_swaps",
             "host_swaps_back", "fstab_swaps", "has_step", "kernel_traces", "evidence", "take_apart", "closed_dirs", "open_dirs",
             "nvram_entry"]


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
        self.accepted("--luks", "S7XMNF0Y787118", ISO, KEYS, "a100")
        self.accepted("--luks", "BKODEEPINTEST", ISO, KEYS, "deepintest", "Asia/Shanghai")
        self.accepted("BKODEEPINTEST", ISO, KEYS, "deepintest", "America/Argentina/Buenos_Aires")

    def test_bad_command_lines(self):
        self.refused("usage:")
        self.refused("usage:", "--luks")
        self.refused("usage:", "S7XMNF0Y787118", ISO)
        self.refused("usage:", "S7XMNF0Y787118", ISO, KEYS, "a100", "Europe/Paris", "extra")
        self.refused("isn't a disk serial", "S7X MNF", ISO, KEYS)
        self.refused("isn't a disk serial", "S7X;rm", ISO, KEYS)
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "A100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "-a100")
        self.refused("isn't a plain host name", "S7XMNF0Y787118", ISO, KEYS, "think.pad")
        self.refused("isn't a time zone's name", "S7XMNF0Y787118", ISO, KEYS, "a100", "../etc")
        self.refused("isn't a time zone's name", "S7XMNF0Y787118", ISO, KEYS, "a100", "Europe/Paris;x")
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
        lines = self.out("installer_settings 2 /dev/nvme0n1 a100 Europe/Paris bko").splitlines()
        kv = dict(l.split("\t", 1) for l in lines)
        self.assertEqual(len(kv), len(lines))
        self.assertEqual(lines[0], "DI_INSTALL_MODE\tauto-no-first-boot")
        self.assertEqual({k: kv[k] for k in ("DI_PARTITION_TYPE", "DI_DEVICE_LIST", "DI_HOSTNAME", "DI_TIMEZONE", "DI_USERNAME")},
                         {"DI_PARTITION_TYPE": "2", "DI_DEVICE_LIST": "/dev/nvme0n1", "DI_HOSTNAME": "a100",
                          "DI_TIMEZONE": "Europe/Paris", "DI_USERNAME": "bko"})
        # The departures for the rescue's sake (docs/design/deepin.md).
        for k in ("DI_USE_RTC_TIME_CONFIG", "DI_IS_SAVE_AUTHORIZED_DATA_CONFIG", "DI_PASSWORD_ENCRYPTION_CONFIG",
                  "DI_IS_AUTO_DECRYPT"):
            self.assertEqual(kv[k], "false", k)
        self.assertEqual((kv["DI_IMMUTABLE_SYSTEM"], kv["DI_BOOTLOADER_IS_EFI"]), ("true", "true"))
        self.assertEqual(kv["DI_LAYOUT_VARIANT"], "")
        self.assertFalse([k for k in kv if "PASSWORD" in k and k != "DI_PASSWORD_ENCRYPTION_CONFIG"])

    def test_secrets_reach_the_config_on_stdin(self):
        self.assertIn("printf 'DI_CRYPT_PASSWORD\\t%s\\n' \"$(base64 -w 0 <\"$KEY\")\"", TEXT)
        self.assertIn("| deepin_sh 'while IFS=$(printf \"\\t\") read -r k v; do installer_set \"$k\" \"$v\"; done'", TEXT)
        # The user's password enters the target's config only in user_config,
        # after the ostree step's commits, from the run's RAM /run.
        self.assertNotIn("printf 'DI_PASSWORD", TEXT)
        self.assertIn('(umask 077; cat "$pwfile" >"$R/run/bko-deepin-password")', TEXT)
        job = re.search(r'user_config/01_bko_password\.job" <<\'EOF\'\n(.*?)^EOF$', TEXT, re.M | re.S).group(1)
        self.assertIn('installer_set DI_PASSWORD "$(cat /run/bko-deepin-password)"', job)
        self.assertIn("rm -f /run/bko-deepin-password", job)
        scrub = re.search(r'before_chroot/02_zz_bko_scrub\.job" <<\'EOF\'\n(.*?)^EOF$', TEXT, re.M | re.S).group(1)
        self.assertIn('installer_set DI_CRYPT_PASSWORD ""', scrub)
        self.assertIn("didn't take the user's password", TEXT)

    SORT = "awk '{ print tolower($0) \"\\t\" $0 }' | LC_ALL=C sort | cut -f2-"

    def qt_order(self, names):
        r = subprocess.run([BASH, "-c", self.SORT], input="".join(n + "\n" for n in names), capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.splitlines()

    def test_hooks_run_in_the_guis_order(self):
        self.assertIn("find \"$d\" -mindepth 1 -maxdepth 1 ! -name '.*' | " + self.SORT + ")", TEXT)
        # QDir's Name|IgnoreCase compares lower-cased names: _ before letters.
        names = ["04_setup_bootloader.job", "04_set_kernel.job", "06_X.job", "06_a.job", "02_setup_local_repository.job"]
        self.assertEqual(self.qt_order(names), sorted(names, key=str.lower))
        self.assertEqual(self.qt_order(["04_setup_bootloader.job", "04_set_kernel.job"]),
                         ["04_set_kernel.job", "04_setup_bootloader.job"])
        # A job that reads its stdin must not swallow the names of the rest.
        self.assertIn('bash "$DI_INSTALL_TOOLS_DIR_ENV/scripts/hook_manager.sh" "$job" </dev/null ||', TEXT)
        self.assertIn("IFS=';' read -ra steps <<<\"$(installer_get DI_HOOKS_LIST)\"", TEXT)
        self.assertLess(TEXT.index("deepin_sh 'init_workspace; init_hookslist'"), TEXT.index("set_kernel_rewrite \"$KVER\""))
        self.assertLess(TEXT.index("set_kernel_rewrite \"$KVER\""), TEXT.index("in_r bash /run/bko-run-hooks.sh"))

    # init_hookslist's value on the first rehearsal.
    HOOKS = ";".join("/usr/share/deepin-installer/tools/hooks//" + d
                     for d in ("before_chroot", "in_chroot", "after_chroot", "ostree", "user_config", "cleanup"))

    def test_has_step(self):
        for hooks in (self.HOOKS, self.HOOKS.replace("//", "/")):
            for step in ("before_chroot", "in_chroot", "ostree", "user_config", "cleanup"):
                self.assertEqual(self.sh(f"has_step '{hooks}' {step}")[0], 0, (hooks, step))
            for step in ("chroot", "ghost", "user", "hooks"):
                self.assertNotEqual(self.sh(f"has_step '{hooks}' {step}")[0], 0, (hooks, step))
        self.assertNotEqual(self.sh("has_step '' ostree")[0], 0)
        self.assertIn('for s in before_chroot ostree user_config; do\n    has_step "$hooks" "$s" || die', TEXT)

    def run_hooks(self, jobs):
        """The script's own bko-run-hooks.sh, with /usr/share/deepin-installer
        in a directory of the test's, over JOBS ({step/name: text})."""
        with tempfile.TemporaryDirectory() as d:
            tools = Path(d) / "tools"
            (tools / "scripts").mkdir(parents=True)
            steps = []
            for path, text in jobs.items():
                f = tools / "hooks" / path
                f.parent.mkdir(parents=True, exist_ok=True)
                f.write_text(text)
                if f"{tools}/hooks//{f.parent.name}" not in steps:
                    steps.append(f"{tools}/hooks//{f.parent.name}")
            (tools / "scripts" / "init_environment.sh").write_text(f"export DI_INSTALL_TOOLS_DIR_ENV={tools}\n")
            (tools / "scripts" / "function_include.sh").write_text(f"installer_get() {{ echo '{';'.join(steps)}'; }}\n")
            (tools / "scripts" / "hook_manager.sh").write_text('set -e\n. "$1"\n')
            body = re.search(r"bko-run-hooks\.sh\" <<'EOF'\n(.*?)^EOF$", TEXT, re.M | re.S).group(1)
            self.assertIn("mkdir -p /var/log/deepin-installer\n", body)
            (Path(d) / "hook-env").write_text(re.search(r"bko-hook-env\" <<'EOF'\n(.*?)^EOF$", TEXT, re.M | re.S).group(1))
            self.assertIn("export BASH_ENV=/run/bko-hook-env\n", body)
            body = (body.replace("/usr/share/deepin-installer/tools", str(tools))
                    .replace("/var/log/deepin-installer", f"{d}/log").replace("/run/bko-hook-env", f"{d}/hook-env"))
            # The jobs' bash is PATH's: the newest here, as deepin's is 5.
            (Path(d) / "bin").mkdir()
            (Path(d) / "bin" / "bash").symlink_to(BASH44 or BASH)
            r = subprocess.run([BASH44 or BASH, "-c", body], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                               stdin=subprocess.DEVNULL, timeout=60, env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"})
            return r.returncode, r.stdout.splitlines()

    def test_a_job_that_reads_stdin_skips_none(self):
        rc, out = self.run_hooks({"before_chroot/01_a.job": "cat >/dev/null\necho ran a\n", "before_chroot/02_b.job": "echo ran b\n",
                                  "ostree/01_c.job": "read -r x || true\necho \"ran c$x\"\n", "ostree/02_d.job": "echo ran d\n"})
        self.assertEqual(rc, 0, out)
        self.assertEqual([l for l in out if l.startswith("ran ")], ["ran a", "ran b", "ran c", "ran d"])
        self.assertEqual(out[-1], "BKO-HOOKS-OK")

    def test_a_failed_job_stops_the_hooks(self):
        rc, out = self.run_hooks({"before_chroot/01_a.job": "false\n", "before_chroot/02_b.job": "echo ran b\n"})
        self.assertEqual(rc, 1)
        self.assertNotIn("ran b", out)
        self.assertNotIn("BKO-HOOKS-OK", out)
        self.assertTrue(out[-1].startswith("BKO-HOOK-FAILED "), out)

    @unittest.skipUnless(BASH44, "the ERR trap through BASH_ENV needs bash 4.4 or newer (on a Mac, Homebrew's bash)")
    def test_a_failed_job_says_where(self):
        rc, out = self.run_hooks({"before_chroot/01_a.job": 'secret=hunter2\nf() {\n    local x=1\n    test "$secret" = "$x"\n'
                                                            '    echo not reached\n}\nf\n'})
        self.assertEqual(rc, 1)
        err = [l for l in out if l.startswith("BKO-ERR ")]
        self.assertTrue(err, out)
        self.assertRegex(err[0], r'^BKO-ERR 1 \S+/before_chroot/01_a\.job:\d+: test "\$secret" = "\$x"$')
        self.assertNotIn("hunter2", "\n".join(out))
        self.assertNotIn("not reached", out)

    @unittest.skipUnless(BASH44, "the ERR trap through BASH_ENV needs bash 4.4 or newer (on a Mac, Homebrew's bash)")
    def test_the_error_trap_leaves_the_rest_alone(self):
        # What the job handles itself, and the scripts it starts.
        rc, out = self.run_hooks({"before_chroot/01_a.job": "false || true\nif false; then :; fi\nx=$(bash -c 'false; echo out' 2>&1)\n"
                                                            "echo \"ran $x\"\n"})
        self.assertEqual(rc, 0, out)
        self.assertIn("ran out", out)
        self.assertFalse([l for l in out if l.startswith("BKO-ERR ")], out)

    def test_bko_jobs_fall_where_meant(self):
        # The ISO's installer's job names (x/usr/share/deepin-installer/tools/hooks).
        before = ["00_print_system_info.job", "02_parted_manager.job", "03_format_specified_disk.job", "08_setup_system.job",
                  "09_ostree_sys_init.job", "10_ostree_persistent_init.job", "13_mount_persistent.job",
                  "14_mount_bind_device.job", "15_setup_chroot_hooks.job", "16_copy_edition_repository.job"]
        user = ["00_print_syste_info.job", "02_setup_user_info.job", "08_setup_timezone.job", "10_setup_system.job",
                "14_cleanup_system.job"]
        for name in ("02_zz_bko_scrub.job", "14_zz_bko_target.job"):
            self.assertIn(f'hooks/before_chroot/{name}" <<', TEXT)
        self.assertIn('hooks/user_config/01_bko_password.job" <<', TEXT)
        o = self.qt_order(before + ["02_zz_bko_scrub.job", "14_zz_bko_target.job"])
        self.assertEqual(o.index("02_zz_bko_scrub.job"), o.index("02_parted_manager.job") + 1)
        self.assertEqual(o.index("14_zz_bko_target.job"), o.index("14_mount_bind_device.job") + 1)
        self.assertLess(o.index("14_zz_bko_target.job"), o.index("15_setup_chroot_hooks.job"))
        o = self.qt_order(user + ["01_bko_password.job"])
        self.assertEqual(o.index("01_bko_password.job") + 1, o.index("02_setup_user_info.job"))
        target = re.search(r'before_chroot/14_zz_bko_target\.job" <<\'EOF\'\n(.*?)^EOF$', TEXT, re.M | re.S).group(1)
        self.assertIn("mount --bind /proc/cmdline /target/proc/cmdline", target)
        self.assertIn("GRUB_DISABLE_OS_PROBER=true >/target/etc/default/grub.d/99-bko-no-os-prober.cfg", target)
        self.assertIn('rm -f "$T/etc/default/grub.d/99-bko-no-os-prober.cfg"', TEXT)
        self.assertLess(TEXT.index("in_r bash /run/bko-run-hooks.sh"), TEXT.index('rm -f "$T/etc/default/grub.d/99-bko-no-os-prober.cfg"'))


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


class Disks(Base):
    def test_serial_is_matched_whole(self):
        lsblk = "/dev/sda S7XMNF0Y787118\n/dev/sdb ABC\\x20DEF\n/dev/sdc \n/dev/nvme0n1 ABC\n"
        self.assertEqual(self.out("serial_disks S7XMNF0Y787118", lsblk), "/dev/sda\n")
        self.assertEqual(self.out("serial_disks ABC", lsblk), "/dev/nvme0n1\n")
        self.assertEqual(self.out("serial_disks DEF", lsblk), "")
        self.assertIn('lsblk -dnrpo NAME,SERIAL | serial_disks "$SERIAL"', TEXT)

    def test_swaps_outside(self):
        lsblk = ("/dev/nvme0n1  disk\n/dev/nvme0n1p1 vfat part\n/dev/nvme0n1p3 swap part\n/dev/sda  disk\n"
                 "/dev/sda1 ext4 part\n/dev/sda2 swap part\n/dev/sda3  part\n/dev/zram0 swap disk\n/dev/dm-0 swap lvm\n")
        self.assertEqual(self.out('swaps_outside "$(printf "/dev/nvme0n1\\n/dev/nvme0n1p1\\n/dev/nvme0n1p3")"', lsblk),
                         "/dev/sda2\n/dev/zram0\n/dev/dm-0\n")
        self.assertEqual(self.out('swaps_outside "$(printf "/dev/sda\\n/dev/sda2\\n/dev/dm-0")"', lsblk),
                         "/dev/nvme0n1p3\n/dev/zram0\n")

    def test_zram_is_refused_only_if_it_stays(self):
        """The first guard leaves the rescue's zram out; host_swaps_off turns
        it off, and the look right before the erase leaves nothing out."""
        guard = re.search(r"^foreign=\$\((lsblk .*)\)$", TEXT, re.M).group(1)
        lsblk = "/dev/nvme0n1  disk\n/dev/zram0 swap disk\n"
        stub = ("DISK=/dev/nvme0n1; lsblk() { if [[ $1 == -lnpo ]]; then echo /dev/nvme0n1; else printf '%s' \"$LS\"; fi; }\n"
                "in_r() { local LS=$INNER; \"$@\"; }\n")
        clean = "/dev/nvme0n1  disk\n/dev/zram0  disk\n"
        self.assertEqual(self.out(f"LS='{lsblk}'\n{stub}{guard}"), "")
        self.assertEqual(self.out(f"LS='{lsblk}/dev/mapper/vg-swap swap lvm\n'\n{stub}{guard}"), "/dev/mapper/vg-swap\n")
        # Right before the erase: neither this system's lsblk nor the live
        # root's may show it, and an lsblk that fails is no "none".
        for here, there, want in ((clean, clean, ""), (lsblk, clean, "/dev/zram0\n"), (clean, lsblk, "/dev/zram0\n")):
            self.assertEqual(self.out(f"LS='{here}' INNER='{there}'\n{stub}other_swaps"), want)
        for broken in ("lsblk() { return 1; }", "in_r() { return 1; }"):
            self.assertNotEqual(self.sh(f"LS='{clean}' INNER='{clean}'\n{stub}{broken}\nforeign=$(other_swaps) || exit 9")[0], 0, broken)
        self.assertIn('foreign=$(other_swaps) || die', TEXT)
        off, erase = TEXT.index("\nhost_swaps_off /proc/swaps\n"), TEXT.index("\nwipefs -a")
        self.assertLess(re.search(r"^trap '.*; cleanup' EXIT$", TEXT, re.M).start(), off)
        self.assertLess(off, TEXT.index("lsblk still shows swap off $DISK"))
        self.assertLess(TEXT.index("lsblk still shows swap off $DISK"), erase)

    def swaps(self, body, reset="echo 0 >\"$SYS_BLOCK/zram0/size\"", sleep=":"):
        """BODY with systemctl, swapoff, udevadm and /sys/block faked; RESET is
        what stopping zram0's setup service does."""
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "zram0").mkdir()
            (Path(d) / "zram0" / "size").write_text("8044536\n")
            (Path(d) / "zram0" / "reset").write_text("")
            (Path(d) / "swaps").write_text("Filename Type Size Used Priority\n/dev/zram0 partition 4022268 0 100\n"
                                           "/dev/sdz9 partition 1000 0 -2\n")
            return self.sh(f"""SYS_BLOCK={d}
HOST_SWAPS=()
systemd-escape() {{ [[ $3 == /dev/zram0 ]] && echo dev-zram0.swap || echo dev-sdz9.swap; }}
systemctl() {{
    if [[ $1 == show ]]; then [[ $4 == dev-zram0.swap ]] && echo active || echo inactive; return; fi
    echo "systemctl $*"
    if [[ $* == "stop systemd-zram-setup@zram0.service" ]]; then {reset}; fi
}}
swapoff() {{ echo "swapoff $*"; }}
swapon() {{ echo "swapon $*"; }}
timeout() {{ shift; "$@"; }}
udevadm() {{ echo "udevadm $*, size $(cat "$SYS_BLOCK/zram0/size")"; }}
sleep() {{ {sleep}; }}
{body}
""".replace("SWAPS_FILE", f"{d}/swaps"))

    def test_host_swaps_go_off_and_come_back(self):
        rc, out, err = self.swaps("host_swaps_off SWAPS_FILE\nhost_swaps_back\nhost_swaps_back")
        self.assertEqual(rc, 0, err)
        # udev looks at zram0 again once it is empty: the kernel sends no
        # uevent for that, and lsblk shows empty devices by udev's database.
        self.assertEqual([l for l in out.splitlines() if not l.startswith("the rescue's")],
                         ["systemctl stop dev-zram0.swap", "systemctl stop systemd-zram-setup@zram0.service",
                          "udevadm trigger --action=change --settle /dev/zram0, size 0", "swapoff /dev/sdz9",
                          "systemctl start dev-zram0.swap", "swapon /dev/sdz9"])

    def test_zram_whose_service_could_not_reset_it(self):
        rc, out, err = self.swaps("zram_forget /dev/zram0", reset=":",
                                  sleep='[[ $(cat "$SYS_BLOCK/zram0/reset") != 1 ]] || echo 0 >"$SYS_BLOCK/zram0/size"')
        self.assertEqual(rc, 0, err)
        self.assertIn("udevadm trigger --action=change --settle /dev/zram0, size 0", out)

    def test_a_swap_that_fails_to_go_comes_back_in_cleanup(self):
        rc, out, err = self.swaps("trap host_swaps_back EXIT\nhost_swaps_off SWAPS_FILE", reset=":")
        self.assertEqual(rc, 1)
        self.assertIn("didn't reset", err)
        self.assertNotIn("udevadm", out)
        self.assertEqual(out.splitlines()[-1], "systemctl start dev-zram0.swap")
        self.assertIn("host_swaps_back", function("cleanup"))

    def test_fstab_swaps(self):
        fstab = ("UUID=1 / ext4 rw 0 1\n# UUID=9 none swap sw 0 0\nUUID=2 none swap defaults,pri=-1 0 0\n"
                 "/dev/mapper/vg1-SWAP none swap sw 0 0\n/persistent/home /home none defaults,bind 0 0\n")
        self.assertEqual(self.out("fstab_swaps", fstab), "UUID=2\n/dev/mapper/vg1-SWAP\n")


class PartedWrapper(unittest.TestCase):
    """/run/bko-bin/deepin-installer-parted: the real one, then udev's view of
    the disk made fresh."""
    GOOD = "nvme0n1 disk \nnvme0n1p1 part vfat\nnvme0n1p3 part crypto_LUKS\ndm-0 crypt LVM2_member\ndm-1 lvm swap\n"

    def run_wrapper(self, table, swaps="/dev/zram0 \n/dev/mapper/vg1-SWAP swap\n", parted="echo \"parted $*\"", queue=False):
        body = re.search(r"bko-bin/deepin-installer-parted\" <<'EOF'\n(.*?)^EOF$", TEXT, re.M | re.S).group(1)
        with tempfile.TemporaryDirectory() as d:
            for name, text in (("table", table), ("swaps", swaps), ("parted", f"#!/bin/bash\n{parted}\n")):
                (Path(d) / name).write_text(text)
            (Path(d) / "parted").chmod(0o755)
            if queue:
                (Path(d) / "queue").write_text("")
            for n in ("nvme0n1", "nvme0n1p1", "nvme0n1p3", "dm-0", "dm-1"):
                (Path(d) / "class" / n).mkdir(parents=True)
            for a, b in (("/usr/bin/deepin-installer-parted", f"{d}/parted"), ("/sys/class/block", f"{d}/class"),
                         ("/run/udev/queue", f"{d}/queue")):
                self.assertIn(a, body)
                body = body.replace(a, b)
            stub = f"""sleep() {{ :; }}
lsblk() {{
    case $2 in
    KNAME) awk '{{ print $1 }}' {d}/table ;;
    KNAME,TYPE,FSTYPE) cat {d}/table ;;
    NAME,FSTYPE) cat {d}/swaps ;;
    NAME) printf '%s\\n' /dev/nvme0n1 /dev/nvme0n1p1 /dev/mapper/vg1-SWAP ;;
    esac
}}
"""
            r = subprocess.run([BASH, "-c", stub + body, "wrapper", "-m", "2", "-c", "x.json"], capture_output=True, text=True,
                               env={**os.environ, "BKO_DISK": "/dev/nvme0n1"}, timeout=60)
            told = sorted(p.parent.name for p in Path(d).glob("class/*/uevent") if p.read_text() == "change\n")
            return r.returncode, r.stdout, r.stderr, told

    def test_udev_is_told_of_every_node(self):
        rc, out, err, told = self.run_wrapper(self.GOOD)
        self.assertEqual((rc, out), (0, "parted -m 2 -c x.json\n"), err)
        self.assertEqual(told, ["dm-0", "dm-1", "nvme0n1", "nvme0n1p1", "nvme0n1p3"])

    def test_refusals(self):
        rc, _, err, _ = self.run_wrapper(self.GOOD.replace("dm-1 lvm swap", "dm-1 lvm "))
        self.assertEqual(rc, 1)
        self.assertIn("no filesystem type on dm-1", err)
        rc, _, err, _ = self.run_wrapper(self.GOOD, swaps="/dev/zram0 swap\n/dev/mapper/vg1-SWAP swap\n")
        self.assertEqual(rc, 1)
        self.assertIn("swap off /dev/nvme0n1: /dev/zram0", err)
        rc, _, err, _ = self.run_wrapper(self.GOOD, queue=True)
        self.assertEqual(rc, 1)
        self.assertIn("udev is still busy", err)
        rc, _, _, told = self.run_wrapper(self.GOOD, parted="exit 3")
        self.assertEqual((rc, told), (3, []))

    def test_the_hooks_find_it_first(self):
        self.assertIn("export BKO_DISK=$1 PATH=/run/bko-bin:$PATH\n", TEXT)
        self.assertIn('in_r bash /run/bko-run-hooks.sh "$DISK"', TEXT)
        self.assertLess(TEXT.index('chmod 755 "$R/run/bko-bin/deepin-installer-parted"'), TEXT.index("in_r bash /run/bko-run-hooks.sh"))


class RescueKernel(Base):
    """The running kernel is the rescue's: its modules for the installer's
    modprobe in the live root, and nothing of it in the installed system."""
    REL = "7.3.0-11-generic"

    def test_modules_are_bound_read_only_and_tried_before_the_erase(self):
        c = "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))
        order = ["KREL=$(uname -r)\n", "[[ -s /lib/modules/$KREL/modules.dep ]] || die", 'KVER=$(cd "$R/usr/lib/modules"',
                 'mount --bind "/lib/modules/$KREL" "$R/usr/lib/modules/$KREL"\n',
                 'mount -o remount,bind,ro "$R/usr/lib/modules/$KREL"\n', "in_r modprobe overlay || die", "wipefs -a"]
        at = [c.index(o) for o in order]
        self.assertEqual(at, sorted(at))
        self.assertNotRegex(c, r"/target/\S*lib/modules/\$KREL")

    def test_traces(self):
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            for p in ("usr/lib/modules/6.18.56-amd64-desktop-rolling", "boot/grub", "ostree/deploy/deepin/deploy/c.0/usr/lib/modules",
                      "persistent/ostree/data/e.0/checkout/usr/lib/modules"):
                (t / p).mkdir(parents=True)
            cfg = t / "boot/grub/grub.cfg"
            cfg.write_text("linux /vmlinuz-6.18.56-amd64-desktop-rolling root=UUID=x\n")
            self.assertEqual(self.out(f"kernel_traces {d} {self.REL}"), "")
            for p in (f"usr/lib/modules/{self.REL}", f"boot/initrd.img-{self.REL}",
                      f"ostree/deploy/deepin/deploy/c.0/usr/lib/modules/{self.REL}",
                      f"persistent/ostree/data/e.0/checkout/usr/lib/modules/{self.REL}",
                      f"persistent/overlay/data/usr/lib/modules/{self.REL}"):
                (t / p).mkdir(parents=True)
                self.assertEqual(self.out(f"kernel_traces {d} {self.REL}"), f"{d}/{p}\n")
                (t / p).rmdir()
            cfg.write_text(f"linux /vmlinuz-{self.REL} root=UUID=x\n")
            self.assertEqual(self.out(f"kernel_traces {d} {self.REL}"), f"{cfg}\n")

    def test_traces_stop_the_run(self):
        self.assertIn('traces=$(kernel_traces "$T" "$KREL")\n[[ -z $traces ]] || die', TEXT)


class Evidence(Base):
    """What a failed run prints before cleanup."""

    def test_no_secret_in_it(self):
        with tempfile.TemporaryDirectory() as d:
            conf = Path(d) / "etc/deepin-installer.conf"
            conf.parent.mkdir()
            conf.write_text('DI_CRYPT_PASSWORD="c2VjcmV0"\nDI_PASSWORD=hunter2\nDI_ROOT_DEVICE_CONFIG="/dev/vg1/Roota"\n'
                            'DI_MOUNTS_POINTS="/dev/vg1/Roota=/;/dev/nvme0n1p2=/boot"\n')
            stubs = "lsblk() { echo lsblk; }\ndf() { :; }\ndmesg() { echo last-message; }\ncat() { :; }\nawk() { :; }\n"
            rc, out, err = self.sh(f"{stubs}W={d} R={d} DISK=/dev/nvme0n1 CONF=/etc/deepin-installer.conf\nevidence\n")
        self.assertEqual(rc, 0, err)
        for want in ("DI_ROOT_DEVICE_CONFIG=", "DI_MOUNTS_POINTS=", "last-message", "== end of what the failed run left"):
            self.assertIn(want, out)
        for secret in ("c2VjcmV0", "hunter2", "PASSWORD"):
            self.assertNotIn(secret, out)
        self.assertNotRegex(function("evidence"), r"\bps\b|cmdline")

    def test_only_a_failure_after_the_hooks_began_and_before_cleanup(self):
        trap = re.search(r"^trap '.*' EXIT$", TEXT, re.M).group(0)
        for begun, code, want in (("yes", 3, "evidence\ncleanup\n"), ("", 3, "cleanup\n"), ("yes", 0, "cleanup\n")):
            r = subprocess.run([BASH, "-c", f"set -euo pipefail\nevidence() {{ set +e; echo evidence; }}\ncleanup() {{ echo cleanup; return 0; }}\n"
                                            f"HOOKS_BEGUN={begun}\n{trap}\nexit {code}"], capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stdout), (code, want), r.stderr)
        self.assertLess(TEXT.index("\nHOOKS_BEGUN=yes\n"), TEXT.index("in_r bash /run/bko-run-hooks.sh"))
        self.assertGreater(TEXT.index("\nHOOKS_BEGUN=yes\n"), TEXT.index("wipefs -a"))

    def test_the_rehearsal_keeps_the_journal(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertLess(code.index('>"$W/journal-rescue.log"'), code.index("vm_off backotter"))
        self.assertIn("'$W/console-rescue.log' '$W/journal-rescue.log'\"", code)


class TakeApart(Base):
    """take_apart with lsblk, pvs, vgchange and cryptsetup over a fake stack:
    a device closes only while nothing lies on it."""

    def run_stack(self, crypt_on_lvm):
        # NODES: each open device below the partition, lowest first.
        nodes = "lv crypt" if crypt_on_lvm else "crypt lv"
        return self.out(f"""
d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
echo "{nodes}" >"$d/nodes"
lsblk() {{
    local n
    if [[ $2 == NAME,TYPE ]]; then echo "/dev/x disk"; echo "/dev/x3 part"; else echo /dev/x; echo /dev/x3; fi
    for n in $(cat "$d/nodes"); do if [[ $2 == NAME,TYPE ]]; then echo "/dev/mapper/$n ${{n/lv/lvm}}"; else echo "/dev/mapper/$n"; fi; done
}}
pvs() {{ echo "  vg1"; return 5; }}
swapoff() {{ return 1; }}
drop() {{ if [[ $(awk '{{ print $NF }}' "$d/nodes") == "$1" ]]; then sed -i.bak "s/ *$1\\$//" "$d/nodes"; echo "$1 gone"; else echo "$1 busy"; return 5; fi; }}
vgchange() {{ grep -q lv "$d/nodes" || return 0; drop lv; }}
cryptsetup() {{ drop crypt; }}
take_apart /dev/x
echo "left:$(cat "$d/nodes")"
""")

    def test_lvm_on_luks(self):
        self.assertEqual(self.run_stack(False), "lv gone\ncrypt gone\nleft:\n")

    def test_luks_on_lvm(self):
        self.assertEqual(self.run_stack(True), "lv busy\ncrypt gone\nlv gone\nleft:\n")


class Nvram(Base):
    LIST = ("BootCurrent: 0003\nBootOrder: 0001,0003\nBoot0000* Windows Boot Manager\tHD(1)/\\EFI\\Microsoft\\Boot\\bootmgfw.efi\n"
            "Boot0001* deepin\tHD(1,GPT)/\\EFI\\deepin\\shimx64.efi\nBoot0002* deepin\tHD(2,GPT)/\\EFI\\deepin\\shimx64.efi\n")

    def test_first_deepin_entry(self):
        self.assertEqual(self.out("nvram_entry", self.LIST), "0001\n")
        self.assertEqual(self.out("nvram_entry", "BootCurrent: 0003\nBoot0003* ubuntu\t\\EFI\\ubuntu\\shimx64.efi\n"), "")

    def test_a_long_list_kills_no_pipe(self):
        # More than a pipe holds, after the match, under pipefail.
        more = "".join(f"Boot{i:04X}* other {'x' * 80}\n" for i in range(0x1000, 0x2000))
        with tempfile.NamedTemporaryFile("w") as f:
            f.write(self.LIST + more)
            f.flush()
            out = self.out(f"entry=$(cat {f.name} | nvram_entry); echo \"$entry\"")
        self.assertEqual(out, "0001\n")
        self.assertIn("entry=$(efibootmgr -v | nvram_entry)", TEXT)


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
                        (b"abcd\x00efgh", "printable ASCII"),
                        (b"abc'defgh", "has a '")):
            rc, out = self.check(p)
            self.assertEqual(rc, 1, p)
            self.assertIn(want, out)
            if p:
                self.assertNotIn(p.decode("latin-1").strip(), out.replace("deepin-bootstrap:", ""))


class Caller(unittest.TestCase):
    """Nothing of the caller's umask, environment, stdin or signals goes on
    (x13's install, made by a unit under umask 077, couldn't start dbus)."""

    PROBE = """umask
pwd
env | sort
cat; echo "stdin ended"
bash -c 'kill -PIPE $$; echo survived SIGPIPE' || true
printf '<%s>\\n' "$@"
"""

    def reexec(self, umask, env, stdin, ignore):
        """The script from its umask to its re-exec, then PROBE in place of
        the rest, with unshare faked: it runs what follows its options."""
        head = TEXT[TEXT.index("set -euo pipefail\n"):TEXT.index('LUKS=no\n')]
        block = re.search(r"^if \[\[ \$\{BKO_DEEPIN_NS:-\} != 1 \]\]; then\n.*?^fi\n", TEXT, re.M | re.S).group(0)
        with tempfile.TemporaryDirectory() as d:
            fake = Path(d) / "unshare"
            fake.write_text('#!/bin/bash\n[[ "$1 $2 $3" == "--mount --propagation private" ]] || exit 9\nshift 3\nexec "$@"\n')
            fake.chmod(0o755)
            script = Path(d) / "script.sh"
            script.write_text(head + block + self.PROBE)
            prefix = "trap '' PIPE; " if ignore else ""
            r = subprocess.run([BASH, "-c", f'{prefix}umask {umask}; exec "$0" "$@"', BASH, str(script), "--luks", "a b", "c"],
                               env={"PATH": f"{d}:{os.environ['PATH']}", **env}, input=stdin, capture_output=True, text=True,
                               cwd=d, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            return r.stdout.replace(os.path.realpath(d), "DIR").replace(d, "DIR")

    def test_two_callers_give_one_environment(self):
        ssh = self.reexec("022", {"HOME": "/home/x", "LANG": "en_US.UTF-8", "USER": "x", "TERM": "xterm"}, "typed\n", False)
        unit = self.reexec("077", {"INVOCATION_ID": "1", "LC_ALL": "C", "TMPDIR": "/nonexistent", "XDG_RUNTIME_DIR": "/run/x"}, "", True)
        self.assertEqual(ssh, unit)
        lines = unit.splitlines()
        self.assertEqual(lines[0], "0022")
        self.assertIn("HOME=/root", lines)
        self.assertIn("LANG=C.UTF-8", lines)
        self.assertNotIn("typed", lines)
        self.assertNotIn("survived SIGPIPE", lines)
        self.assertEqual(lines[-3:], ["<--luks>", "<a b>", "<c>"])

    def test_the_umask_comes_first(self):
        code = [l for l in TEXT.splitlines() if l and not l.startswith("#")]
        self.assertEqual(code[:2], ["set -euo pipefail", "umask 022"])
        self.assertEqual([l.strip() for l in code if re.search(r"\bumask\b", l) and "(umask 077" not in l], ["umask 022"])

    def test_the_chroot_has_a_fixed_environment(self):
        self.assertIn('chroot "$R" /usr/bin/env -i PATH=', function("in_r"))


class Private(unittest.TestCase):
    """With umask 022 outside, each secret is made private where it is
    written."""

    def run_lines(self, pattern, setup=""):
        """The script's lines that PATTERN matches, run under umask 022 in a
        directory of their own with an install(1) that, as some do, copies
        first and sets the mode after; the modes the files were made with."""
        m = re.search(pattern, TEXT, re.M | re.S)
        self.assertTrue(m, pattern)
        with tempfile.TemporaryDirectory() as d:
            for p in ("keys", "root/run", "w", "t/etc/ssh", "t/persistent/root/.ssh", "t/var/log/bko-deepin-install"):
                (Path(d) / p).mkdir(parents=True)
            for n in ("authorized_keys", "ssh_host_ed25519_key", "disk-passphrase"):
                (Path(d) / "keys" / n).write_text(n)
                (Path(d) / "keys" / n).chmod(0o644)
            (Path(d) / "w/hooks.log").write_text("log\n")
            body = (f"set -euo pipefail\numask 022\nD={d} KEYS={d}/keys R={d}/root W={d}/w T={d}/t rh=/persistent/root LUKS=yes USERNAME=bko\n"
                    "KEY=$KEYS/disk-passphrase pwfile=$KEYS/deepin-password\n"
                    'install() { [[ $1 == -m ]]; cat "$3" >"$4"; ls -ld "$4" | cut -c1-10 >>"$D/modes"; chmod "$2" "$4"; }\n'
                    f"{setup}\n{m.group(0)}\n")
            r = subprocess.run([BASH, "-c", body], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            made = (Path(d) / "modes").read_text().split() if (Path(d) / "modes").exists() else []
            modes = {str(f.relative_to(d)): oct(f.stat().st_mode & 0o777) for f in Path(d).rglob("*") if f.is_file()}
        return made, modes

    def test_the_users_password(self):
        pattern = r'^if \[\[ ! -s \$pwfile \]\]; then\n.*?^fi\n'
        for setup in ("", ': >"$pwfile"; chmod 644 "$pwfile"'):
            self.assertEqual(self.run_lines(pattern, setup)[1]["keys/deepin-password"], "0o600", setup)
        modes = self.run_lines(r'^\(umask 077; cat "\$pwfile" >[^\n]*\n', "echo x >$pwfile")[1]
        self.assertEqual(modes["root/run/bko-deepin-password"], "0o600")

    def test_the_leak_checks_patterns(self):
        modes = self.run_lines(r'^\(umask 077; \{\n.*?>"\$W/leak"\)\n', "echo x >$pwfile")[1]
        self.assertEqual(modes["w/leak"], "0o600")

    def test_the_host_key_and_the_logs(self):
        for pattern, files in ((r'^\(umask 077\n install -m 600 "\$KEYS/authorized_keys".*?ssh_host_ed25519_key"\)\n',
                                ["t/persistent/root/.ssh/authorized_keys", "t/etc/ssh/ssh_host_ed25519_key"]),
                               (r'^\(umask 077; install -m 600 "\$W/hooks\.log" "\$T[^\n]*\n', ["t/var/log/bko-deepin-install/hooks.log"])):
            made, modes = self.run_lines(pattern)
            self.assertEqual(made, ["-rw-------"] * len(files))
            self.assertEqual([modes[f] for f in files], ["0o600"] * len(files))
        self.assertIn('(umask 077; install -m 600 "$W/hooks.log" /var/log/bko-deepin-install.log 2>/dev/null) || true', TEXT)
        self.assertNotRegex(TEXT, r"(?m)^\s*cp [^\n]*hooks\.log")

    def test_the_chroot_is_behind_a_private_mount(self):
        # The live root's config holds the passphrase until parted has used it.
        self.assertIn('mount -t tmpfs -o size=3G,mode=0700 bko-deepin "$W"', TEXT)


class OpenDirs(Base):
    """The last check: what a user who isn't root has to enter."""
    LAYER, EXT, BASE = "layer-2ec9fffd90885915", "88c5c243.0", "8ce13600.1"

    def tree(self, d, mask):
        """The installed system's directories as deepin's installer makes them
        with mkdir -p under MASK; /boot and root's home are 0700 anyway."""
        overlay, deploy = f"data/overlay/data", f"roota/ostree/deploy/deepin/deploy/{self.BASE}"
        dirs = [f"t/{x}" for x in ("usr/bin", "usr/sbin", "usr/lib/systemd", "usr/local", "etc", "opt", "var/lib", "home", "boot", "root")]
        dirs += [f"roota/{x}" for x in ("boot dev etc home media mnt opt persistent proc root run srv sys sysroot tmp usr var").split()]
        dirs += [f"{deploy}/usr/bin", f"{deploy}/etc", "data/home", "data/var", "data/root", "data/ostree/data/tmp-1"]
        dirs += [f"{overlay}/{self.EXT}/{x}-{k}" for x in ("usr", "etc", "opt") for k in ("upper", "work")]
        dirs += [f"{overlay}/{self.LAYER}/{x}" for x in ("usr", "etc", "opt")]
        r = subprocess.run([BASH, "-c", f'umask {mask}; cd "$0" && mkdir -p "$@" && chmod 700 t/boot t/root roota/boot roota/root data/root '
                                        f'data/ostree/data/tmp-1 {overlay}/{self.EXT}/usr-work && chmod 1777 roota/tmp', d, *dirs],
                           capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)

    def closed(self, d):
        out = self.out(f'IFS=$\'\\n\'; closed_dirs $(open_dirs "{d}/t" "{d}/roota" "{d}/data")')
        return [l.replace(f"{d}/", "") for l in out.splitlines()]

    def test_an_install_like_run_5s(self):
        with tempfile.TemporaryDirectory() as d:
            self.tree(d, "022")
            self.assertEqual(self.closed(d), [])
            for p in (f"data/overlay/data/{self.LAYER}/usr", "t/usr/bin", "roota/var"):
                for mode in (0o700, 0o750, 0o711, 0o754):
                    (Path(d) / p).chmod(mode)
                    out = self.closed(d)
                    self.assertEqual([l.split(" ", 1)[1] for l in out], [p], (p, oct(mode)))
                (Path(d) / p).chmod(0o755)
            (Path(d) / "roota/srv").rmdir()
            self.assertEqual(self.closed(d), ["missing roota/srv"])

    def test_an_install_like_x13s(self):
        with tempfile.TemporaryDirectory() as d:
            self.tree(d, "077")
            out = self.closed(d)
            self.assertFalse([l for l in out if not l.startswith("drwx------ ")], out)
            closed = {l.split(" ", 1)[1] for l in out}
            for p in ("t/usr", "t/etc", "roota/usr", "roota/dev", "roota/var", "data/ostree/data", "data/overlay", "data/overlay/data",
                      f"data/overlay/data/{self.LAYER}/etc", f"data/overlay/data/{self.EXT}/usr-upper",
                      f"roota/ostree/deploy/deepin/deploy/{self.BASE}/usr"):
                self.assertIn(p, closed)
            self.assertFalse([p for p in closed if p.endswith(("-work", "/boot", "/root", "/tmp-1"))], closed)

    def test_the_last_thing_before_the_end(self):
        c = "\n".join(l for l in TEXT.splitlines() if not l.lstrip().startswith("#"))
        order = ['install -m 600 "$W/hooks.log" "$T/', 'mount --bind "$T" "$W/roota"\n', 'mount --bind "$T/persistent" "$W/data"\n',
                 'closed=$(closed_dirs "${dirs[@]}")\n', 'umount "$W/roota"\n', 'umount "$W/data"\n', "[[ -z $closed ]] || die",
                 'chroot "$T" /usr/bin/setpriv --reuid=65534 --regid=65534 --clear-groups', "\ncleanup\n", "echo BKO-DEEPIN-INSTALL-OK"]
        at = [c.index(o) for o in order]
        self.assertEqual(at, sorted(at))
        # A failure in between leaves no bind that holds the disk.
        fn = function("cleanup")
        self.assertLess(fn.index('"$W/roota" "$W/data"'), fn.index("vgchange -an"))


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
                      "the disk to erase", "SHA-256 is $sum", "swap on other disks", "lsblk still shows swap off",
                      "isn't filesystem.squashfs then filesystem-extra.squashfs", "live root isn't deepin",
                      "has no deepin-installer", "has no time zone", "kernel in /usr/lib/modules and /boot",
                      "not the ISO this was written for", "copied no oem hook", "the jobs below need before_chroot, ostree and user_config",
                      "doesn't find overlay for the running kernel", "DI_PARTITION_CONFIG is", "DI_APT_SOURCE_DEB is", 'cp "$DEBS"/*.deb', "stacked device"):
            self.assertLess(c.index(guard), erase, guard)
        self.assertLess(erase, c.index("in_r bash /run/bko-run-hooks.sh"))

    def test_only_the_disk_and_its_partitions_are_wiped(self):
        c = self.code()
        self.assertIn("""awk '$2 != "disk" && $2 != "part" { print $1 }'""", c)
        self.assertLess(c.index('\ntake_apart "$DISK"\n'), c.index("stacked device"))

    def test_installed_swaps_are_the_disks(self):
        c = self.code()
        self.assertIn('for spec in $(fstab_swaps <"$T/etc/fstab"); do', c)
        self.assertIn("isn't on $DISK\"", c)

    def test_no_kill_by_name(self):
        self.assertNotRegex(self.code(), r"\b(pkill|killall|pgrep)\b")
        self.assertNotRegex(QTEXT, r"(?m)^[^#\n]*\b(pkill|killall|pgrep)\b")
        self.assertRegex("x\n  pkill -f y\n", r"(?m)^[^#\n]*\b(pkill|killall|pgrep)\b")

    def test_cleanup_closes_the_volume(self):
        fn = function("cleanup")
        self.assertIn('cryptsetup close "$CRYPT_MAP"', fn)
        self.assertIn('vgchange -an "$VG"', fn)
        self.assertLess(fn.index("vgchange -an"), fn.index("cryptsetup close"))

    def test_passphrase_scrubbed_and_checked(self):
        c = self.code()
        self.assertIn('deepin-installer-config set "/target$CONF" "" DI_CRYPT_PASSWORD ""', c)
        self.assertLess(c.index("DI_CRYPT_PASSWORD \"\""), c.index("is in: $leaks"))
        self.assertNotIn('$(cat "$KEY")', c)

    def test_leak_check_covers_the_ostree_repos_and_the_password(self):
        c = self.code()
        self.assertIn('"$T/ostree" "$T/persistent/ostree"', c)
        leak = c[c.index('(umask 077; {'):c.index('>"$W/leak")')]
        self.assertIn('tr -d \'\\n\' <"$pwfile"', leak)
        self.assertIn('if [[ $LUKS == yes ]]; then cat "$KEY"', leak)
        self.assertNotIn("if [[ $LUKS == yes ]]; then\n    # The passphrase", TEXT)


class Scripts(unittest.TestCase):
    def test_syntax(self):
        for s in (SCRIPT, QEMU):
            r = subprocess.run([BASH, "-n", str(s)], capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, f"{s.name}: {r.stderr}")

    def test_rehearsal_status_said(self):
        self.assertNotIn("NOT YET REHEARSED", TEXT)
        self.assertIn("Rehearsed to a PASS", TEXT)
        self.assertIn("(run 6, b6d24066, 2026-12-13)", TEXT)
        self.assertIn("On real hardware, x13:", TEXT)
        self.assertIn("typed boots on 2026-12-14 were good", TEXT)
        self.assertNotIn("Not yet\n# run since", TEXT)
        self.assertIn("PASSed on 2026-12-13 (run 6, b6d24066", QTEXT)

    def test_qemu_usage(self):
        r = subprocess.run([BASH, str(QEMU)], capture_output=True, text=True, timeout=30)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("usage: deepin-bootstrap-qemu.sh [--plain] TEST_IMG ISO WORK_DIR [PORT]", r.stderr)

    def test_qemu_drive_and_run(self):
        self.assertIn("P=$B/backshot1/deepin", QTEXT)
        self.assertIn("KD=$B/backshot1/keys", QTEXT)
        self.assertIn("deepin-bootstrap.sh $LUKS_ARG$SERIAL", QTEXT)
        self.assertIn("BKO-DEEPIN-INSTALL-OK", QTEXT)
        self.assertIn("BKO-DEEPIN-INSTALL-OK", TEXT)
        self.assertIn("cmp-run.sh --reserve 10 16", QTEXT)
        self.assertIn("WEAR_TAG=deepin:rehearse", QTEXT)
        self.assertIn("pick-host --reserve 10 16", QTEXT)

    def test_rehearsal_under_umask_077(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertIn("sudo -n bash -c 'umask 077 && cd / && bash $P/deepin-bootstrap.sh $LUKS_ARG$SERIAL", code)
        # The stick's user can't look into what sudo made.
        self.assertIn('on backotter "sudo -n test -s $P/', code)

    def test_rehearsal_desktop_checks(self):
        """The is-active loop, as the guest's shell runs it."""
        checks = function("system_checks", QTEXT)
        loop = re.search(r"on root '(r=0; for u in [^']*)'", checks).group(1)
        for dead, rc, said in (("none", 0, ""), ("display-manager.service", 1, "        display-manager.service: failed\n"),
                               ("NetworkManager.service", 1, "        NetworkManager.service: failed\n"),
                               ("dbus.service", 1, "        dbus.service: failed\n"),
                               ("systemd-logind.service", 1, "        systemd-logind.service: failed\n")):
            stub = f'systemctl() {{ if [ "$2" = {dead} ]; then echo failed; return 3; fi; echo active; }}\n'
            r = subprocess.run([BASH, "-c", stub + loop], capture_output=True, text=True, timeout=30)
            self.assertEqual((r.returncode, r.stdout), (rc, said), r.stderr)
        self.assertIn("= lightdm.service'", checks)
        self.assertIn("setpriv --reuid=65534 --regid=65534 --clear-groups /usr/bin/dbus-daemon --version", checks)

    def test_rehearsal_layout_checks(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertIn('grep -qE "(^| )root=UUID=$r( |\\$)" /proc/cmdline &&', code)
        self.assertIn('test "$(findmnt -nro UUID,FSROOT -M /)" = "$r /"', code)
        # grub.cfg has no persistent= on any deepin 25 (the initrd's own file has it).
        self.assertNotIn("persistent=UUID=$p", code.lower().replace('"persistent=uuid=$p"', ""))
        self.assertIn('test "$(cat /usr/share/initramfs-tools/conf.d/persistent_uuid.conf)" = "PERSISTENT=UUID=$p"', code)
        self.assertIn('test "$(findmnt -nro UUID,FSROOT -M /persistent)" = "$p /"', code)
        self.assertIn("pvs --noheadings -o vg_name /dev/mapper/luks_crypt0", code)
        self.assertNotRegex(code, r"_dde_data;\n")

    def test_rehearsal_loops_are_compared_with_those_before(self):
        """The stick's own root is squashfs files on loop devices."""
        before = "/dev/loop0 /cdrom/casper/ubuntu-server-minimal.squashfs\n/dev/loop1 /cdrom/casper/ubuntu-server-minimal.backotter.squashfs\n"
        for first in (before, ""):
            with tempfile.NamedTemporaryFile("w") as f:
                f.write(first)
                f.flush()
                for left in ("", "/dev/loop3 /live/filesystem.squashfs\n", "/dev/loop2 /mnt/bs1-backup/backshot1/deepin/x.iso\n"):
                    r = subprocess.run([BASH, "-c", f"set -euo pipefail\n{function('new_loops', QTEXT)}new_loops {f.name}"],
                                       input=first + left, capture_output=True, text=True, timeout=30)
                    self.assertEqual((r.returncode, r.stdout), (0, left), r.stderr)
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertLess(code.index('>"$W/loops-before.txt"'), code.index("deepin-bootstrap.sh $LUKS_ARG$SERIAL"))
        self.assertLess(code.index("deepin-bootstrap.sh $LUKS_ARG$SERIAL"), code.index('no_new_loops "$W/loops-before.txt"'))

    def test_rehearsal_waits_for_the_first_boot_work(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertLess(code.index("(deepin-installer-extra.service)\" first_boot_done"), code.index("system_checks deepin\n"))
        self.assertLess(code.index("system_checks deepin\n"), code.index("vm_off root 'systemctl poweroff'", code.index("\nreached=no\n")))
        for said, rc in (("inactive", 0), ("failed", 1)):
            body = f"on() {{ echo {said}; return 3; }}\nsleep() {{ :; }}\n{function('first_boot_done', QTEXT)}first_boot_done"
            r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + body], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.returncode, rc, said)

    def test_rehearsal_locked_control_and_cleanup(self):
        code = "\n".join(l for l in QTEXT.splitlines() if not l.lstrip().startswith("#"))
        self.assertIn("vm locked drive", code)
        self.assertIn('if ! wait_ssh root "$wait_s" && kill -0 "$qemu_pid" 2>/dev/null; then locked=yes; fi', code)
        self.assertLess(code.index("typed_boot deepin"), code.index("typed_boot settled"))
        self.assertLess(code.index("typed_boot settled"), code.index("typed_boot later"))
        self.assertLess(code.index("typed_boot later"), code.index("\n    experiment locked "))
        self.assertNotIn("typer locked", code)
        tail = code[code.rindex('if ((${#fails[@]})); then echo "FAILED'):]
        self.assertIn('rm -f "$W/$BIG.raw" "$D"/disk-*.qcow2 "$INTERNAL" "$W/stick.qcow2" "$W/stick.img"', tail)
        self.assertLess(tail.index("rm -f"), tail.index("echo PASS"))

    def test_only_deepins_own_failed_unit_is_let_pass(self):
        ours = "deepin-immutable-cleanup.timer masked failed failed deepin-immutable-cleanup.timer\n"      # run 4's failed.txt
        for text, rc in (("", 0), (ours, 0), (ours.replace(" masked", "   masked"), 0), (ours + "cups.service loaded failed failed CUPS\n", 1),
                         ("deepin-immutable-cleanup.timer loaded failed failed x\n", 1),
                         ("deepin-immutable-cleanup.service masked failed failed x\n", 1), ("systemctl --failed didn't run\n", 1)):
            with tempfile.NamedTemporaryFile("w") as f:
                f.write(text)
                f.flush()
                r = subprocess.run([BASH, "-c", f"set -euo pipefail\n{function('only_deepins_mask', QTEXT)}only_deepins_mask {f.name}"],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, rc, text)
        checks = function("system_checks", QTEXT)
        self.assertIn('if [[ $n == deepin ]]; then\n        check "$n: no unit failed but', checks)
        self.assertIn('    else\n        check "$n: no unit failed: ', checks)

    def flow(self, reach, bad="", env="", works=""):
        """The rehearsal from the first typed boot to its end, over stubs:
        REACH the boots that answer on SSH, BAD a boot whose checks fail,
        WORKS the experiments that pass."""
        body = QTEXT[QTEXT.index("\nreached=no\n"):QTEXT.index("# A pass deletes the bulk")]
        with tempfile.TemporaryDirectory() as d:
            stub = f"""set -euo pipefail
W={d} D={d} K={d} HERE={d} PASS={d}/none B=/b BIG=big HOST=h SERIAL=s boot_s=35 fails=() SCP_OPTS=(-q) qemu_pid=$$
PLAIN=no TYPED='typed ' BY='the passphrase typed on the keyboard'
INTERNAL={d}/internal.qcow2 EXP= NOTE= answers=() SAME=x EXPERIMENTS="rollback key token locked" GUEST_OUT=
{env}
{function('check', QTEXT)}
{function('experiment', QTEXT)}
vm() {{ echo "vm $1"; }}
on() {{ :; }}; vm_off() {{ :; }}; vm_kill() {{ :; }}; shots() {{ :; }}; shot() {{ :; }}; timeout() {{ :; }}; first_boot_done() {{ :; }}; sh() {{ :; }}
state() {{ :; }}; same_state() {{ :; }}; cleanup_ran() {{ :; }}; guest_dir() {{ echo "guest $1 $2 $5"; echo "pass=$4"; }}
fork() {{ DISK={d}/disk-$1 VARS={d}/vars-$1; }}
x() {{ echo "exp $1 $DISK"; [[ " {works or 'rollback key token locked'} " == *" $1 "* ]] || fails+=("$1: bad"); }}
x_rollback() {{ x rollback; }}; x_key() {{ x key; false; echo "still here"; }}; x_token() {{ x token; }}; x_locked() {{ x locked; }}
wait_ssh() {{ return 1; }}
typed_boot() {{ echo "typed $1"; [[ " {reach} " == *" $1 "* ]] || {{ fails+=("$1-boot"); return 1; }}; }}
system_checks() {{ echo "checks $1"; [[ $1 != "{bad}" ]] || fails+=("$1: bad"); }}
"""
            r = subprocess.run([BASH, "-c", stub + body], capture_output=True, text=True, timeout=30)
            self.assertEqual(r.stderr, "")
            self.out = r.stdout.replace(d, "D")
        return r.returncode, [l for l in self.out.splitlines() if l.startswith(("typed", "checks", "exp ", "guest "))]

    EVERY = ["typed deepin", "checks deepin", "typed settled", "checks settled", "typed later", "checks later",
             "exp rollback D/disk-rollback", "exp key D/disk-key", "exp token D/disk-token", "exp locked D/disk-locked"]

    def test_a_failed_check_hides_no_later_boot(self):
        every = self.EVERY
        self.assertEqual(self.flow("deepin settled later"), (0, every))
        self.assertIn("still here", self.out)          # a false command inside an experiment doesn't end it
        self.assertEqual(self.flow("deepin settled later", bad="deepin"), (1, every))
        self.assertEqual(self.flow("deepin"), (1, [l for l in every if l not in ("checks settled", "checks later")]))
        self.assertEqual(self.flow(""), (1, ["typed deepin"]))

    def test_each_experiment_answers_for_itself(self):
        rc, lines = self.flow("deepin settled later", works="rollback token locked")
        self.assertEqual((rc, lines), (1, self.EVERY))
        got = [l.strip().split(": ")[:2] for l in self.out.split("== answers\n")[1].splitlines() if ": " in l and not l.startswith("FAILED")]
        self.assertEqual(got, [["later", "PASS"], ["rollback", "PASS"], ["key", "FAIL"], ["token", "PASS"], ["locked", "PASS"]])
        # Only the ones asked for; the main boots all the same.
        rc, lines = self.flow("deepin settled later", env='EXPERIMENTS="token"')
        self.assertEqual((rc, [l for l in lines if l.startswith("exp")]), (0, ["exp token D/disk-token"]))
        self.assertIn("key: not run (EXPERIMENTS)", self.out)
        self.assertEqual(self.flow("deepin settled", bad="later")[0], 1)
        self.assertIn("  later: FAIL: ", self.out)

    PLAIN = "PLAIN=yes TYPED= BY='no encryption, nothing typed' PASS="

    def test_plain_skips_what_is_about_the_volume_and_says_so(self):
        rc, lines = self.flow("deepin settled later", env=self.PLAIN)
        self.assertEqual((rc, lines), (0, self.EVERY[:7]))
        got = [l.strip() for l in self.out.split("== answers\n")[1].splitlines()]
        self.assertTrue(got[0].startswith("later: PASS: ") and got[1].startswith("rollback: PASS: "), got)
        self.assertEqual(got[2:], [f"{x}: skipped (--plain: there is no LUKS volume)" for x in ("key", "token", "locked")])
        self.assertNotIn("passphrase", self.out)
        self.assertNotIn("bs1-verify", self.out)
        self.assertIn("== deepin: the disk and big, from NVRAM, no encryption, nothing typed\n", self.out)
        self.assertIn("== later: a third boot, past", self.out)
        # A failure is one here too, and an experiment left out by name is that.
        self.assertEqual(self.flow("deepin settled later", env=self.PLAIN, works="none")[0], 1)
        self.assertEqual(self.flow("deepin settled later", env=self.PLAIN, bad="settled")[0], 1)
        rc, lines = self.flow("deepin settled later", env=self.PLAIN + ' EXPERIMENTS="key"')
        self.assertEqual((rc, lines), (0, self.EVERY[:6]))
        self.assertIn("rollback: not run (EXPERIMENTS)", self.out)
        self.assertIn("key: skipped", self.out)
        self.assertEqual(self.flow("deepin settled later", env=self.PLAIN + " GUEST_OUT=/g/deepin25-plain"),
                         (0, self.EVERY[:7] + ["guest D/internal.qcow2 D/vars.fd /g/deepin25-plain"]))
        self.assertIn("pass=\n", self.out)

    def test_the_default_says_what_it_said(self):
        self.flow("deepin settled later", env="GUEST_OUT=/g/deepin25")
        for line in ("== deepin: the disk and big, from NVRAM, the passphrase typed on the keyboard", "== later: a third typed boot, past deepin-immutable-cleanup",
                     "  bs1-verify --unlock (not checked): ", "  ok    the passphrase is in none of the logs kept", "pass=D/none"):
            self.assertIn(line + "\n", self.out)
        self.assertNotIn("skipped", self.out)

    def test_guest_out_is_the_disk_the_experiments_left_alone(self):
        rc, lines = self.flow("deepin settled later", works="token", env="GUEST_OUT=/g/deepin25")
        self.assertEqual((rc, lines[-1]), (1, "guest D/internal.qcow2 D/vars.fd /g/deepin25"))
        rc, lines = self.flow("deepin settled", env="GUEST_OUT=/g/deepin25")
        self.assertEqual((rc, [l for l in lines if l.startswith("guest")]), (1, []))

    def test_a_taken_port_ends_only_the_experiment(self):
        s = socket.socket()
        self.addCleanup(s.close)
        s.bind(("127.0.0.1", 0))
        s.listen()
        body = f"""set -euo pipefail
W=/nonexistent DISK=x VARS=x OVMF=x SERIAL=s BIG=b fails=() PORT={s.getsockname()[1]}
{function('die', QTEXT)}
{function('vm', QTEXT)}
qemu-system-x86_64() {{ echo started; }}
rm() {{ :; }}
vm one drive || echo "next; ${{fails[*]}}"
"""
        r = subprocess.run([BASH, "-c", "EXP=key\n" + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("next; key: 127.0.0.1", r.stdout)
        self.assertNotIn("started", r.stdout)
        r = subprocess.run([BASH, "-c", "EXP=\n" + body], capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 1)
        self.assertNotIn("next", r.stdout)

    def test_guest_out_names(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "there").mkdir()
            (Path(d) / "half.part").mkdir()
            for name, rc in (("deepin25", 0), ("there", 1), ("half", 1), ("Deepin 25", 1)):
                r = subprocess.run([BASH, "-c", function("guest_out_ok", QTEXT) + 'guest_out_ok "$1"', "x", f"{d}/{name}"],
                                   capture_output=True, text=True, timeout=30)
                self.assertEqual(r.returncode, rc, r.stderr)

    def test_states_are_compared_by_section(self):
        base = "== status.list\na.0\nb.0\n== boot\nf 1 ./x\n== grubenv\nboot_success=0\n"
        with tempfile.TemporaryDirectory() as d:
            def same(other, *sections):
                (Path(d) / "a").write_text(base)
                (Path(d) / "b").write_text(other)
                r = subprocess.run([BASH, "-c", "set -euo pipefail\n" + function("section", QTEXT) + function("same_state", QTEXT) +
                                    'same_state "$@"', "x", f"{d}/a", f"{d}/b", *sections], capture_output=True, text=True, timeout=30)
                self.assertEqual(r.stderr, "")
                return r.returncode, r.stdout
            self.assertEqual(same(base, "status.list", "boot"), (0, ""))
            self.assertEqual(same(base.replace("success=0", "success=1"), "status.list", "boot"), (0, ""))
            rc, out = same(base.replace("a.0", "c.0").replace("./x", "./y"), "status.list", "boot")
            self.assertEqual(rc, 1)
            self.assertIn("status.list changed", out)
            self.assertIn("> c.0", out)
            self.assertIn("boot changed", out)          # the first difference doesn't hide the second
            self.assertEqual(same("", "status.list")[0], 1)         # nothing read is not "the same"

    def test_the_cleanup_job_must_have_run_and_ended(self):
        for said, rc in (("ActiveState=inactive Result=success ExecMainStartTimestampMonotonic=300123 ExecMainStatus=0", 0),
                         ("ActiveState=failed Result=exit-code ExecMainStartTimestampMonotonic=300123 ExecMainStatus=1", 1),
                         ("ActiveState=active Result=success ExecMainStartTimestampMonotonic=300123 ExecMainStatus=0", 1),
                         ("ActiveState=inactive Result=success ExecMainStartTimestampMonotonic=0 ExecMainStatus=0", 1)):
            r = subprocess.run([BASH, "-c", "set -euo pipefail\non() { printf '%s\\n' " + said + "; }\nsleep() { :; }\n" +
                                function("cleanup_ran", QTEXT) + "cleanup_ran"], capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, rc, said + r.stderr)

    GRUB = """function gfxmode { x; }
menuentry 'Deepin 25 Community' --class deepin {
\tlinux\t/boot/vmlinuz-6.12 root=UUID=1 ostree=auto
\tinitrd\t/initrd.img-6.12
}
menuentry 'Rollback to Deepin 25 Community (2026-12-13)' --class deepin {
\tlinux\t/boot/immutable/%s.0/vmlinuz-6.12 root=UUID=1 ostree=auto
}
submenu 'Advanced options' {
\tmenuentry 'Rollback to older' {
\t\tlinux\t/boot/immutable/%s.1/vmlinuz-6.12 root=UUID=1
\t}
}
""" % ("b" * 64, "c" * 64)

    def test_the_rollback_entry_is_found_by_its_kernel(self):
        # As the guest's sh runs it, from the single-quoted string.
        prog = subprocess.run([BASH, "-c", re.search(r"^ROLLBACK_ENTRY='.*?'$", QTEXT, re.M | re.S).group(0) + '\nprintf %s "$ROLLBACK_ENTRY"'],
                              capture_output=True, text=True, timeout=30).stdout
        with tempfile.NamedTemporaryFile("w") as f:
            for text, want in ((self.GRUB, f"1 {'b' * 64}.0"), (self.GRUB.replace("menuentry 'Rollback to Deepin", "menuentry 'Deepin"), ""),
                               (self.GRUB.replace("/immutable/", "/"), "")):
                f.seek(0); f.truncate(); f.write(text); f.flush()
                r = subprocess.run(["sh", "-c", prog.replace("/boot/grub/grub.cfg", f.name)], capture_output=True, text=True, timeout=30)
                self.assertEqual((r.stdout.strip(), r.stderr), (want, ""))

    def test_what_is_kept_of_the_state_only_reads(self):
        state = re.search(r"^STATE='(.*?)'$", QTEXT, re.M | re.S).group(1)
        self.assertNotIn("'", state)
        r = subprocess.run([BASH, "-n"], input=state, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotRegex(state, r"\b(touch|mount|mkdir|rm|grub-reboot|set|unset|update-initramfs)\b")
        self.assertNotRegex(state.replace("2>/dev/null", ""), r">\s*[/\w]")
        for s in re.search(r'^SAME="(.*)"$', QTEXT, re.M).group(1).split():
            self.assertIn(f"s {s};", state)

    def test_the_keyscript_files_are_family_ds(self):
        """key_install on a fake root: crypttab, the record and the hook."""
        body = subprocess.run([BASH, "-c", "BIG=mybig512\n" + function("key_install", QTEXT) + "key_install"],
                              capture_output=True, text=True, timeout=30)
        self.assertEqual(body.stderr, "")
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            for p in ("etc/initramfs-tools/hooks", "run/bs1-check", "boot", "bin"):
                (root / p).mkdir(parents=True)
            (root / "etc/crypttab").write_text(CRYPTTAB_LINE)
            (root / "run/bs1-check/bs1-unlock-key").write_text("#!/bin/sh\n")
            (root / "bin/update-initramfs").write_text("#!/bin/sh\necho made $*\n")
            (root / "bin/lsinitramfs").write_text("#!/bin/sh\necho usr/local/lib/backshot1/unlock-key\necho etc/backshot1/luks-unlock\n")
            for f in (root / "bin").iterdir():
                f.chmod(0o755)
            script = re.sub(r"(?<![\w$}/])/(etc|run|boot|usr/local)(?=/)", rf"{d}/\1", body.stdout)
            script = script.replace('"$DESTDIR' + d, '"$DESTDIR')
            r = subprocess.run(["sh", "-c", script, "sh", f"{d}/usr/local/lib/backshot1/unlock-key"], capture_output=True, text=True,
                               timeout=30, env={**os.environ, "PATH": f"{d}/bin:{os.environ['PATH']}"})
            self.assertEqual(r.returncode, 0, r.stderr + script)
            self.assertIn("made -u -k all", r.stdout)
            self.assertIn("BKO-INITRD-REMADE", r.stdout)
            tab = (root / "etc/crypttab").read_text()
            self.assertIn(f"keyscript={d}/usr/local/lib/backshot1/unlock-key", tab)
            self.assertNotIn("usec-askpass", tab)
            self.assertEqual(tab.split()[:2], CRYPTTAB_LINE.split()[:2])
            rec = (root / "etc/backshot1/luks-unlock").read_text()
            uuid = CRYPTTAB_LINE.split()[1].removeprefix("UUID=")
            self.assertIn(f"volumes='luks_crypt0:{uuid}:D'\n", rec)
            for line in ("family=D", "label=mybig512", "path=/backshot1/keys/disk-passphrase", "fstype=xfs"):
                self.assertIn(line + "\n", rec)
            self.assertTrue(os.access(root / "usr/local/lib/backshot1/unlock-key", os.X_OK))
            self.assertEqual(subprocess.run(["sh", "-n", root / "etc/initramfs-tools/hooks/backshot1"]).returncode, 0)

    def test_experiments_never_write_the_installed_disk(self):
        self.assertIn('-b "$INTERNAL" "$DISK"', function("fork", QTEXT))
        self.assertIn("file=$DISK", function("vm", QTEXT))
        self.assertIn("file=$VARS", function("vm", QTEXT))
        for x in ("rollback", "key", "token", "locked"):
            self.assertNotIn("$INTERNAL", function(f"x_{x}", QTEXT))

    def test_the_facts_only_read(self):
        facts = re.search(r"^FACTS='(.*?)'$", QTEXT, re.M | re.S).group(1)
        self.assertNotIn("'", facts)
        r = subprocess.run([BASH, "-n"], input=facts, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertNotRegex(facts.replace("mount-root", ""), r"\b(touch|mount|remount|mkdir|rm|systemctl (start|stop|restart|enable|disable|mask|unmask)|deploy -|update-initramfs -)\b")
        # deepin's apt-get goes through deepin-immutable-ctl; only the real one, simulating, with no cache written.
        self.assertEqual(re.findall(r"; (apt-get\S* \S+)", facts), ["apt-get.real -s"])
        self.assertNotRegex(facts.replace("2>&1", "").replace("2>/dev/null", ""), r">\s*[/\w]")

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


class Plain(unittest.TestCase):
    """deepin-bootstrap-qemu.sh --plain: deepin's layout without encryption."""

    def bash(self, body, *args):
        return subprocess.run([BASH, "-c", "set -euo pipefail\n" + body, "x", *args], capture_output=True, text=True, timeout=60)

    def test_the_bootstraps_command_line(self):
        """The arguments, then the remote command as the script builds it."""
        head = QTEXT[QTEXT.index("\nPLAIN=no "):QTEXT.index("\nHERE=")]
        cmd = re.search(r'on backotter ("sudo -n bash -c \'umask 077 .*\'") >', QTEXT).group(1)
        body = head + f"\nP=/p KD=/k SERIAL=S HOST=h\nprintf '%s|' \"$IMG\" \"$ISO\" \"$W\" \"$PORT\"; printf '%s' {cmd}"
        for args, port, luks in ((["i", "/x/d.iso", "w"], "3013", "--luks "), (["--plain", "i", "/x/d.iso", "w"], "3013", ""),
                                 (["--plain", "i", "/x/d.iso", "w", "4000"], "4000", "")):
            r = self.bash(body, *args)
            self.assertEqual((r.returncode, r.stderr), (0, ""))
            self.assertEqual(r.stdout, f"i|/x/d.iso|w|{port}|sudo -n bash -c 'umask 077 && cd / && bash /p/deepin-bootstrap.sh {luks}S /p/d.iso /k h'")
        self.assertIn("usage:", self.bash(head, "--plain").stderr)

    @unittest.skipUnless(shutil.which("ssh-keygen") and shutil.which("openssl"), "no ssh-keygen or openssl")
    def test_no_passphrase_is_made_or_staged(self):
        make = QTEXT[QTEXT.index("\nK=$W/keys\n"):QTEXT.index('\ncp "$IMG" ')]
        stage = re.search(r"^for f in authorized_keys .*; done$", QTEXT, re.M).group(0)
        keys = ["authorized_keys", "ssh_host_ed25519_key", "ssh_host_ed25519_key.pub"]
        for plain, more in (("yes", []), ("no", ["disk-passphrase"])):
            with tempfile.TemporaryDirectory() as d:
                r = self.bash(f"W={d} PLAIN={plain} KD=/k\n{function('die', QTEXT)}put() {{ echo \"$2 $3\"; }}\n{make}\n{stage}")
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                self.assertEqual(r.stdout.splitlines(), [f"/k/{f} 600" for f in keys + more])
                p = Path(d) / "keys" / "disk-passphrase"
                self.assertEqual(p.exists(), plain == "no")
                if plain == "no":
                    self.assertRegex(p.read_text(), r"\A[a-z0-9]{24}\Z")
                    self.assertEqual(p.stat().st_mode & 0o777, 0o600)

    def test_nothing_is_typed(self):
        for plain, want in (("yes", ["vm deepin drive"]), ("no", ["vm deepin drive", "typer deepin 20 30 40 55 70 90 120 160 200"])):
            r = self.bash(f"""PLAIN={plain} boot_s=0 fails=()
vm() {{ echo "vm $*"; }}; typer() {{ echo "typer $*"; }}; typer_stop() {{ :; }}; shots() {{ :; }}; wait_ssh() {{ :; }}
{function('typed_boot', QTEXT)}typed_boot deepin""")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual(r.stdout.splitlines()[:-1], want)
            self.assertIn("ok    deepin: root's SSH", r.stdout)

    def test_the_facts_leave_luks_out(self):
        facts = re.search(r"^FACTS='.*?'\n\[\[ \$PLAIN[^\n]*\n", QTEXT, re.M | re.S).group(0)
        luks = self.bash(f"PLAIN=no\n{facts}printf %s \"$FACTS\"").stdout
        plain = self.bash(f"PLAIN=yes\n{facts}printf %s \"$FACTS\"").stdout
        self.assertEqual([l for l in luks.splitlines() if l not in plain.splitlines()], [l for l in luks.splitlines() if "luksDump" in l])
        self.assertNotIn("luksDump", plain)
        self.assertEqual(len(luks.splitlines()) - len(plain.splitlines()), 1)

    def test_which_layout_is_checked(self):
        checks = function("system_checks", QTEXT)
        for plain, want in (("yes", "plain deepin"), ("no", "luks deepin")):
            with tempfile.TemporaryDirectory() as d:
                r = self.bash(f"""W={d} HOST=h FACTS= PLAIN={plain}
on() {{ :; }}; check() {{ echo "check $1"; }}; plain_layout() {{ echo "plain $1"; }}; luks_layout() {{ echo "luks $1"; }}
{checks}system_checks deepin""")
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertEqual([l for l in r.stdout.splitlines() if l.startswith(("plain", "luks"))], [want])
            self.assertEqual("the passphrase is in no file" in r.stdout, plain == "no")
        self.assertIn('"$(want_crypttab)"', function("luks_layout", QTEXT))

    # The disk as "lsblk -nro NAME,TYPE,FSTYPE,LABEL" shows it, and the rest.
    LSBLK = ("nvme0n1 disk  \nnvme0n1p1 part vfat EFI\nnvme0n1p2 part ext4 Boot\nnvme0n1p3 part swap SWAP\n"
             "nvme0n1p4 part ext4 Roota\nnvme0n1p5 part ext4 _dde_data\n")
    GOOD = {"lsblk": LSBLK, "cmdline": "BOOT_IMAGE=/boot/vmlinuz-6.18 root=UUID=u4 ostree=auto\n", "conf": "PERSISTENT=UUID=u5\n",
            "root": "u4 /\n", "persistent": "u5 /\n",
            "fstab": "# /dev/nvme0n1p4 LABEL=Roota\nUUID=u4\t/\text4\trw,relatime\t0 1\n\nUUID=u3      \tnone      \tswap      \tdefaults,pri=-2\t0 0\n"
                     "/persistent/home /home none defaults,bind 0 0\n",
            "crypttab": "# <target name>\t<source device>\t\t<key file>\t<options>\n\n"}

    def layout(self, **other):
        """plain_layout's failed checks on a guest of GOOD but for OTHER, its
        commands run by sh as over ssh."""
        prelude = QTEXT[QTEXT.index('\nPLAIN_DISK="'):QTEXT.index("\nplain_layout() {")]
        func = function("plain_layout", QTEXT)
        with tempfile.TemporaryDirectory() as d:
            for k, v in {**self.GOOD, **other}.items():
                (Path(d) / k).write_text(v)
            for path, name in (("/proc/cmdline", "cmdline"), ("/usr/share/initramfs-tools/conf.d/persistent_uuid.conf", "conf"),
                               ("/etc/fstab", "fstab"), ("/etc/crypttab", "crypttab")):
                self.assertIn(path, func)
                func = func.replace(path, f"{d}/{name}")
            stub = f"""lsblk() {{ cat {d}/lsblk; }}
blkid() {{ case $5 in /dev/nvme0n1p[345]) echo "u${{5#/dev/nvme0n1p}}" ;; esac; }}
findmnt() {{ case $4 in /) cat {d}/root ;; /persistent) cat {d}/persistent ;; esac; }}
"""
            (Path(d) / "stub").write_text(stub)
            r = self.bash(f"""TDEV=nvme0n1 fails=()
{function('check', QTEXT)}
on() {{ shift; sh -c ". {d}/stub
$*"; }}{prelude}
{func}plain_layout deepin""")
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertEqual(len(r.stdout.splitlines()), 5, r.stdout)
        return [l.split(": ", 1)[1].split()[0] for l in r.stdout.splitlines() if not l.startswith("  ok ")]

    def test_the_layout(self):
        self.assertEqual(self.layout(), [])
        for bad in (self.LSBLK.replace("nvme0n1p3 part swap SWAP\n", "nvme0n1p3 part crypto_LUKS System\nluks_crypt0 crypt LVM2_member \n"),
                    self.LSBLK + "vg1-SWAP lvm swap SWAP\n", self.LSBLK.replace("Roota", "x"), self.LSBLK.replace("nvme0n1p5 part ext4 _dde_data\n", ""), ""):
            self.assertEqual(self.layout(lsblk=bad), ["the"], bad)
        self.assertEqual(self.layout(cmdline="root=UUID=u44\n"), ["root=UUID="])
        self.assertEqual(self.layout(root="u4 /sysroot\n"), ["root=UUID="])
        self.assertEqual(self.layout(conf="PERSISTENT=UUID=u4\n"), ["persistent_uuid.conf"])
        self.assertEqual(self.layout(persistent=""), ["persistent_uuid.conf"])
        swap = "UUID=u3      \tnone      \tswap"
        self.assertEqual(self.layout(fstab=self.GOOD["fstab"].replace(swap, "#" + swap)), ["fstab's"])
        self.assertEqual(self.layout(fstab=self.GOOD["fstab"] + "UUID=u9 none swap defaults 0 0\n"), ["fstab's"])
        self.assertEqual(self.layout(crypttab=CRYPTTAB_LINE), ["crypttab"])

    def test_its_layout_is_the_bootstraps_plan(self):
        """PLAIN_DISK against what deepin-bootstrap.sh without --luks asks for."""
        r = self.bash(function("partition_policy") + "partition_policy 0 /dev/nvme0n1 167772160 512 300 4096 10684 23552 none")
        self.assertEqual(r.returncode, 0, r.stderr)
        fs = {"linux-swap": "swap"}
        parts = [o for o in json.loads(r.stdout) if o["type"] != "disk"]
        self.assertEqual({o["type"] for o in parts}, {"partition"})
        want = "\n".join(f"nvme0n1p{i} part {fs.get(o['filesystem'], o['filesystem'])} {o['label']}" for i, o in enumerate(parts, 1))
        m = re.search(r'^PLAIN_DISK="(.*?)"$', QTEXT, re.M | re.S)
        self.assertEqual(m.group(1).replace("${TDEV}", "nvme0n1"), want)

    def load(self, path, name):
        spec = importlib.util.spec_from_file_location(name, path)
        m = importlib.util.module_from_spec(spec)
        sys.modules[name] = m
        self.addCleanup(sys.modules.pop, name, None)
        spec.loader.exec_module(m)
        return m

    def test_the_guests_folder_is_what_its_readers_want(self):
        with tempfile.TemporaryDirectory() as d:
            (Path(d) / "keys").mkdir()
            for f in ("keys/id_ed25519", "keys/id_ed25519.pub", "disk", "vars", "pass"):
                (Path(d) / f).write_text("abc123")
            made = {}
            for name, pw in (("deepin25-plain", ""), ("deepin25", f"{d}/pass")):
                r = self.bash('qemu-img() { cp "$4" "$5"; }\n' + function("guest_out_ok", QTEXT) + function("guest_dir", QTEXT) + 'guest_dir "$@"',
                              f"{d}/disk", f"{d}/vars", f"{d}/keys", pw, f"{d}/guest/{name}")
                self.assertEqual((r.returncode, r.stderr), (0, ""))
                made[name] = sorted(p.name for p in (Path(d) / "guest" / name).iterdir())
            files = ["id_ed25519", "id_ed25519.pub", "uefi-vars.fd", "vm-run-options"]
            self.assertEqual(made, {"deepin25-plain": sorted(files + ["deepin25-plain.qcow2"]), "deepin25": sorted(files + ["deepin25.qcow2", "luks-passphrase"])})
            dsq = self.load(TESTVM / "realworld" / "deepin-stick-qemu.py", "dsq_for_plain")
            self.assertEqual(dsq.guest_problems(f"{d}/guest/deepin25-plain", False), [])
            self.assertEqual(dsq.guest_problems(f"{d}/guest/deepin25", True), [])
            bs1 = self.load(TESTVM / "realworld" / "backshot1" / "bs1-qemu.py", "bs1_qemu_for_plain")
            self.assertEqual(bs1.guest_vga(f"{d}/guest/deepin25-plain"), "virtio")
            self.assertEqual(bs1.own_nvram(f"{d}/guest/deepin25-plain"), f"{d}/guest/deepin25-plain/uefi-vars.fd")

    def test_guest_outs_name(self):
        """Before anything is made; the encrypted one's isn't looked at."""
        with tempfile.TemporaryDirectory() as d:
            for name, args, why in (("plain25", ["--plain"], "has to begin with deepin"), ("deepin25-plain", ["--plain"], "no /nonexistent or"), ("other", [], "no /nonexistent or")):
                r = subprocess.run([BASH, str(QEMU), *args, "/nonexistent", "/nonexistent.iso", f"{d}/w"], capture_output=True, text=True, timeout=30,
                                   env={**os.environ, "GUEST_OUT": f"{d}/{name}"})
                self.assertEqual(r.returncode, 1)
                self.assertIn(why, r.stderr)
                self.assertFalse((Path(d) / name).exists())


if __name__ == "__main__":
    unittest.main()
